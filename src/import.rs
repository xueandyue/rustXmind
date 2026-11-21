use crate::{
    document::{id, Document},
    xml::{Element, Item, MAX_TOPIC_DEPTH},
};
use anyhow::{ensure, Context, Result};

pub const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;
const MAX_NODES: usize = 100_000;
/// Importing deeper than this would produce a file this app can never reopen.
const MAX_DEPTH: usize = MAX_TOPIC_DEPTH;

#[derive(Default)]
struct OutlineNode {
    title: String,
    children: Vec<OutlineNode>,
}

fn create_document(root_title: &str, roots: &[OutlineNode]) -> Result<Document> {
    fn build_topic(node: &OutlineNode) -> Element {
        let mut topic = Element::new("topic");
        topic.set("id", id());
        topic.ensure("title").set_text(node.title.clone());
        if !node.children.is_empty() {
            let mut attached = Element::new("topics");
            attached.set("type", "attached");
            attached
                .items
                .extend(node.children.iter().map(build_topic).map(Item::Element));
            let mut children = Element::new("children");
            children.items.push(Item::Element(attached));
            topic.items.push(Item::Element(children));
        }
        topic
    }

    let mut doc = Document::blank();
    let root = doc.root_id();
    let root_title = if root_title.trim().is_empty() {
        "导入的大纲"
    } else {
        root_title.trim()
    };
    doc.rename(&root, root_title.to_owned())?;
    let subtrees = roots.iter().map(build_topic).collect();
    doc.append_topic_subtrees(&root, subtrees)?;
    Ok(doc)
}

fn finish_node(stack: &mut Vec<(usize, OutlineNode)>, roots: &mut Vec<OutlineNode>) {
    if let Some((_, node)) = stack.pop() {
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(node);
        } else {
            roots.push(node);
        }
    }
}

fn push_node(
    stack: &mut Vec<(usize, OutlineNode)>,
    roots: &mut Vec<OutlineNode>,
    requested_depth: usize,
    title: String,
    count: &mut usize,
) -> Result<usize> {
    ensure!(*count < MAX_NODES, "导入的大纲超过 {MAX_NODES} 个主题");
    let requested_depth = requested_depth.min(MAX_DEPTH - 1);
    while stack
        .last()
        .is_some_and(|(depth, _)| *depth >= requested_depth)
    {
        finish_node(stack, roots);
    }
    let depth = stack
        .last()
        .map(|(parent_depth, _)| requested_depth.min(parent_depth + 1))
        .unwrap_or(0);
    stack.push((
        depth,
        OutlineNode {
            title,
            children: vec![],
        },
    ));
    *count += 1;
    Ok(depth)
}

fn markdown_heading(line: &str) -> Option<(usize, &str)> {
    let line = line.trim_start();
    let level = line.chars().take_while(|ch| *ch == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = line.get(level..)?;
    if !rest.is_empty() && !rest.chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    let title = rest.trim();
    let closing_start = title.trim_end_matches('#').len();
    let title = if closing_start < title.len()
        && (closing_start == 0
            || title[..closing_start]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace))
    {
        title[..closing_start].trim_end()
    } else {
        title
    };
    Some((level - 1, title))
}

fn leading_indent_columns(line: &str) -> usize {
    line.chars()
        .take_while(|ch| matches!(ch, ' ' | '\t'))
        .map(|ch| if ch == '\t' { 2 } else { 1 })
        .sum()
}

fn markdown_setext_heading(line: &str) -> Option<usize> {
    let marker = line.trim();
    if !marker.is_empty() && marker.bytes().all(|byte| byte == b'=') {
        Some(0)
    } else if !marker.is_empty() && marker.bytes().all(|byte| byte == b'-') {
        Some(1)
    } else {
        None
    }
}

