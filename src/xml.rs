//! A small namespace-aware XML tree. Unknown elements and qualified attributes survive edits.
use anyhow::{bail, Result};
use std::borrow::Cow;
use xml::reader::{EventReader, ParserConfig, XmlEvent};

/// Hard cap on nesting for files we are willing to open. Imports must stay well below
/// this so a document the app writes can always be opened again.
pub const MAX_ELEMENT_DEPTH: usize = 256;
/// Deepest topic level we let importers create. Each level nests three elements
/// (`topic` → `children` → `topics`), and the `xmap-content`/`sheet` wrapper plus topic
/// children such as `title`/`img` take a dozen more, so this stays inside
/// [`MAX_ELEMENT_DEPTH`] with room to spare.
pub const MAX_TOPIC_DEPTH: usize = (MAX_ELEMENT_DEPTH - 12) / 3;
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Element(Element),
    Text(String),
    Comment(String),
    Pi(String, Option<String>),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub items: Vec<Item>,
}
fn qualified(n: &xml::name::OwnedName) -> String {
    n.prefix
        .as_ref()
        .map(|p| format!("{p}:{}", n.local_name))
        .unwrap_or_else(|| n.local_name.clone())
}
pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\r', "&#13;")
}
impl Element {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            attrs: vec![],
            items: vec![],
        }
    }
    pub fn local(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(&self.name)
    }
    pub fn attr(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(a, _)| a == k)
            .map(|(_, v)| v.as_str())
    }
    pub fn set(&mut self, k: &str, v: impl Into<String>) {
        let v = v.into();
        if let Some((_, a)) = self.attrs.iter_mut().find(|(a, _)| a == k) {
            *a = v
        } else {
            self.attrs.push((k.into(), v))
        }
    }
    pub fn unset(&mut self, k: &str) {
        self.attrs.retain(|(a, _)| a != k)
    }
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.items.iter().filter_map(|n| {
            if let Item::Element(e) = n {
                Some(e)
            } else {
                None
            }
        })
    }
    pub fn elements_mut(&mut self) -> impl Iterator<Item = &mut Element> {
        self.items.iter_mut().filter_map(|n| {
            if let Item::Element(e) = n {
                Some(e)
            } else {
                None
            }
        })
    }
    pub fn child(&self, k: &str) -> Option<&Element> {
        self.elements().find(|e| e.local() == k || e.name == k)
    }
    pub fn child_mut(&mut self, k: &str) -> Option<&mut Element> {
        self.elements_mut().find(|e| e.local() == k || e.name == k)
    }
    pub fn ensure(&mut self, k: &str) -> &mut Element {
        if self.child(k).is_none() {
            self.items.push(Item::Element(Self::new(k)))
        }
        self.child_mut(k).unwrap()
    }
    pub fn text(&self) -> String {
        self.items
            .iter()
            .filter_map(|n| {
                if let Item::Text(t) = n {
                    Some(t.as_str())
                } else {
                    None
                }
            })
            .collect()
    }
    pub fn set_text(&mut self, t: String) {
        self.items = vec![Item::Text(t)]
    }
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::parse_limited(bytes, usize::MAX)
    }
    pub fn parse_limited(bytes: &[u8], max_elements: usize) -> Result<Self> {
        // Normalize only when needed; large XML files without CR bytes stay borrowed.
        let text = std::str::from_utf8(bytes)?;
        let normalized = if text.as_bytes().contains(&b'\r') {
            let mut normalized = String::with_capacity(text.len());
            let mut start = 0;
            for (index, byte) in text.bytes().enumerate() {
                if byte == b'\r' {
                    normalized.push_str(&text[start..index]);
                    normalized.push('\n');
                    start = index + 1;
                    if text.as_bytes().get(start) == Some(&b'\n') {
                        start += 1;
                    }
                }
            }
            normalized.push_str(&text[start..]);
            Cow::Owned(normalized)
        } else {
            Cow::Borrowed(text)
        };
        let bytes = normalized.as_bytes();
        let cfg = ParserConfig::new()
            .trim_whitespace(false)
            .whitespace_to_characters(true)
            .cdata_to_characters(true)
            .ignore_comments(false);
        let mut stack: Vec<Element> = vec![];
        let mut root = None;
        let mut element_count = 0;
        for ev in EventReader::new_with_config(bytes, cfg) {
            match ev? {
                XmlEvent::StartElement {
                    name,
                    attributes,
                    namespace,
                } => {
                    if element_count >= max_elements {
                        bail!("XML 元素数量超过 {max_elements}")
                    }
                    element_count += 1;
                    if stack.len() > MAX_ELEMENT_DEPTH {
                        bail!("导图层级超过 {MAX_ELEMENT_DEPTH}，无法安全打开")
                    };
                    let mut e = Self::new(&qualified(&name));
                    for (k, v) in namespace.iter() {
                        if k != "xml" && k != "xmlns" {
                            e.set(
                                &if k.is_empty() {
                                    "xmlns".into()
                                } else {
                                    format!("xmlns:{k}")
                                },
                                v,
                            )
                        }
                    }
                    for a in attributes {
                        e.set(&qualified(&a.name), a.value)
                    }
                    stack.push(e);
                }
                XmlEvent::EndElement { .. } => {
                    let e = stack.pop().ok_or_else(|| anyhow::anyhow!("XML 结构错误"))?;
                    if let Some(p) = stack.last_mut() {
                        p.items.push(Item::Element(e))
                    } else {
                        root = Some(e)
                    }
                }
                XmlEvent::Characters(t) | XmlEvent::CData(t) | XmlEvent::Whitespace(t) => {
                    if let Some(e) = stack.last_mut() {
                        if let Some(Item::Text(old)) = e.items.last_mut() {
                            old.push_str(&t)
                        } else {
                            e.items.push(Item::Text(t))
                        }
                    }
                }
                XmlEvent::Comment(t) => {
                    if let Some(e) = stack.last_mut() {
                        e.items.push(Item::Comment(t))
                    }
                }
                XmlEvent::ProcessingInstruction { name, data } => {
                    if let Some(e) = stack.last_mut() {
                        e.items.push(Item::Pi(name, data))
                    }
                }
                _ => {}
            }
        }
        root.ok_or_else(|| anyhow::anyhow!("XML 中没有根元素"))
    }
    pub fn write(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.name);
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            out.push_str(&escape(v).replace('\n', "&#10;").replace('\t', "&#9;"));
            out.push('"')
        }
        if self.items.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for n in &self.items {
            match n {
                Item::Element(e) => e.write(out),
                Item::Text(t) => out.push_str(&escape(t)),
                Item::Comment(t) => {
                    out.push_str("<!--");
                    out.push_str(t);
                    out.push_str("-->")
                }
                Item::Pi(n, d) => {
                    out.push_str("<?");
                    out.push_str(n);
                    if let Some(d) = d {
                        out.push(' ');
                        out.push_str(d)
                    }
                    out.push_str("?>")
                }
            }
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }
    pub fn bytes(&self) -> Vec<u8> {
        let mut s = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>".to_owned();
        self.write(&mut s);
        s.into_bytes()
    }
}
