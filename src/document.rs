use crate::xml::{Element, Item};
use anyhow::{bail, Context, Result};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{Cursor, Read, Write},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};
static NEXT: AtomicU64 = AtomicU64::new(0);
pub fn id() -> String {
    format!(
        "rx{:x}{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}
#[derive(Clone)]
pub struct Document {
    pub xml: Element,
    pub entries: Arc<BTreeMap<String, Vec<u8>>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub topics: Vec<(String, String, usize)>,
    pub images: Vec<String>,
    pub groups: Vec<(String, String, Vec<String>)>,
}
#[derive(Clone, Debug)]
pub struct Group {
    pub id: String,
    pub kind: String,
    pub members: Vec<String>,
    pub summary: Option<String>,
}
pub fn topics<'a>(e: &'a Element, kind: &str) -> Vec<&'a Element> {
    e.child("children")
        .and_then(|c| {
            c.elements()
                .find(|x| x.local() == "topics" && x.attr("type") == Some(kind))
        })
        .map(|c| c.elements().filter(|x| x.local() == "topic").collect())
        .unwrap_or_default()
}
pub fn children_mut<'a>(e: &'a mut Element, kind: &str) -> &'a mut Element {
    let c = e.ensure("children");
    if !c
        .elements()
        .any(|x| x.local() == "topics" && x.attr("type") == Some(kind))
    {
        let mut t = Element::new("topics");
        t.set("type", kind);
        c.items.push(Item::Element(t));
    }
    c.elements_mut()
        .find(|x| x.local() == "topics" && x.attr("type") == Some(kind))
        .unwrap()
}
pub fn title(e: &Element) -> String {
    e.child("title").map(Element::text).unwrap_or_default()
}
pub fn find<'a>(e: &'a Element, id: &str) -> Option<&'a Element> {
    if e.local() == "topic" && e.attr("id") == Some(id) {
        return Some(e);
    }
    e.elements().find_map(|c| find(c, id))
}
pub fn find_mut<'a>(e: &'a mut Element, id: &str) -> Option<&'a mut Element> {
    if e.local() == "topic" && e.attr("id") == Some(id) {
        return Some(e);
    }
    e.elements_mut().find_map(|c| find_mut(c, id))
}
pub fn groups(e: &Element) -> Vec<Group> {
    let attached = topics(e, "attached");
    let mut out = vec![];
    for (container, kind) in [("boundaries", "boundary"), ("summaries", "summary")] {
        if let Some(g) = e.child(container) {
            for b in g.elements().filter(|x| x.local() == kind) {
                let range = b.attr("range").unwrap_or("");
                let nums: Vec<usize> = range
                    .trim_matches(|c| c == '(' || c == ')')
                    .split(',')
                    .filter_map(|s| s.parse().ok())
                    .collect();
                let members = if nums.len() == 2 && nums[0] <= nums[1] && nums[1] < attached.len() {
                    attached[nums[0]..=nums[1]]
                        .iter()
                        .filter_map(|n| n.attr("id").map(str::to_owned))
                        .collect()
                } else {
                    vec![]
                };
                out.push(Group {
                    id: b.attr("id").unwrap_or("").into(),
                    kind: kind.into(),
                    members,
                    summary: b.attr("topic-id").map(str::to_owned),
                })
            }
        }
    }
    out
}
impl Document {
    pub fn blank() -> Self {
        let mut root = Element::new("xmap-content");
        root.set("xmlns", "urn:xmind:xmap:xmlns:content:2.0");
        root.set("xmlns:xhtml", "http://www.w3.org/1999/xhtml");
        root.set("version", "2.0");
        let mut sheet = Element::new("sheet");
        sheet.set("id", id());
        sheet.ensure("title").set_text("画布 1".into());
        let mut t = Element::new("topic");
        t.set("id", id());
        t.set("structure-class", "org.xmind.ui.logic.right");
        t.ensure("title").set_text("我的新想法".into());
        sheet.items.push(Item::Element(t));
        root.items.push(Item::Element(sheet));
        let mut entries = BTreeMap::new();
        entries.insert("meta.xml".into(),br#"<?xml version="1.0" encoding="UTF-8"?><meta xmlns="urn:xmind:xmap:xmlns:meta:2.0" version="2.0"><Creator><Name>RustXmind</Name><Version>0.1.4</Version></Creator></meta>"#.to_vec());
        entries.insert("styles.xml".into(),br#"<?xml version="1.0" encoding="UTF-8"?><xmap-styles xmlns="urn:xmind:xmap:xmlns:style:2.0" version="2.0"/>"#.to_vec());
        entries.insert("META-INF/manifest.xml".into(),br#"<?xml version="1.0" encoding="UTF-8"?><manifest xmlns="urn:xmind:xmap:xmlns:manifest:1.0"><file-entry full-path="content.xml" media-type="text/xml"/><file-entry full-path="styles.xml" media-type="text/xml"/><file-entry full-path="meta.xml" media-type="text/xml"/></manifest>"#.to_vec());
        Self {
            xml: root,
            entries: Arc::new(entries),
        }
    }
    pub fn demo() -> Self {
        let mut d = Self::blank();
        let root = d.root_id();
        d.rename(&root, "让想法，自由生长".into()).unwrap();
        for (name, children) in [
            ("收集灵感", vec!["一个值得探索的问题", "随时记下闪现的想法"]),
            (
                "梳理思路",
                vec!["Tab 添加子主题", "Enter 添加同级主题", "双击主题，开始编辑"],
            ),
            ("付诸行动", vec!["拖动主题，重新组织", "把想法变成下一步"]),
        ] {
            let p = d.add(&root, false, name).unwrap();
            for c in children {
                d.add(&p, false, c).unwrap();
            }
        }
        d
    }
    pub fn open(p: &Path) -> Result<Self> {
        let data = std::fs::read(p).with_context(|| format!("无法读取 {}", p.display()))?;
        Self::from_bytes(&data)
    }
    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        if data.len() > 128 * 1024 * 1024 {
            bail!("文件超过 128 MB")
        };
        let mut z = ZipArchive::new(Cursor::new(data))
            .context("不是有效的 XMind ZIP 文件，可能已经损坏")?;
        if z.len() > 10000 {
            bail!("文件条目过多")
        };
        let mut entries = BTreeMap::new();
        let mut total = 0;
        for i in 0..z.len() {
            let f = z.by_index(i)?;
            total += f.size();
            if total > 256 * 1024 * 1024 {
                bail!("解压内容超过安全上限 256 MB")
            };
            let name = f.name().to_string();
            let mut b = vec![];
            f.take(256 * 1024 * 1024 + 1).read_to_end(&mut b)?;
            if b.len() > 256 * 1024 * 1024 {
                bail!("压缩内容过大")
            };
            if entries.insert(name, b).is_some() {
                bail!("ZIP 含重名条目，无法安全处理")
            }
        }
        let content = entries.get("content.xml").ok_or_else(|| {
            anyhow::anyhow!(if entries.contains_key("content.json") {
                "这是 XMind 2020+ 格式，请先从 XMind 导出为 XMind 8 文件"
            } else {
                "文件缺少 content.xml"
            })
        })?;
        let xml = Element::parse(content).context("content.xml 解析失败")?;
        if xml.local() != "xmap-content" {
            bail!("XML 根元素不是 xmap-content")
        };
        if xml.elements().filter(|e| e.local() == "sheet").count() != 1 {
            bail!("当前版本支持单画布文件，请先在 XMind 中拆分画布")
        };
        let d = Self {
            xml,
            entries: Arc::new(entries),
        };
        if d.xml
            .child("sheet")
            .and_then(|s| s.child("topic"))
            .is_none()
        {
            bail!("文件中没有中心主题")
        };
        let snap = d.snapshot();
        let mut ids = HashSet::new();
        for (id, _, depth) in &snap.topics {
            if id.is_empty() || !ids.insert(id) {
                bail!("主题 ID 缺失或重复")
            };
            if *depth > 128 {
                bail!("主题层级过深")
            }
        }
        for src in &snap.images {
            if !d.entries.contains_key(src) {
                bail!("内嵌图片不存在：{src}")
            }
        }
        for (_, _, m) in &snap.groups {
            if m.is_empty() {
                bail!("概要或外框关联范围无效")
            }
        }
        Ok(d)
    }
    pub fn root(&self) -> &Element {
        self.xml.child("sheet").unwrap().child("topic").unwrap()
    }
    pub fn root_id(&self) -> String {
        self.root().attr("id").unwrap().into()
    }
    pub fn node(&self, id: &str) -> Option<&Element> {
        find(&self.xml, id)
    }
    pub fn parent(&self, id: &str) -> Option<String> {
        fn walk(e: &Element, id: &str) -> Option<String> {
            for kind in ["attached", "summary", "detached"] {
                for c in topics(e, kind) {
                    if c.attr("id") == Some(id) {
                        return e.attr("id").map(str::to_owned);
                    }
                    if let Some(p) = walk(c, id) {
                        return Some(p);
                    }
                }
            }
            None
        }
        walk(self.root(), id)
    }
    pub fn snapshot(&self) -> Snapshot {
        fn walk(e: &Element, depth: usize, s: &mut Snapshot) {
            if e.local() == "topic" {
                s.topics
                    .push((e.attr("id").unwrap_or("").into(), title(e), depth));
                for g in groups(e) {
                    s.groups.push((g.id, g.kind, g.members));
                }
            }
            if e.local() == "img" {
                if let Some(src) = e.attr("xhtml:src").or_else(|| e.attr("src")) {
                    s.images.push(src.trim_start_matches("xap:").into())
                }
            }
            for c in e.elements() {
                walk(c, depth + usize::from(c.local() == "topic"), s)
            }
        }
        let mut s = Snapshot {
            topics: vec![],
            images: vec![],
            groups: vec![],
        };
        walk(self.root(), 1, &mut s);
        s
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut z = ZipWriter::new(Cursor::new(vec![]));
        let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (n, b) in self.entries.iter() {
            if n == "content.xml" {
                continue;
            }
            if n.ends_with('/') {
                z.add_directory(n, opt)?
            } else {
                z.start_file(n, opt)?;
                z.write_all(b)?
            }
        }
        z.start_file("content.xml", opt)?;
        z.write_all(&self.xml.bytes())?;
        Ok(z.finish()?.into_inner())
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        let bytes = self.bytes()?;
        Self::from_bytes(&bytes).context("保存前完整性校验失败")?;
        atomic_write(path, &bytes)
    }
    pub fn rename(&mut self, id: &str, text: String) -> Result<()> {
        let e = find_mut(&mut self.xml, id).context("找不到主题")?;
        if title(e) != text {
            e.ensure("title").set_text(text)
        }
        Ok(())
    }
    fn fix_groups(&mut self, before: &Document) -> Result<()> {
        fn walk(old: &Element, new: &mut Element) -> Result<()> {
            if old.local() == "topic" {
                if let Some(id) = old.attr("id") {
                    if let Some(n) = find_mut(new, id) {
                        let ids: Vec<String> = topics(n, "attached")
                            .iter()
                            .map(|e| e.attr("id").unwrap_or("").into())
                            .collect();
                        for g in groups(old) {
                            let mut indices: Vec<usize> = g
                                .members
                                .iter()
                                .filter_map(|id| ids.iter().position(|x| x == id))
                                .collect();
                            indices.sort();
                            if indices.is_empty() {
                                bail!(
                                    "该操作会移走概要或外框覆盖的全部主题，请保留至少一个关联主题"
                                )
                            };
                            if indices.last().unwrap() - indices[0] + 1 != indices.len() {
                                bail!("该操作会使概要或外框范围不连续，请将其关联主题保持相邻")
                            };
                            let container = if g.kind == "summary" {
                                "summaries"
                            } else {
                                "boundaries"
                            };
                            if let Some(c) = n.child_mut(container) {
                                if let Some(b) = c
                                    .elements_mut()
                                    .find(|e| e.attr("id") == Some(g.id.as_str()))
                                {
                                    b.set(
                                        "range",
                                        format!("({},{})", indices[0], indices.last().unwrap()),
                                    )
                                }
                            }
                        }
                    }
                }
            }
            for c in old.elements() {
                walk(c, new)?
            }
            Ok(())
        }
        walk(&before.xml, &mut self.xml)
    }
    pub fn add(&mut self, selected: &str, sibling: bool, text: &str) -> Result<String> {
        let before = self.clone();
        let parent = if sibling {
            self.parent(selected).unwrap_or_else(|| selected.into())
        } else {
            selected.into()
        };
        let p = find_mut(&mut self.xml, &parent).context("父主题不存在")?;
        let c = children_mut(p, "attached");
        let mut n = Element::new("topic");
        let id = id();
        n.set("id", &id);
        n.ensure("title").set_text(text.into());
        let at = if sibling {
            c.items
                .iter()
                .position(|x| matches!(x,Item::Element(e) if e.attr("id")==Some(selected)))
                .map(|i| i + 1)
                .unwrap_or(c.items.len())
        } else {
            c.items.len()
        };
        c.items.insert(at, Item::Element(n));
        if let Err(e) = self.fix_groups(&before) {
            *self = before;
            return Err(e);
        }
        Ok(id)
    }
    pub fn delete(&mut self, id: &str) -> Result<()> {
        if id == self.root_id() {
            bail!("中心主题不能删除")
        };
        let before = self.clone();
        if !is_attached(self.root(), id) {
            bail!("概要主题请通过其关联主题维护")
        };
        take(&mut self.xml, id).context("主题不存在")?;
        if let Err(e) = self.fix_groups(&before) {
            *self = before;
            return Err(e);
        }
        Ok(())
    }
    /// Insert a copied topic branch under another topic, including its embedded images.
    pub fn paste_branch(
        &mut self,
        parent: &str,
        mut branch: Element,
        source_entries: &BTreeMap<String, Vec<u8>>,
    ) -> Result<String> {
        if branch.local() != "topic" {
            bail!("只能粘贴主题分支")
        }
        let root_id = self.root_id();
        if parent != root_id && !is_attached(self.root(), parent) {
            bail!("目标主题不存在")
        }
        let before = self.clone();

        fn collect_ids(e: &Element, ids: &mut HashMap<String, String>) {
            if let Some(old) = e.attr("id") {
                ids.entry(old.to_owned()).or_insert_with(id);
            }
            for child in e.elements() {
                collect_ids(child, ids);
            }
        }
        fn rewrite_ids(e: &mut Element, ids: &HashMap<String, String>) {
            for (_, value) in &mut e.attrs {
                if let Some(next) = ids.get(value) {
                    *value = next.clone();
                }
            }
            for child in e.elements_mut() {
                rewrite_ids(child, ids);
            }
        }
        fn collect_images(e: &Element, paths: &mut Vec<(String, String)>) {
            if e.local() == "img" {
                if let Some(src) = e.attr("xhtml:src").or_else(|| e.attr("src")) {
                    paths.push((
                        e.attr("xhtml:src")
                            .map(|_| "xhtml:src")
                            .unwrap_or("src")
                            .to_owned(),
                        src.to_owned(),
                    ));
                }
            }
            for child in e.elements() {
                collect_images(child, paths);
            }
        }
        let mut ids = HashMap::new();
        collect_ids(&branch, &mut ids);
        rewrite_ids(&mut branch, &ids);
        let pasted_id = branch.attr("id").context("主题缺少 ID")?.to_owned();

        let mut image_paths = Vec::new();
        collect_images(&branch, &mut image_paths);
        let mut entries = (*self.entries).clone();
        let mut remapped = HashMap::<String, String>::new();
        for (attribute, src) in image_paths {
            let prefixed = src.starts_with("xap:");
            let original = src.strip_prefix("xap:").unwrap_or(&src).to_owned();
            let source = source_entries
                .get(&original)
                .with_context(|| format!("复制的图片数据不存在：{original}"))?;
            let destination = if let Some(path) = remapped.get(&original) {
                path.clone()
            } else {
                let path = match entries.get(&original) {
                    None => original.clone(),
                    Some(existing) if existing == source => original.clone(),
                    Some(_) => {
                        let filename = std::path::Path::new(&original)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("image.png");
                        let mut candidate;
                        loop {
                            candidate = format!("attachments/rustxmind-{}-{filename}", id());
                            if !entries.contains_key(&candidate) {
                                break;
                            }
                        }
                        candidate
                    }
                };
                entries.insert(path.clone(), source.clone());
                remapped.insert(original.clone(), path.clone());
                path
            };
            let replacement = if prefixed {
                format!("xap:{destination}")
            } else {
                destination
            };
            fn set_image_src(e: &mut Element, wanted: &str, value: &str, attr: &str) {
                if e.local() == "img" && e.attr(attr) == Some(wanted) {
                    e.set(attr, value.to_owned());
                }
                for child in e.elements_mut() {
                    set_image_src(child, wanted, value, attr);
                }
            }
            set_image_src(&mut branch, &src, &replacement, &attribute);
        }

        let result = (|| {
            let p = find_mut(&mut self.xml, parent).context("目标主题不存在")?;
            children_mut(p, "attached")
                .items
                .push(Item::Element(branch));
            self.entries = Arc::new(entries);
            self.fix_groups(&before)
        })();
        if let Err(e) = result {
            *self = before;
            return Err(e);
        }
        Ok(pasted_id)
    }

    pub fn move_node(&mut self, id: &str, parent: &str, index: usize) -> Result<()> {
        if id == self.root_id() || id == parent {
            bail!("不能将中心主题或主题自身移入自身")
        };
        let node = self.node(id).context("主题不存在")?;
        if find(node, parent).is_some() {
            bail!("不能移入自己的子主题")
        };
        if !is_attached(self.root(), id) {
            bail!("概要主题不能脱离关联范围")
        };
        let before = self.clone();
        let n = take(&mut self.xml, id).context("主题不存在")?;
        let result = (|| {
            let p = find_mut(&mut self.xml, parent).context("目标父主题不存在")?;
            let c = children_mut(p, "attached");
            let at = c
                .items
                .iter()
                .enumerate()
                .filter(|(_, i)| matches!(i,Item::Element(e) if e.local()=="topic"))
                .nth(index)
                .map(|(i, _)| i)
                .unwrap_or(c.items.len());
            c.items.insert(at, Item::Element(n));
            self.fix_groups(&before)
        })();
        if let Err(e) = result {
            *self = before;
            return Err(e);
        }
        Ok(())
    }
}
fn is_attached(e: &Element, id: &str) -> bool {
    topics(e, "attached")
        .iter()
        .any(|n| n.attr("id") == Some(id) || is_attached(n, id))
}
fn take(e: &mut Element, id: &str) -> Option<Element> {
    if let Some(i) = e
        .items
        .iter()
        .position(|x| matches!(x,Item::Element(n) if n.local()=="topic"&&n.attr("id")==Some(id)))
    {
        if let Item::Element(n) = e.items.remove(i) {
            return Some(n);
        }
    }
    e.elements_mut().find_map(|n| take(n, id))
}
pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .context("无法创建临时文件，请检查文件夹写入权限")?;
    temp.write_all(data)?;
    temp.as_file().sync_all()?;
    temp.persist(path)
        .map_err(|e| anyhow::anyhow!("无法替换文件（原文件保持不变）：{}", e.error))?;
    Ok(())
}