fn markdown_list_item(line: &str) -> Option<(usize, &str)> {
    let mut indent_bytes = 0;
    let mut indent_columns = 0;
    for (index, ch) in line.char_indices() {
        match ch {
            ' ' => indent_columns += 1,
            '\t' => indent_columns += 2,
            _ => {
                indent_bytes = index;
                break;
            }
        }
        indent_bytes = index + ch.len_utf8();
    }
    // Keep the trailing whitespace when looking for the marker: a bare `- ` is the export
    // form of an empty title, and trimming it first would turn the line into a setext
    // underline and silently drop the topic.
    let rest = line.get(indent_bytes..)?;
    let bytes = rest.as_bytes();
    if bytes.len() >= 2 && matches!(bytes[0], b'-' | b'*' | b'+') && bytes[1].is_ascii_whitespace()
    {
        return Some((indent_columns / 2, rest[2..].trim()));
    }
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits > 0
        && bytes
            .get(digits)
            .is_some_and(|byte| matches!(byte, b'.' | b')'))
        && bytes.get(digits + 1).is_some_and(u8::is_ascii_whitespace)
    {
        return Some((indent_columns / 2, rest[digits + 2..].trim()));
    }
    None
}

fn unescape_markdown(text: &str) -> String {
    let mut unescaped = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if let Some(after_escape) = rest.strip_prefix('\\') {
            if let Some(next) = after_escape.chars().next() {
                if next.is_ascii_punctuation() {
                    unescaped.push(next);
                } else {
                    unescaped.push('\\');
                    unescaped.push(next);
                }
                index += 1 + next.len_utf8();
            } else {
                unescaped.push('\\');
                index += 1;
            }
            continue;
        }

        let entity = [
            ("&#32;", ' '),
            ("&#9;", '\t'),
            ("&#96;", '`'),
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&amp;", '&'),
        ]
        .into_iter()
        .find(|(entity, _)| rest.starts_with(entity));
        if let Some((entity, decoded)) = entity {
            unescaped.push(decoded);
            index += entity.len();
            continue;
        }

        let ch = rest.chars().next().unwrap();
        unescaped.push(ch);
        index += ch.len_utf8();
    }
    unescaped
}

fn append_plain_text(
    stack: &mut Vec<(usize, OutlineNode)>,
    roots: &mut Vec<OutlineNode>,
    text: String,
    count: &mut usize,
) -> Result<()> {
    if let Some((_, node)) = stack.last_mut() {
        if !node.title.is_empty() {
            node.title.push('\n');
        }
        node.title.push_str(&text);
    } else {
        push_node(stack, roots, 0, text, count)?;
    }
    Ok(())
}

fn flush_pending_text(
    pending: &mut String,
    pending_indented: &mut bool,
    stack: &mut Vec<(usize, OutlineNode)>,
    roots: &mut Vec<OutlineNode>,
    count: &mut usize,
) -> Result<()> {
    if !pending.is_empty() {
        append_plain_text(stack, roots, unescape_markdown(pending), count)?;
        pending.clear();
    }
    *pending_indented = false;
    Ok(())
}

pub fn markdown(text: &str, fallback_title: &str) -> Result<Document> {
    ensure!(text.len() <= MAX_IMPORT_BYTES, "Markdown 文件超过 32 MB");
    let mut roots = Vec::new();
    let mut stack = Vec::new();
    let mut pending_text = String::new();
    let mut pending_indented = false;
    let mut heading_context = None;
    let mut list_context = None;
    let mut count = 0;
    for line in text.lines().map(|line| line.trim_start_matches('\u{feff}')) {
        if line.trim().is_empty() {
            flush_pending_text(
                &mut pending_text,
                &mut pending_indented,
                &mut stack,
                &mut roots,
                &mut count,
            )?;
            continue;
        }
        if let Some((depth, title)) = markdown_heading(line) {
            flush_pending_text(
                &mut pending_text,
                &mut pending_indented,
                &mut stack,
                &mut roots,
                &mut count,
            )?;
            let requested_depth = match list_context {
                Some((list_depth, list_indent))
                    if leading_indent_columns(line) >= (list_indent + 1) * 2 =>
                {
                    list_depth + 1 + depth
                }
                _ => {
                    list_context = None;
                    depth
                }
            };
            heading_context = Some(push_node(
                &mut stack,
                &mut roots,
                requested_depth,
                unescape_markdown(title),
                &mut count,
            )?);
            continue;
        }
        if let Some((indent, title)) = markdown_list_item(line) {
            flush_pending_text(
                &mut pending_text,
                &mut pending_indented,
                &mut stack,
                &mut roots,
                &mut count,
            )?;
            let requested_depth = heading_context
                .map(|depth| depth + 1 + indent)
                .unwrap_or(indent);
            let list_depth = push_node(
                &mut stack,
                &mut roots,
                requested_depth,
                unescape_markdown(title),
                &mut count,
            )?;
            list_context = Some((list_depth, indent));
            continue;
        }
        if let Some(depth) = markdown_setext_heading(line) {
            if !pending_text.is_empty() {
                let heading = unescape_markdown(&pending_text.replace('\n', " "));
                let requested_depth = if pending_indented {
                    stack
                        .last()
                        .map(|(parent_depth, _)| parent_depth + 1)
                        .unwrap_or(depth)
                } else {
                    depth
                };
                pending_text.clear();
                pending_indented = false;
                heading_context = Some(push_node(
                    &mut stack,
                    &mut roots,
                    requested_depth,
                    heading,
                    &mut count,
                )?);
                continue;
            }
            continue;
        }
        if pending_text.is_empty() {
            pending_indented = line.chars().next().is_some_and(char::is_whitespace);
        } else if !line.chars().next().is_some_and(char::is_whitespace) {
            pending_indented = false;
        }
        if !pending_text.is_empty() {
            pending_text.push('\n');
        }
        pending_text.push_str(line.trim());
    }
    flush_pending_text(
        &mut pending_text,
        &mut pending_indented,
        &mut stack,
        &mut roots,
        &mut count,
    )?;
    while !stack.is_empty() {
        finish_node(&mut stack, &mut roots);
    }
    ensure!(!roots.is_empty(), "Markdown 文件中没有可导入的主题");
    let (root_title, children) = if roots.len() == 1 {
        let root = roots.pop().unwrap();
        (root.title, root.children)
    } else {
        (fallback_title.to_owned(), roots)
    };
    create_document(&root_title, &children)
}

/// Collects one `<outline>` plus the nodes that belong beside it. Descendants deeper than
/// `MAX_DEPTH` are promoted to siblings of the deepest importable level instead of being
/// rejected, matching how the Markdown importer flattens over-deep documents.
fn opml_outline(element: &Element, depth: usize, count: &mut usize) -> Result<Vec<OutlineNode>> {
    ensure!(*count < MAX_NODES, "OPML 超过 {MAX_NODES} 个主题");
    *count += 1;
    let title = element
        .attr("text")
        .or_else(|| element.attr("title"))
        .map(str::to_owned)
        .or_else(|| element.child("title").map(Element::text))
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| "未命名主题".into());
    let mut node = OutlineNode {
        title,
        children: vec![],
    };
    let mut promoted = Vec::new();
    for child in element
        .elements()
        .filter(|child| child.local() == "outline")
    {
        let nodes = opml_outline(child, depth + 1, count)?;
        if depth + 1 < MAX_DEPTH {
            node.children.extend(nodes);
        } else {
            promoted.extend(nodes);
        }
    }
    let mut result = vec![node];
    result.extend(promoted);
    Ok(result)
}

pub fn opml(text: &str, fallback_title: &str) -> Result<Document> {
    ensure!(text.len() <= MAX_IMPORT_BYTES, "OPML 文件超过 32 MB");
    let root =
        Element::parse_limited(text.as_bytes(), MAX_NODES + 1024).context("OPML XML 解析失败")?;
    ensure!(root.local() == "opml", "XML 根元素不是 opml");
    let body = root.child("body").context("OPML 文件缺少 body")?;
    let mut count = 0;
    let mut nodes = Vec::new();
    for outline in body.elements().filter(|child| child.local() == "outline") {
        nodes.extend(opml_outline(outline, 0, &mut count)?);
    }
    ensure!(!nodes.is_empty(), "OPML 文件中没有 outline 项");
    let title = root
        .child("head")
        .and_then(|head| head.child("title"))
        .map(Element::text)
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| fallback_title.to_owned());
    create_document(&title, &nodes)
}
