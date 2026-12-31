use crate::xml::{Element, Item};
use anyhow::{bail, ensure, Context, Result};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    io::{Cursor, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};
static NEXT: AtomicU64 = AtomicU64::new(0);
const MAX_ARCHIVE_BYTES: usize = 128 * 1024 * 1024;
const MAX_UNCOMPRESSED_BYTES: usize = 256 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 10_000;

#[derive(Default)]
struct CountingWriter {
    position: u64,
    len: u64,
}

impl Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = u64::try_from(buf.len()).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "write length overflow")
        })?;
        self.position = self.position.checked_add(written).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "archive length overflow")
        })?;
        self.len = self.len.max(self.position);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Seek for CountingWriter {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        let position = match from {
            SeekFrom::Start(position) => i128::from(position),
            SeekFrom::Current(offset) => i128::from(self.position) + i128::from(offset),
            SeekFrom::End(offset) => i128::from(self.len) + i128::from(offset),
        };
        if !(0..=i128::from(u64::MAX)).contains(&position) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid archive seek",
            ));
        }
        self.position = position as u64;
        Ok(self.position)
    }
}

fn deflated() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)
}

/// 每个条目该用什么压缩方式。实测（15.4 MB 噪点 PNG / 4.8 MB JPEG / 193 KB 真实界面截图）：
///
/// - JPG/GIF/WebP 已经是熵编码，再 deflate 只能省 1% 左右，却要按 MB 级烧 CPU（4.8 MB 花 110 ms），
///   直接 stored。
/// - PNG 虽然也是压缩格式，但 `image` 用 fdeflate 编码，二次 deflate 还能再省 20%~40%
///   （193 KB 截图 → 135 KB），所以保留压缩；最低级别与最高级别几乎同尺寸，速度快 6 倍。
/// - BMP 是裸位图，照旧走 deflate。
fn entry_options(name: &str) -> SimpleFileOptions {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".png") {
        return deflated().compression_level(Some(1));
    }
    if [".jpg", ".jpeg", ".gif", ".webp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        return SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    }
    deflated()
}

const MANIFEST: &str = "META-INF/manifest.xml";

/// Keep foreign entries and metadata intact. Only remove paths actually
/// deleted by this edit, and backfill images written by earlier versions.
fn sync_manifest(entries: &mut BTreeMap<String, Vec<u8>>, removed: &[String]) -> Result<usize> {
    update_manifest(entries, removed, &HashMap::new())
}

fn update_manifest(
    entries: &mut BTreeMap<String, Vec<u8>>,
    removed: &[String],
    media_types: &HashMap<String, String>,
) -> Result<usize> {
    let mut manifest = match entries.get(MANIFEST) {
        Some(bytes) => Element::parse(bytes).context("无法更新图片附件清单")?,
        None => {
            let mut root = Element::new("manifest");
            root.set("xmlns", "urn:xmind:xmap:xmlns:manifest:1.0");
            root
        }
    };
    ensure!(manifest.local() == "manifest", "附件清单根元素无效");
    let removed: HashSet<_> = removed.iter().map(String::as_str).collect();
    manifest.items.retain(|item| !matches!(item, Item::Element(e)
        if e.local()=="file-entry" && e.attr("full-path").is_some_and(|path| removed.contains(path))));
    let mut known: HashSet<String> = manifest
        .elements()
        .filter(|e| e.local() == "file-entry")
        .filter_map(|e| e.attr("full-path").map(str::to_owned))
        .collect();
    let tag = manifest.name.split_once(':').map_or_else(
        || "file-entry".to_string(),
        |(prefix, _)| format!("{prefix}:file-entry"),
    );
    for path in std::iter::once("content.xml").chain(entries.keys().map(String::as_str)) {
        if path == MANIFEST || path.ends_with('/') || known.contains(path) {
            continue;
        }
        if entries.contains_key(MANIFEST)
            && !path.starts_with("attachments/rustxmind-")
            && !media_types.contains_key(path)
        {
            continue;
        }
        let mime = match path
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "xml" => "text/xml",
            "css" => "text/css",
            "pdf" => "application/pdf",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "webp" => "image/webp",
            "svg" => "image/svg+xml",
            _ => "application/octet-stream",
        };
        let mut entry = Element::new(&tag);
        entry.set("full-path", path);
        entry.set(
            "media-type",
            media_types.get(path).map_or(mime, String::as_str),
        );
        manifest.items.push(Item::Element(entry));
        known.insert(path.to_string());
    }
    let bytes = manifest.bytes();
    let len = bytes.len();
    entries.insert(MANIFEST.into(), bytes);
    Ok(len)
}

fn write_archive<W: Write + Seek>(
    mut zip: ZipWriter<W>,
    entries: &BTreeMap<String, Vec<u8>>,
    content: &[u8],
) -> Result<W> {
    for (name, bytes) in entries.iter() {
        if name == "content.xml" {
            continue;
        }
        if name.ends_with('/') {
            zip.add_directory(name, deflated())?;
        } else {
            zip.start_file(name, entry_options(name))?;
            zip.write_all(bytes)?;
        }
    }
    zip.start_file("content.xml", deflated())?;
    zip.write_all(content)?;
    Ok(zip.finish()?)
}

fn archive_size(entries: &BTreeMap<String, Vec<u8>>, content: &[u8]) -> Result<u64> {
    Ok(write_archive(ZipWriter::new(CountingWriter::default()), entries, content)?.len)
}

#[derive(Clone, Copy)]
struct ArchiveMetrics {
    archive_bytes: u64,
    content_probe_bytes: u64,
}

impl ArchiveMetrics {
    /// Upper bound for the archive size after assets were added.
    /// Deflate never expands stored bytes by more than a few bytes per block, so the raw
    /// asset size plus a per-entry header allowance is a safe over-estimate.
    fn with_added_assets(self, added_assets: usize, added_entries: usize) -> Self {
        let added = u64::try_from(added_assets)
            .unwrap_or(u64::MAX)
            .saturating_add(
                u64::try_from(added_entries)
                    .unwrap_or(u64::MAX)
                    .saturating_mul(512),
            );
        Self {
            archive_bytes: self.archive_bytes.saturating_add(added),
            content_probe_bytes: self.content_probe_bytes,
        }
    }
}

/// Re-measure exactly once the running estimate gets this close to the cap, so the
/// accumulated slack from cheaper estimates can never reject a file that still fits.
const EXACT_MEASURE_REMAINDER: u64 = (MAX_ARCHIVE_BYTES as u64) / 4;

fn validate_archive_limits(
    entries: &BTreeMap<String, Vec<u8>>,
    content: &[u8],
    previous: Option<ArchiveMetrics>,
) -> Result<ArchiveMetrics> {
    let entry_count = entries.len() + usize::from(!entries.contains_key("content.xml"));
    ensure!(
        entry_count <= MAX_ARCHIVE_ENTRIES,
        "导图条目超过 {MAX_ARCHIVE_ENTRIES} 项保存上限"
    );

    let uncompressed_bytes = entries
        .iter()
        .filter(|(name, _)| name.as_str() != "content.xml")
        .try_fold(content.len(), |total, (_, bytes)| {
            total.checked_add(bytes.len())
        })
        .context("导图解压后大小超出支持范围")?;
    ensure!(
        uncompressed_bytes <= MAX_UNCOMPRESSED_BYTES,
        "导图解压内容超过 256 MB 保存上限"
    );

    // Archives stay below ZIP32 limits, so edits only change the content entry's
    // compressed payload. The single-entry archive measures that payload delta.
    let content_probe_bytes = archive_size(&BTreeMap::new(), content)?;
    let archive_bytes = if let Some(previous) = previous {
        let estimated = previous
            .archive_bytes
            .checked_sub(previous.content_probe_bytes)
            .and_then(|assets_size| assets_size.checked_add(content_probe_bytes))
            .context("导图归档大小计算溢出")?;
        if estimated.saturating_add(EXACT_MEASURE_REMAINDER) > MAX_ARCHIVE_BYTES as u64 {
            archive_size(entries, content)?
        } else {
            estimated
        }
    } else {
        archive_size(entries, content)?
    };
    ensure!(
        archive_bytes <= MAX_ARCHIVE_BYTES as u64,
        "导图文件会超过 128 MB 保存上限"
    );
    Ok(ArchiveMetrics {
        archive_bytes,
        content_probe_bytes,
    })
}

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
    xml: Element,
    entries: Arc<BTreeMap<String, Vec<u8>>>,
    owned_attachments: HashSet<String>,
    imported_styles: HashSet<String>,
    archive_metrics: Option<ArchiveMetrics>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub topics: Vec<(String, String, usize)>,
    pub images: Vec<String>,
    pub groups: Vec<(String, String, Vec<String>)>,
}
/// A binary attachment stored beside `content.xml`. Keeping the original encoding
/// (and its extension) avoids inflating already-compressed photos into PNG.
pub struct ImageAsset {
    pub extension: &'static str,
    pub bytes: Vec<u8>,
}
impl ImageAsset {
    pub fn new(extension: &'static str, bytes: Vec<u8>) -> Self {
        Self { extension, bytes }
    }

    pub fn png(bytes: Vec<u8>) -> Self {
        Self::new("png", bytes)
    }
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
pub struct CaseInsensitivePattern {
    pattern: Vec<char>,
    prefix: Vec<usize>,
}
fn lower_search_char(c: char) -> impl Iterator<Item = char> {
    c.to_lowercase().map(|ch| if ch == 'ς' { 'σ' } else { ch })
}
impl CaseInsensitivePattern {
    pub fn new(search: &str) -> Self {
        let pattern = search
            .chars()
            .flat_map(lower_search_char)
            .collect::<Vec<_>>();
        let mut prefix = vec![0; pattern.len()];
        for index in 1..pattern.len() {
            let mut matched = prefix[index - 1];
            while matched > 0 && pattern[index] != pattern[matched] {
                matched = prefix[matched - 1];
            }
            if pattern[index] == pattern[matched] {
                matched += 1;
            }
            prefix[index] = matched;
        }
        Self { pattern, prefix }
    }

    fn scan(&self, text: &str, mut visit: impl FnMut(usize, usize) -> bool) {
        if self.pattern.is_empty() {
            return;
        }
        let mut matched = 0;
        let mut lowered_index = 0;
        let mut lowered_starts = vec![None; self.pattern.len()];
        for (original_start, ch) in text.char_indices() {
            let original_end = original_start + ch.len_utf8();
            let mut lowered_chars = lower_search_char(ch).peekable();
            let mut first_lowered_char = true;
            while let Some(lowered_char) = lowered_chars.next() {
                let is_last_lowered_char = lowered_chars.peek().is_none();
                lowered_starts[lowered_index % self.pattern.len()] =
                    first_lowered_char.then_some(original_start);
                first_lowered_char = false;

                while matched > 0 && lowered_char != self.pattern[matched] {
                    matched = self.prefix[matched - 1];
                }
                if lowered_char == self.pattern[matched] {
                    matched += 1;
                }
                if matched == self.pattern.len() {
                    let start = lowered_index + 1 - self.pattern.len();
                    if let Some(original_match_start) =
                        lowered_starts[start % self.pattern.len()].filter(|_| is_last_lowered_char)
                    {
                        if !visit(original_match_start, original_end) {
                            return;
                        }
                        matched = 0;
                    } else {
                        matched = self.prefix[matched - 1];
                    }
                }
                lowered_index += 1;
            }
        }
    }

    pub fn contains(&self, text: &str) -> bool {
        let mut found = false;
        self.scan(text, |_, _| {
            found = true;
            false
        });
        found
    }

    fn replace_with_budget(
        &self,
        text: &str,
        replacement: &str,
        remaining_bytes: &mut usize,
    ) -> Result<(String, usize)> {
        let mut output = String::new();
        let mut original_cursor = 0;
        let mut output_len = 0usize;
        let mut count = 0;
        let mut exceeded_budget = false;
        self.scan(text, |start, end| {
            let prefix_len = start - original_cursor;
            let Some(next_len) = output_len
                .checked_add(prefix_len)
                .and_then(|len| len.checked_add(replacement.len()))
            else {
                exceeded_budget = true;
                return false;
            };
            if next_len > *remaining_bytes {
                exceeded_budget = true;
                return false;
            }
            output.push_str(&text[original_cursor..start]);
            output.push_str(replacement);
            output_len = next_len;
            original_cursor = end;
            count += 1;
            true
        });
        if exceeded_budget {
            bail!("批量替换后的标题文字超过支持上限")
        }
        if count == 0 {
            return Ok((String::new(), 0));
        }
        let tail = &text[original_cursor..];
        let final_len = output_len
            .checked_add(tail.len())
            .context("批量替换后的标题文字超过支持上限")?;
        ensure!(
            final_len <= *remaining_bytes,
            "批量替换后的标题文字超过支持上限"
        );
        output.push_str(tail);
        *remaining_bytes -= final_len;
        Ok((output, count))
    }
}
pub fn contains_case_insensitive(text: &str, search: &str) -> bool {
    CaseInsensitivePattern::new(search).contains(text)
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
fn validate_content(content: &[u8]) -> Result<()> {
    if let Some(c) = content
        .iter()
        .find(|&&c| c < 32 && !matches!(c, 9 | 10 | 13))
    {
        bail!("内容包含 XML 不支持的控制字符 U+{c:04X}")
    }
    Element::parse(content).context("内容无效或层级过深")?;
    Ok(())
}

pub fn note_text(topic: &Element) -> String {
    fn collect(e: &Element, out: &mut String) {
        match e.local() {
            "br" => {
                out.push('\n');
                return;
            }
            "style" | "script" => return,
            _ => {}
        }
        for item in &e.items {
            match item {
                Item::Text(t) if !t.trim().is_empty() || !t.contains('\n') => out.push_str(t),
                Item::Element(child) => collect(child, out),
                _ => {}
            }
        }
        if matches!(e.local(), "p" | "div" | "li" | "tr") && !out.ends_with('\n') {
            out.push('\n')
        }
    }
    let Some(notes) = topic.child("notes") else {
        return String::new();
    };
    let mut text = notes.child("plain").map(Element::text).unwrap_or_default();
    if text.trim().is_empty() {
        if let Some(html) = notes.child("html") {
            text.clear();
            collect(html, &mut text);
            if text.ends_with('\n') {
                text.pop();
            }
        }
    }
    text
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PasteMode {
    CrossDocument,
    LocalCopy,
    LocalCut,
}

impl Document {
    pub fn xml(&self) -> &Element {
        &self.xml
    }

    pub fn entries(&self) -> &BTreeMap<String, Vec<u8>> {
        self.entries.as_ref()
    }

    /// 附件表的共享句柄，克隆只加引用计数。给后台解码线程用：整表交给它，
    /// 它自己按路径取字节，主线程不用先复制一份几十 MB 的附件。
    pub fn entries_shared(&self) -> Arc<BTreeMap<String, Vec<u8>>> {
        Arc::clone(&self.entries)
    }

    /// Mutable XML access for tests and tools that build fixtures by hand.
    /// It drops the cached size budget because the edit bypasses validation.
    pub fn xml_mut(&mut self) -> &mut Element {
        self.archive_metrics = None;
        &mut self.xml
    }

    /// Mutable attachment access, used by tests and importers that supply assets.
    pub fn entries_mut(&mut self) -> &mut BTreeMap<String, Vec<u8>> {
        self.archive_metrics = None;
        Arc::make_mut(&mut self.entries)
    }

    fn validate_current_archive(&mut self) -> Result<()> {
        let content = self.xml.bytes();
        validate_content(&content)?;
        let metrics =
            validate_archive_limits(self.entries.as_ref(), &content, self.archive_metrics)?;
        self.archive_metrics = Some(metrics);
        Ok(())
    }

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
        entries.insert("meta.xml".into(),concat!(r#"<?xml version="1.0" encoding="UTF-8"?><meta xmlns="urn:xmind:xmap:xmlns:meta:2.0" version="2.0"><Creator><Name>RustXmind</Name><Version>"#, env!("CARGO_PKG_VERSION"), r#"</Version></Creator></meta>"#).as_bytes().to_vec());
        entries.insert("styles.xml".into(),br#"<?xml version="1.0" encoding="UTF-8"?><xmap-styles xmlns="urn:xmind:xmap:xmlns:style:2.0" version="2.0"/>"#.to_vec());
        sync_manifest(&mut entries, &[]).expect("new manifest");
        Self {
            xml: root,
            entries: Arc::new(entries),
            owned_attachments: HashSet::new(),
            imported_styles: HashSet::new(),
            archive_metrics: None,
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
        Self::from_bytes(&Self::read_archive(p)?)
    }
    pub fn read_archive(p: &Path) -> Result<Vec<u8>> {
        let file = std::fs::File::open(p).with_context(|| format!("无法读取 {}", p.display()))?;
        ensure!(
            file.metadata()?.len() <= MAX_ARCHIVE_BYTES as u64,
            "文件超过 128 MB"
        );
        let mut data = Vec::new();
        file.take(MAX_ARCHIVE_BYTES as u64 + 1)
            .read_to_end(&mut data)?;
        ensure!(data.len() <= MAX_ARCHIVE_BYTES, "文件超过 128 MB");
        Ok(data)
    }
    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        if data.len() > MAX_ARCHIVE_BYTES {
            bail!("文件超过 128 MB")
        };
        let mut z = ZipArchive::new(Cursor::new(data))
            .context("不是有效的 XMind ZIP 文件，可能已经损坏")?;
        if z.len() > MAX_ARCHIVE_ENTRIES {
            bail!("文件条目过多")
        };
        let mut entries = BTreeMap::new();
        let mut total = 0;
        let mut content_compressed = 0u64;
        for i in 0..z.len() {
            let f = z.by_index(i)?;
            total += f.size();
            if total > MAX_UNCOMPRESSED_BYTES as u64 {
                bail!("解压内容超过安全上限 256 MB")
            };
            let name = f.name().to_string();
            if name == "content.xml" {
                content_compressed = f.compressed_size();
            }
            let mut b = vec![];
            f.take(MAX_UNCOMPRESSED_BYTES as u64 + 1)
                .read_to_end(&mut b)?;
            if b.len() > MAX_UNCOMPRESSED_BYTES {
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
        let owned_attachments = entries
            .keys()
            .filter(|name| name.starts_with("attachments/rustxmind-"))
            .cloned()
            .collect();
        // Seed the size budget from what we just read: the file length is the exact
        // archive size, and the content entry's compressed size is what the single-entry
        // probe would measure. This keeps the first edit from re-compressing every asset.
        let archive_metrics = Some(ArchiveMetrics {
            archive_bytes: u64::try_from(data.len()).unwrap_or(u64::MAX),
            content_probe_bytes: content_compressed.saturating_add(160),
        });
        let d = Self {
            xml,
            entries: Arc::new(entries),
            owned_attachments,
            imported_styles: HashSet::new(),
            archive_metrics,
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
        // Topic depth needs no separate check: `Element::parse` already refuses files whose
        // element stack exceeds `xml::MAX_ELEMENT_DEPTH`, and `xml::MAX_TOPIC_DEPTH` keeps
        // everything the importers create inside that budget.
        for (id, _, _) in &snap.topics {
            if id.is_empty() || !ids.insert(id) {
                bail!("主题 ID 缺失或重复")
            };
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
        fn walk(e: &Element, depth: usize, s: &mut Snapshot, entries: &BTreeMap<String, Vec<u8>>) {
            if e.local() == "topic" {
                s.topics
                    .push((e.attr("id").unwrap_or("").into(), title(e), depth));
                for g in groups(e) {
                    s.groups.push((g.id, g.kind, g.members));
                }
            }
            if e.local() == "img" {
                if let Some(src) = e
                    .attr("xhtml:src")
                    .or_else(|| e.attr("src"))
                    .filter(|s| is_embedded_image(s))
                {
                    s.images.push(resolve_asset(entries, src.trim()).0.into())
                }
            }
            for c in e.elements() {
                walk(c, depth + usize::from(c.local() == "topic"), s, entries)
            }
        }
        let mut s = Snapshot {
            topics: vec![],
            images: vec![],
            groups: vec![],
        };
        walk(self.root(), 1, &mut s, self.entries());
        s
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let content = self.xml.bytes();
        Ok(
            write_archive(ZipWriter::new(Cursor::new(vec![])), &self.entries, &content)?
                .into_inner(),
        )
    }
    pub fn validated_bytes(&self) -> Result<Vec<u8>> {
        let bytes = self.bytes()?;
        Self::from_bytes(&bytes).context("保存前完整性校验失败")?;
        Ok(bytes)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        atomic_write(path, &self.validated_bytes()?)
    }
    /// 兼容旧调用方，自动暂存也必须通过保存前校验。
    pub fn save_unchecked_for_autosave(&self, path: &Path) -> Result<()> {
        self.save(path)
    }
    pub fn note(&self, id: &str) -> String {
        self.node(id).map(note_text).unwrap_or_default()
    }
    pub fn has_rich_note(&self, id: &str) -> bool {
        self.node(id)
            .and_then(|n| n.child("notes"))
            .and_then(|n| n.child("html"))
            .is_some()
    }

    pub fn set_note(&mut self, id: &str, text: String) -> Result<()> {
        let mut next = self.clone();
        let topic = find_mut(&mut next.xml, id).context("找不到主题")?;
        if let Some(notes) = topic.child("notes") {
            ensure!(
                notes.child("html").is_none(),
                "此备注含富文本，为保留原格式仅支持查看"
            );
        }
        if self.note(id) == text {
            return Ok(());
        }
        topic.ensure("notes").ensure("plain").set_text(text);
        next.validate_current_archive()?;
        *self = next;
        Ok(())
    }

    pub fn paste_outline(&mut self, parent: &str, lines: &[String]) -> Result<Vec<String>> {
        let mut next = self.clone();
        let mut stack: Vec<(usize, String)> = Vec::new();
        let mut ids = Vec::new();
        for line in lines.iter().filter(|s| !s.trim().is_empty()) {
            let indent = line
                .chars()
                .take_while(|c| c.is_whitespace())
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum::<usize>();
            while stack.last().is_some_and(|(n, _)| *n >= indent) {
                stack.pop();
            }
            ensure!(stack.len() < crate::xml::MAX_TOPIC_DEPTH, "粘贴层级过深");
            let target = stack.last().map_or(parent, |(_, id)| id.as_str());
            let node = find_mut(&mut next.xml, target).context("找不到父主题")?;
            let mut child = Element::new("topic");
            let key = id();
            child.set("id", &key);
            child.ensure("title").set_text(line.trim().to_owned());
            children_mut(node, "attached")
                .items
                .push(Item::Element(child));
            stack.push((indent, key.clone()));
            ids.push(key);
        }
        next.validate_current_archive()?;
        *self = next;
        Ok(ids)
    }

    pub fn rename(&mut self, id: &str, text: String) -> Result<()> {
        let existing = find(&self.xml, id).context("找不到主题")?;
        if title(existing) == text {
            return Ok(());
        }
        let before = self.xml.clone();
        find_mut(&mut self.xml, id)
            .context("找不到主题")?
            .ensure("title")
            .set_text(text);
        if let Err(error) = self.validate_current_archive() {
            self.xml = before;
            return Err(error.context("修改标题后会超出导图保存限制"));
        }
        Ok(())
    }
    pub fn replace_titles(&mut self, search: &str, replacement: &str) -> Result<usize> {
        if search.is_empty() {
            bail!("查找内容不能为空")
        }
        let pattern = CaseInsensitivePattern::new(search);
        fn walk(
            e: &mut Element,
            pattern: &CaseInsensitivePattern,
            replacement: &str,
            remaining_bytes: &mut usize,
            count: &mut usize,
        ) -> Result<()> {
            if e.local() == "topic" {
                let old = title(e);
                let (new, matches) =
                    pattern.replace_with_budget(&old, replacement, remaining_bytes)?;
                if matches > 0 {
                    *count += matches;
                    if new != old {
                        e.ensure("title").set_text(new);
                    }
                }
            }
            for child in e.elements_mut() {
                walk(child, pattern, replacement, remaining_bytes, count)?;
            }
            Ok(())
        }
        let before = self.xml.clone();
        let mut remaining_bytes = MAX_UNCOMPRESSED_BYTES;
        let mut count = 0;
        if let Err(error) = walk(
            &mut self.xml,
            &pattern,
            replacement,
            &mut remaining_bytes,
            &mut count,
        ) {
            self.xml = before;
            return Err(error);
        }
        if count > 0 {
            if let Err(error) = self.validate_current_archive() {
                self.xml = before;
                return Err(error.context("批量替换后会超出导图保存限制"));
            }
        }
        Ok(count)
    }
    pub fn add_image(&mut self, topic_id: &str, png: Vec<u8>) -> Result<()> {
        self.add_images(topic_id, vec![ImageAsset::png(png)])
    }
    /// Inserts images right after the topic title, matching XMind 8's element order,
    /// and keeps their original encoding instead of re-encoding to PNG.
    ///
    /// XMind writes these as `<xhtml:img xhtml:src="xap:attachments/…">`; a bare `<img>`
    /// lands in the default namespace and XMind ignores it, so the prefix matters.
    pub fn add_images(&mut self, topic_id: &str, assets: Vec<ImageAsset>) -> Result<()> {
        if assets.is_empty() {
            return Ok(());
        }
        ensure!(find(&self.xml, topic_id).is_some(), "找不到主题");

        let mut entries = (*self.entries).clone();
        let mut images = Vec::with_capacity(assets.len());
        let mut added_paths = Vec::with_capacity(assets.len());
        let mut added_assets = 0usize;
        let mut xml_growth = 0usize;
        for asset in assets {
            ensure!(
                matches!(asset.extension, "png" | "jpg" | "gif" | "bmp"),
                "不支持的图片格式：{}",
                asset.extension
            );
            let path = loop {
                let candidate = format!("attachments/rustxmind-{}.{}", id(), asset.extension);
                if !entries.contains_key(&candidate) {
                    break candidate;
                }
            };
            let mut image = Element::new("xhtml:img");
            image.set("xhtml:src", format!("xap:{path}"));
            let mut serialized = String::new();
            image.write(&mut serialized);
            xml_growth = xml_growth
                .checked_add(serialized.len())
                .context("导图 XML 大小超出支持范围")?;
            added_assets = added_assets
                .checked_add(asset.bytes.len())
                .context("导图附件大小超出支持范围")?;
            entries.insert(path.clone(), asset.bytes);
            added_paths.push(path);
            images.push(image);
        }

        added_assets = added_assets
            .checked_add(sync_manifest(&mut entries, &[])?)
            .context("导图附件大小超出支持范围")?;
        let entry_count = entries.len() + usize::from(!entries.contains_key("content.xml"));
        ensure!(
            entry_count <= MAX_ARCHIVE_ENTRIES,
            "添加图片后导图条目会超过 {MAX_ARCHIVE_ENTRIES} 项保存上限"
        );

        let asset_bytes = entries
            .iter()
            .filter(|(name, _)| name.as_str() != "content.xml")
            .try_fold(0usize, |total, (_, bytes)| total.checked_add(bytes.len()))
            .context("导图附件大小超出支持范围")?;
        let total_bytes = asset_bytes
            .checked_add(self.xml.bytes().len())
            .and_then(|total| total.checked_add(xml_growth))
            .context("导图总大小超出支持范围")?;
        ensure!(
            total_bytes <= MAX_UNCOMPRESSED_BYTES,
            "添加图片后导图会超过 256 MB 保存上限"
        );

        let before = self.xml.clone();
        if self.xml.attr("xmlns:xhtml").is_none() {
            self.xml.set("xmlns:xhtml", "http://www.w3.org/1999/xhtml");
        }
        {
            let topic = find_mut(&mut self.xml, topic_id).context("找不到主题")?;
            let at = topic
                .items
                .iter()
                .position(|item| matches!(item, Item::Element(e) if e.local() == "title"))
                .map(|index| index + 1)
                .unwrap_or(0);
            topic
                .items
                .splice(at..at, images.into_iter().map(Item::Element));
        }
        let candidate_content = self.xml.bytes();
        let previous = self
            .archive_metrics
            .map(|metrics| metrics.with_added_assets(added_assets, added_paths.len()));
        let metrics = match validate_content(&candidate_content)
            .and_then(|_| validate_archive_limits(&entries, &candidate_content, previous))
        {
            Ok(metrics) => metrics,
            Err(error) => {
                self.xml = before;
                return Err(error.context("添加图片后会超出导图保存限制"));
            }
        };
        self.entries = Arc::new(entries);
        self.owned_attachments.extend(added_paths);
        self.archive_metrics = Some(metrics);
        Ok(())
    }
    pub(crate) fn append_topic_subtrees(
        &mut self,
        parent_id: &str,
        subtrees: Vec<Element>,
    ) -> Result<()> {
        if subtrees.is_empty() {
            return Ok(());
        }
        let before = self.xml.clone();
        if subtrees
            .iter()
            .any(|topic| topic.local() != "topic" || topic.attr("id").is_none())
        {
            bail!("导入的子主题结构无效")
        }
        let parent = find_mut(&mut self.xml, parent_id).context("找不到父主题")?;
        children_mut(parent, "attached")
            .items
            .extend(subtrees.into_iter().map(Item::Element));
        if let Err(error) = self.validate_current_archive() {
            self.xml = before;
            return Err(error.context("导入主题后会超出导图保存限制"));
        }
        Ok(())
    }
    pub fn add_children(&mut self, parent: &str, texts: &[String]) -> Result<Vec<String>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let added_text_bytes = texts
            .iter()
            .try_fold(0usize, |total, text| total.checked_add(text.len()))
            .context("批量粘贴的文字总大小超出支持范围")?;
        ensure!(
            added_text_bytes <= MAX_UNCOMPRESSED_BYTES,
            "批量粘贴的文字超过 256 MB 支持上限"
        );

        let before = self.xml.clone();
        let mut ids = Vec::with_capacity(texts.len());
        {
            let topic = find_mut(&mut self.xml, parent).context("找不到父主题")?;
            let children = children_mut(topic, "attached");
            for text in texts {
                let mut child = Element::new("topic");
                let child_id = id();
                child.set("id", &child_id);
                child.ensure("title").set_text(text.clone());
                children.items.push(Item::Element(child));
                ids.push(child_id);
            }
        }
        if let Err(error) = self.validate_current_archive() {
            self.xml = before;
            return Err(error.context("批量粘贴后会超出导图保存限制"));
        }
        Ok(ids)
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
                        // Structural edits change attached topics, never the order of
                        // boundary/summary elements in their respective containers.
                        let mut boundary_index = 0;
                        let mut summary_index = 0;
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
                            let index = if g.kind == "summary" {
                                &mut summary_index
                            } else {
                                &mut boundary_index
                            };
                            let b = n
                                .child_mut(container)
                                .and_then(|c| {
                                    c.elements_mut()
                                        .filter(|e| e.local() == g.kind.as_str())
                                        .nth(*index)
                                })
                                .context("找不到原有的概要或外框")?;
                            *index += 1;
                            b.set(
                                "range",
                                format!("({},{})", indices[0], indices.last().unwrap()),
                            );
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
        let kind = if sibling
            && topics(p, "detached")
                .iter()
                .any(|t| t.attr("id") == Some(selected))
        {
            "detached"
        } else {
            "attached"
        };
        let c = children_mut(p, kind);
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
        let result = (|| {
            self.fix_groups(&before)?;
            self.validate_current_archive()
                .context("添加主题后会超出导图保存限制")
        })();
        if let Err(e) = result {
            *self = before;
            return Err(e);
        }
        Ok(id)
    }
    pub fn can_delete(&self, id: &str) -> bool {
        self.parent(id)
            .and_then(|parent| self.node(&parent))
            .is_some_and(|p| {
                ["attached", "detached"]
                    .iter()
                    .any(|kind| topics(p, kind).iter().any(|n| n.attr("id") == Some(id)))
            })
    }

    /// Validate the entire selection before removing even the first branch.
    pub fn validate_cut_assets(&self, roots: &[String]) -> Result<()> {
        let mut ids = HashSet::new();
        let mut paths = Vec::new();
        let mut pending = Vec::new();
        for key in roots {
            let node = self.node(key).context("剪切的主题不存在")?;
            collect_topic_ids(node, &mut ids);
            collect_assets(node, &mut paths);
            collect_style_refs(node, &mut pending);
        }
        if let Some(links) = self
            .xml
            .child("sheet")
            .and_then(|s| s.child("relationships"))
        {
            for link in links.elements().filter(|e| e.local() == "relationship") {
                if ["end1", "end2"]
                    .iter()
                    .any(|key| link.attr(key).is_some_and(|id| ids.contains(id)))
                {
                    collect_assets(link, &mut paths);
                    collect_style_refs(link, &mut pending);
                }
            }
        }
        for style in style_dependencies(self.entries(), pending)?.styles {
            collect_assets(&style, &mut paths);
        }
        stylesheet_dependencies(self.entries(), &mut paths)?;
        for (_, src) in paths {
            let (path, _) = resolve_asset(self.entries(), &src);
            ensure!(
                self.entries.contains_key(path),
                "附件不存在，已取消剪切：{path}"
            );
        }
        Ok(())
    }

    // Never infer ownership from a style name. Keep all pre-existing styles
    // and their transitive dependencies, even when no topic uses them.
    fn prune_imported_styles(&mut self) {
        if self.imported_styles.is_empty() {
            return;
        }
        let Some(mut styles) = self
            .entries
            .get("styles.xml")
            .and_then(|b| Element::parse(b).ok())
        else {
            return;
        };
        let mut pending = Vec::new();
        collect_style_refs(&self.xml, &mut pending);
        let mut owned = HashMap::new();
        for style in definitions(&styles) {
            if let Some(key) = style
                .attr("id")
                .filter(|k| self.imported_styles.contains(*k))
            {
                owned.insert(key, style);
            } else {
                collect_style_refs(style, &mut pending);
            }
        }
        while let Some(key) = pending.pop() {
            if let Some(style) = owned.remove(key.as_str()) {
                collect_style_refs(style, &mut pending);
            }
        }
        if owned.is_empty() {
            return;
        }
        let unused: HashSet<String> = owned.into_keys().map(str::to_owned).collect();
        for group in styles.elements_mut().filter(|g| g.local() == "styles") {
            group.items.retain(|item| !matches!(item, Item::Element(e) if e.local()=="style" && e.attr("id").is_some_and(|id|unused.contains(id))));
        }
        self.imported_styles.retain(|key| !unused.contains(key));
        self.entries_mut()
            .insert("styles.xml".into(), styles.bytes());
    }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        if id == self.root_id() {
            bail!("中心主题不能删除")
        };
        let before = self.clone();
        if !self.can_delete(id) {
            bail!("概要主题请通过其关联主题维护")
        };
        let removed = take(&mut self.xml, id).context("主题不存在")?;
        let mut ids = HashSet::new();
        collect_topic_ids(&removed, &mut ids);
        if let Some(links) = self
            .xml
            .child_mut("sheet")
            .and_then(|sheet| sheet.child_mut("relationships"))
        {
            links.items.retain(|item| {
                !matches!(item, Item::Element(link)
                if link.local() == "relationship" && ["end1", "end2"].iter()
                    .any(|key| link.attr(key).is_some_and(|id| ids.contains(id))))
            });
        }
        if let Err(e) = self.fix_groups(&before) {
            *self = before;
            return Err(e);
        }
        clean_links(&mut self.xml, &ids);
        self.prune_imported_styles();
        let mut references = Vec::new();
        collect_assets(&self.xml, &mut references);
        // An imported style can be the last owner of an embedded image.
        if let Some(bytes) = self.entries.get("styles.xml") {
            if let Ok(styles) = Element::parse(bytes) {
                collect_assets(&styles, &mut references);
            } else {
                // Unknown style references: do not garbage-collect attachments.
                references.extend(
                    self.owned_attachments
                        .iter()
                        .map(|path| (String::new(), path.clone())),
                );
            }
        }
        if stylesheet_dependencies(self.entries(), &mut references).is_err() {
            // Unknown encoding: keep attachments rather than guessing which are unused.
            references.extend(
                self.owned_attachments
                    .iter()
                    .map(|p| (String::new(), p.clone())),
            );
        }
        let referenced_images = references
            .into_iter()
            .map(|(_, src)| resolve_asset(self.entries(), &src).0.to_owned())
            .collect::<HashSet<_>>();
        let unused_attachments = self
            .owned_attachments
            .difference(&referenced_images)
            .cloned()
            .collect::<Vec<_>>();
        if !unused_attachments.is_empty() {
            let mut entries = (*self.entries).clone();
            for path in &unused_attachments {
                entries.remove(path);
            }
            if let Err(error) = sync_manifest(&mut entries, &unused_attachments) {
                *self = before;
                return Err(error);
            }
            for path in unused_attachments {
                self.owned_attachments.remove(&path);
            }
            self.entries = Arc::new(entries);
            self.archive_metrics = None;
        }
        if let Err(e) = self.validate_current_archive() {
            *self = before;
            return Err(e.context("删除主题后导图校验失败"));
        }
        Ok(())
    }
    /// Insert a copied topic branch under another topic, including its embedded images.
    pub fn paste_branch(
        &mut self,
        parent: &str,
        branch: Element,
        source_entries: &BTreeMap<String, Vec<u8>>,
    ) -> Result<String> {
        self.insert_branches(
            parent,
            vec![branch],
            source_entries,
            None,
            PasteMode::CrossDocument,
        )
    }

    /// Remap all selected roots together so links between siblings survive.
    pub fn paste_branches(
        &mut self,
        parent: &str,
        source: &Document,
        roots: &[String],
    ) -> Result<String> {
        self.paste_from_document(parent, source, roots, PasteMode::CrossDocument)
    }

    pub fn copy_within_document(
        &mut self,
        parent: &str,
        source: &Document,
        roots: &[String],
    ) -> Result<String> {
        self.paste_from_document(parent, source, roots, PasteMode::LocalCopy)
    }

    /// Only for cuts originating in this open document.
    pub fn restore_cut_branches(
        &mut self,
        parent: &str,
        source: &Document,
        roots: &[String],
    ) -> Result<String> {
        self.paste_from_document(parent, source, roots, PasteMode::LocalCut)
    }

    fn paste_from_document(
        &mut self,
        parent: &str,
        source: &Document,
        roots: &[String],
        mode: PasteMode,
    ) -> Result<String> {
        let branches = roots
            .iter()
            .map(|id| source.node(id).cloned().context("剪贴板中的主题已经失效"))
            .collect::<Result<Vec<_>>>()?;
        self.insert_branches(
            parent,
            branches,
            source.entries(),
            source.xml.child("sheet"),
            mode,
        )
    }

    fn insert_branches(
        &mut self,
        parent: &str,
        mut branches: Vec<Element>,
        source_entries: &BTreeMap<String, Vec<u8>>,
        source_sheet: Option<&Element>,
        mode: PasteMode,
    ) -> Result<String> {
        if branches.is_empty() || branches.iter().any(|branch| branch.local() != "topic") {
            bail!("只能粘贴主题分支")
        }
        if self.node(parent).is_none() {
            bail!("目标主题不存在")
        }
        let before = self.clone();

        fn collect_ids(e: &Element, ids: &mut HashMap<String, String>) {
            if e.local() == "html" {
                return;
            }
            if e.local() != "topic" {
                if let Some(old) = e.attr("id") {
                    ids.entry(old.to_owned()).or_insert_with(id);
                }
            }
            for child in e.elements() {
                collect_ids(child, ids);
            }
        }
        fn rewrite_ids(
            e: &mut Element,
            ids: &HashMap<String, String>,
            topics: &HashMap<String, String>,
            live: &HashSet<&str>,
            sheets: &mut NoteSheets,
        ) -> Result<()> {
            if e.local() == "html" {
                // HTML fragments are scoped to this note, not to the XMind sheet.
                let mut anchors = HashMap::new();
                collect_anchors(e, &mut anchors);
                rewrite_note(e, &anchors, topics, live);
                return sheets.scope(e, &anchors);
            }
            let is_topic = e.local() == "topic";
            e.attrs.retain_mut(|(key, value)| {
                if is_link_attr(key) {
                    return rewrite_topic_link(value, topics, live);
                }
                let map = match key.as_str() {
                    "id" if !is_topic => ids,
                    "id" | "topic-id" | "end1" | "end2" => topics,
                    _ => return true,
                };
                if let Some(next) = map.get(value) {
                    *value = next.clone();
                }
                true
            });
            for child in e.elements_mut() {
                rewrite_ids(child, ids, topics, live, sheets)?;
            }
            Ok(())
        }
        let mut ids = HashMap::new();
        let mut topic_ids = HashSet::new();
        for branch in &branches {
            collect_ids(branch, &mut ids);
            collect_topic_ids(branch, &mut topic_ids);
        }
        // Undo may already have restored the cut. Paste as a copy in that
        // case, without redirecting existing links or duplicating outer edges.
        let mut live = HashSet::new();
        if mode != PasteMode::CrossDocument {
            collect_topic_ids(self.root(), &mut live);
        }
        let restore = mode == PasteMode::LocalCut && live.is_disjoint(&topic_ids);
        let topic_map: HashMap<String, String> = topic_ids
            .iter()
            .map(|&old| (old.to_owned(), if restore { old.to_owned() } else { id() }))
            .collect();
        let mut incoming = HashMap::new();
        if let Some(sheet) = source_sheet.filter(|_| restore) {
            collect_incoming(sheet, &topic_ids, &mut incoming);
        }
        let mut relationships = source_sheet
            .and_then(|s| s.child("relationships"))
            .into_iter()
            .flat_map(|links| links.elements())
            .filter(|link| {
                let (Some(a), Some(b)) = (link.attr("end1"), link.attr("end2")) else {
                    return false;
                };
                let (inside_a, inside_b) = (topic_ids.contains(a), topic_ids.contains(b));
                link.local() == "relationship"
                    && ((inside_a && inside_b)
                        || (restore
                            && ((inside_a && live.contains(b)) || (inside_b && live.contains(a)))))
            })
            .cloned()
            .collect::<Vec<_>>();
        for link in &relationships {
            collect_ids(link, &mut ids);
        }
        let mut note_sheets = NoteSheets {
            entries: Cow::Borrowed(source_entries),
            extra_bytes: 0,
        };
        let mut asset_paths = Vec::new();
        for node in branches.iter_mut().chain(&mut relationships) {
            rewrite_ids(node, &ids, &topic_map, &live, &mut note_sheets)?;
            collect_assets(node, &mut asset_paths);
        }
        let source_entries = note_sheets.entries.as_ref();
        // Undo can roll back styles that still exist in the same tab's clipboard snapshot.
        let mut styles = if mode == PasteMode::CrossDocument
            || source_entries.get("styles.xml") != self.entries().get("styles.xml")
        {
            import_styles(
                source_entries,
                self.entries(),
                &self.xml,
                &mut branches,
                &mut relationships,
            )?
        } else {
            None
        };
        if let Some(plan) = &styles {
            for style in &plan.imported {
                collect_assets(style, &mut asset_paths);
            }
        }
        let sheets = stylesheet_dependencies(source_entries, &mut asset_paths)?;
        let pasted_id = branches[0].attr("id").context("主题缺少 ID")?.to_owned();
        let original_parent = source_sheet
            .filter(|_| restore)
            .and_then(|sheet| find(sheet, parent));
        let moved_roots: HashSet<String> = branches
            .iter()
            .filter(|_| restore)
            .filter_map(|e| e.attr("id").map(str::to_owned))
            .collect();
        fn uses_xhtml(e: &Element) -> bool {
            e.name.starts_with("xhtml:")
                || e.attrs.iter().any(|(key, _)| key.starts_with("xhtml:"))
                || e.elements().any(uses_xhtml)
        }
        let needs_xhtml = branches.iter().chain(&relationships).any(uses_xhtml);
        let mut entries = (*self.entries).clone();
        let mut remapped = HashMap::<String, String>::new();
        let mut added_paths = Vec::new();
        let mut added_assets = 0usize;
        // Decide reuse for all references to a file together. A destination entry
        // such as "report.pdf#page=2" would shadow a fragment of "report.pdf".
        struct Reference<'a> {
            url: &'a str,
            suffix: &'a str,
            kind: &'a str,
        }
        let mut references: HashMap<&str, Vec<Reference>> = HashMap::new();
        for (kind, url) in &asset_paths {
            let (base, suffix) = resolve_asset(source_entries, url);
            references
                .entry(base)
                .or_default()
                .push(Reference { url, suffix, kind });
        }
        // Reuse exact image bytes before comparing styles. Restrict candidates
        // to managed images and avoid changing fragment resolution.
        let mut images = HashMap::new();
        for (path, bytes) in self.entries.iter() {
            if self.owned_attachments.contains(path) {
                if let Some(ext) = image_extension(path) {
                    images
                        .entry((ext, bytes.len()))
                        .or_insert_with(Vec::new)
                        .push(path);
                }
            }
        }
        let mut replacements = HashMap::new();
        for (_, src) in &asset_paths {
            let prefixed = src.starts_with("xap:");
            let (path, fragment) = resolve_asset(source_entries, src);
            let original = path.to_owned();
            let source = source_entries
                .get(&original)
                .with_context(|| format!("复制的附件数据不存在：{original}"))?;
            let destination = if let Some(path) = remapped.get(&original) {
                path.clone()
            } else {
                // Never rewrite an existing target sheet when its dependencies move.
                // A query on a stylesheet URL should not constrain an unrelated
                // srcset candidate. Verify each spelling against the target ZIP.
                let safe_candidate = |candidate: &str| {
                    references[original.as_str()].iter().all(|reference| {
                        if candidate == original
                            && resolve_asset(&entries, reference.url)
                                == (candidate, reference.suffix)
                        {
                            return true;
                        }
                        let url = if matches!(reference.kind, "srcset" | "xhtml:srcset") {
                            srcset_url(candidate, reference.suffix)
                        } else {
                            asset_url(candidate, reference.suffix)
                        };
                        let (base, tail) = resolve_asset(&entries, &url);
                        (base == candidate && tail == reference.suffix)
                            || (!entries.contains_key(candidate) && !entries.contains_key(base))
                    })
                };
                let reusable = image_extension(&original)
                    .filter(|_| !sheets.contains(&original))
                    .and_then(|ext| images.get(&(ext, source.len())))
                    .and_then(|paths| {
                        paths
                            .iter()
                            .find(|p| safe_candidate(p) && self.entries.get(**p) == Some(source))
                    });
                let path = if !(mode == PasteMode::CrossDocument && sheets.contains(&original))
                    && safe_candidate(&original)
                    && ((restore
                        && original.starts_with("attachments/rustxmind-")
                        && !entries.contains_key(&original))
                        || entries
                            .get(&original)
                            .is_some_and(|existing| existing == source))
                {
                    original.clone()
                } else if let Some(existing) = reusable {
                    (*existing).clone()
                } else {
                    let filename = std::path::Path::new(&original)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("image.png");
                    let mut candidate;
                    loop {
                        candidate = format!("attachments/rustxmind-{}-{filename}", id());
                        if !entries.contains_key(&candidate) && safe_candidate(&candidate) {
                            break;
                        }
                    }
                    candidate
                };
                let is_new_entry = !entries.contains_key(&path);
                if is_new_entry {
                    added_assets = added_assets
                        .checked_add(source.len())
                        .context("导图附件大小超出支持范围")?;
                }
                entries.insert(path.clone(), source.clone());
                if is_new_entry {
                    added_paths.push(path.clone());
                }
                remapped.insert(original.clone(), path.clone());
                path
            };
            // Keep the original spelling (including percent escapes) when the
            // URL still resolves to the same entry. Shared sheets stay immutable.
            if destination == original && resolve_asset(&entries, src) == (path, fragment) {
                continue;
            }
            let prefix = if prefixed { "xap:" } else { "" };
            let replacement = format!("{prefix}{}", asset_url(&destination, fragment));
            if replacement != *src {
                replacements.insert(src.clone(), replacement);
            }
        }
        let mut originals = HashMap::new();
        if !replacements.is_empty() && !sheets.is_empty() {
            // Only reuse managed sheets in the same directory, never arbitrary
            // downloads. Compare final bytes after selector and URL remapping.
            let mut existing = HashMap::new();
            if let Some(manifest) = self
                .entries
                .get(MANIFEST)
                .and_then(|b| Element::parse(b).ok())
            {
                for entry in manifest
                    .elements()
                    .filter(|e| e.attr("media-type") == Some("text/css"))
                {
                    let Some(path) = entry.attr("full-path") else {
                        continue;
                    };
                    if self.owned_attachments.contains(path)
                        && path.rsplit_once('/').map(|p| p.0) == Some("attachments")
                    {
                        if let Some(bytes) = self.entries.get(path) {
                            existing
                                .entry(bytes.as_slice())
                                .or_insert_with(|| path.to_owned());
                        }
                    }
                }
            }
            let mut redirects = HashMap::new();
            for (sheet, acyclic) in stylesheet_order(source_entries, &sheets)? {
                let dest = &remapped[sheet];
                let mut css = std::str::from_utf8(&source_entries[sheet])?.to_owned();
                rewrite_css_urls(&mut css, |url, _| {
                    let absolute = css_asset_url(Some(sheet), url)?;
                    redirects
                        .get(&absolute)
                        .or_else(|| replacements.get(&absolute))
                        .cloned()
                        .or_else(|| (dest != sheet && absolute != url).then_some(absolute))
                });
                if css.as_bytes() != source_entries[sheet] {
                    ensure!(added_paths.contains(dest), "不能覆盖已有样式表：{dest}");
                    // A plain download of the same file must keep its original bytes.
                    let mut links = references[sheet.as_str()]
                        .iter()
                        .filter(|r| r.kind != "@import")
                        .peekable();
                    if links.peek().is_some() {
                        let raw = format!("attachments/rustxmind-{}.css", id());
                        ensure!(!entries.contains_key(&raw), "附件名称冲突");
                        entries.insert(raw.clone(), source_entries[sheet].clone());
                        added_paths.push(raw.clone());
                        for link in links {
                            let src = link.url;
                            let fragment = link.suffix;
                            let prefix = if src.starts_with("xap:") { "xap:" } else { "" };
                            originals.insert(src.to_owned(), format!("{prefix}{raw}{fragment}"));
                        }
                    }
                }
                if mode == PasteMode::CrossDocument && acyclic {
                    // An existing literal filename can shadow a URL with a query
                    // or fragment. Reuse only if every redirect round-trips.
                    if let Some(shared) = existing.get(css.as_bytes()).filter(|shared| {
                        references[sheet.as_str()].iter().all(|reference| {
                            let suffix = reference.suffix;
                            let url = asset_url(shared, suffix);
                            resolve_asset(&entries, &url) == (shared.as_str(), suffix)
                        })
                    }) {
                        for reference in &references[sheet.as_str()] {
                            let url = reference.url;
                            let prefix = if url.starts_with("xap:") { "xap:" } else { "" };
                            let suffix = reference.suffix;
                            redirects.insert(
                                url.to_owned(),
                                format!("{prefix}{}", asset_url(shared, suffix)),
                            );
                        }
                        entries.remove(dest);
                        added_paths.retain(|path| path != dest);
                        remapped.insert(sheet.clone(), shared.clone());
                        continue;
                    }
                }
                if css.as_bytes() != source_entries[sheet] {
                    entries.insert(dest.clone(), css.into_bytes());
                }
            }
            replacements.extend(redirects);
        }
        let ordinary = if originals.is_empty() {
            Cow::Borrowed(&replacements)
        } else {
            let mut normal = replacements.clone();
            normal.extend(originals);
            Cow::Owned(normal)
        };
        if !replacements.is_empty() {
            for node in branches.iter_mut().chain(&mut relationships) {
                rewrite_assets(node, &ordinary, &replacements, &entries);
            }
        }

        let mut new_styles = Vec::new();
        if let Some(mut plan) = styles.take() {
            for style in &mut plan.imported {
                rewrite_assets(style, &ordinary, &replacements, &entries);
            }
            plan.reuse_existing(&mut branches, &mut relationships);
            if !plan.imported.is_empty() {
                new_styles.extend(
                    plan.imported
                        .iter()
                        .filter_map(|e| e.attr("id").map(str::to_owned)),
                );
                entries.insert("styles.xml".into(), plan.finish()?);
            }
        }
        let styles_changed = !new_styles.is_empty();
        if styles_changed || !added_paths.is_empty() {
            let mut media_types = HashMap::new();
            if styles_changed {
                media_types.insert("styles.xml".to_owned(), "text/xml".to_owned());
            }
            for sheet in &sheets {
                media_types.insert(remapped[sheet].clone(), "text/css".to_owned());
            }
            if let Some(source_manifest) = source_entries
                .get(MANIFEST)
                .and_then(|bytes| Element::parse(bytes).ok())
            {
                for entry in source_manifest
                    .elements()
                    .filter(|e| e.local() == "file-entry")
                {
                    if let (Some(dest), Some(mime)) = (
                        entry.attr("full-path").and_then(|key| remapped.get(key)),
                        entry.attr("media-type").filter(|s| !s.trim().is_empty()),
                    ) {
                        media_types
                            .entry(dest.clone())
                            .or_insert_with(|| mime.to_owned());
                    }
                }
            }
            added_assets = added_assets
                .checked_add(update_manifest(&mut entries, &[], &media_types)?)
                .context("导图附件大小超出支持范围")?;
        }
        let result = (|| {
            if !incoming.is_empty() {
                restore_links(&mut self.xml, &incoming);
            }
            if needs_xhtml && self.xml.attr("xmlns:xhtml").is_none() {
                self.xml.set("xmlns:xhtml", "http://www.w3.org/1999/xhtml");
            }
            let p = find_mut(&mut self.xml, parent).context("目标主题不存在")?;
            children_mut(p, "attached")
                .items
                .extend(branches.into_iter().map(Item::Element));
            if !relationships.is_empty() {
                self.xml
                    .child_mut("sheet")
                    .context("目标画布不存在")?
                    .ensure("relationships")
                    .items
                    .extend(relationships.into_iter().map(Item::Element));
            }
            self.archive_metrics = self
                .archive_metrics
                .filter(|_| !styles_changed && sheets.is_empty())
                .map(|metrics| metrics.with_added_assets(added_assets, added_paths.len()));
            self.entries = Arc::new(entries);
            self.fix_groups(&before)?;
            if let Some(original) = original_parent {
                restore_group_ranges(
                    find_mut(&mut self.xml, parent).context("目标主题不存在")?,
                    original,
                    &moved_roots,
                );
            }
            self.validate_current_archive()?;
            self.owned_attachments.extend(added_paths);
            self.imported_styles.extend(new_styles);
            Ok(())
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
        let kind = if self.node(parent).is_some_and(|p| {
            topics(p, "detached")
                .iter()
                .any(|n| n.attr("id") == Some(id))
        }) {
            "detached"
        } else if is_attached(self.root(), id) {
            "attached"
        } else {
            bail!("概要主题不能脱离关联范围，浮动主题只能在原层级排序")
        };
        let before = self.clone();
        let n = take(&mut self.xml, id).context("主题不存在")?;
        let result = (|| {
            let p = find_mut(&mut self.xml, parent).context("目标父主题不存在")?;
            let c = children_mut(p, kind);
            let at = c
                .items
                .iter()
                .enumerate()
                .filter(|(_, i)| matches!(i,Item::Element(e) if e.local()=="topic"))
                .nth(index)
                .map(|(i, _)| i)
                .unwrap_or(c.items.len());
            c.items.insert(at, Item::Element(n));
            self.fix_groups(&before)?;
            self.validate_current_archive()
                .context("移动主题后会超出导图保存限制")
        })();
        if let Err(e) = result {
            *self = before;
            return Err(e);
        }
        Ok(())
    }
}

// Keep imports separate until attachment destinations have been resolved.
// Existing target styles must never be rewritten with source paths or IDs.
struct StyleImport {
    target: Element,
    imported: Vec<Element>,
}

impl StyleImport {
    // Compare after remapping paths and style dependencies. Ignore the
    // definition ID only, so styles with different resources stay separate.
    fn reuse_existing(&mut self, branches: &mut [Element], relationships: &mut [Element]) {
        fn signature(style: &Element) -> Vec<u8> {
            let mut copy = style.clone();
            copy.attrs.retain(|(key, _)| key != "id");
            copy.bytes()
        }
        let existing: HashMap<_, _> = definitions(&self.target)
            .filter_map(|style| Some((signature(style), style.attr("id")?.to_owned())))
            .collect();
        if existing.is_empty() {
            return;
        }
        let conflicts = HashSet::new();
        loop {
            let mut reused = HashMap::new();
            self.imported.retain(|style| {
                if let (Some(old), Some(next)) = (style.attr("id"), existing.get(&signature(style)))
                {
                    reused.insert(old.to_owned(), next.clone());
                    return false;
                }
                true
            });
            if reused.is_empty() {
                break;
            }
            for node in branches
                .iter_mut()
                .chain(relationships.iter_mut())
                .chain(&mut self.imported)
            {
                rewrite_style_refs(node, &reused, &conflicts);
            }
        }
    }

    fn finish(mut self) -> Result<Vec<u8>> {
        let user = self
            .target
            .elements()
            .position(|e| e.local() == "styles" && e.attr("type") == Some("user"));
        if user.is_none() {
            let mut group = Element::new("styles");
            group.set("xmlns", "urn:xmind:xmap:xmlns:style:2.0");
            group.set("type", "user");
            self.target.items.push(Item::Element(group));
        }
        let group = self
            .target
            .elements_mut()
            .find(|e| e.local() == "styles" && e.attr("type") == Some("user"))
            .context("缺少用户样式组")?;
        group
            .items
            .extend(self.imported.into_iter().map(Item::Element));
        let bytes = self.target.bytes();
        Element::parse(&bytes).context("迁移后的样式文件无效")?;
        Ok(bytes)
    }
}

fn collect_style_refs(node: &Element, pending: &mut Vec<String>) {
    for (key, value) in &node.attrs {
        if matches!(key.as_str(), "style-id" | "parent-style-id") {
            pending.push(value.clone());
        }
    }
    for child in node.elements() {
        collect_style_refs(child, pending);
    }
}

fn definitions(root: &Element) -> impl Iterator<Item = &Element> {
    root.elements()
        .filter(|e| e.local() == "styles")
        .flat_map(Element::elements)
        .filter(|e| e.local() == "style")
}

#[derive(Default)]
struct StyleDependencies {
    styles: Vec<Element>,
    missing: HashSet<String>,
}

// Resolve the same transitive closure before cutting and before importing.
// Only referenced styles matter, and cycles must not revisit a definition.
fn style_dependencies(
    source: &BTreeMap<String, Vec<u8>>,
    mut pending: Vec<String>,
) -> Result<StyleDependencies> {
    if pending.is_empty() {
        return Ok(StyleDependencies::default());
    }
    let Some(bytes) = source.get("styles.xml") else {
        return Ok(StyleDependencies {
            styles: Vec::new(),
            missing: pending.into_iter().collect(),
        });
    };
    let source = Element::parse(bytes).context("无法读取源文档样式")?;
    let available: HashMap<_, _> = definitions(&source)
        .filter_map(|e| Some((e.attr("id")?, e)))
        .collect();
    let mut selected = HashSet::new();
    let mut missing = HashSet::new();
    while let Some(key) = pending.pop() {
        if let Some(style) = available.get(key.as_str()) {
            if selected.insert(key) {
                collect_style_refs(style, &mut pending);
            }
        } else {
            missing.insert(key);
        }
    }
    let styles = definitions(&source)
        .filter(|e| e.attr("id").is_some_and(|id| selected.contains(id)))
        .cloned()
        .collect();
    Ok(StyleDependencies { styles, missing })
}

fn rewrite_style_refs(
    node: &mut Element,
    map: &HashMap<String, String>,
    conflicts: &HashSet<String>,
) {
    node.attrs.retain_mut(|(key, value)| {
        if matches!(key.as_str(), "style-id" | "parent-style-id") {
            if conflicts.contains(value) {
                return false;
            }
            if let Some(next) = map.get(value) {
                value.clone_from(next);
            }
        }
        true
    });
    for child in node.elements_mut() {
        rewrite_style_refs(child, map, conflicts);
    }
}
fn import_styles(
    source: &BTreeMap<String, Vec<u8>>,
    destination: &BTreeMap<String, Vec<u8>>,
    destination_xml: &Element,
    branches: &mut [Element],
    relationships: &mut [Element],
) -> Result<Option<StyleImport>> {
    let mut pending = Vec::new();
    for node in branches.iter().chain(relationships.iter()) {
        collect_style_refs(node, &mut pending);
    }
    let StyleDependencies {
        styles: mut imported,
        mut missing,
    } = style_dependencies(source, pending)?;
    if imported.is_empty() && missing.is_empty() {
        return Ok(None);
    }
    let target = if let Some(bytes) = destination.get("styles.xml") {
        Element::parse(bytes).context("无法读取目标文档样式")?
    } else {
        let mut root = Element::new("xmap-styles");
        root.set("xmlns", "urn:xmind:xmap:xmlns:style:2.0");
        root.set("version", "2.0");
        root
    };
    ensure!(target.local() == "xmap-styles", "目标样式文件根元素无效");
    let mut used: HashSet<String> = definitions(&target)
        .filter_map(|e| e.attr("id").map(str::to_owned))
        .collect();
    // Preserve unknown built-in references unless a target definition would hijack them.
    missing.retain(|key| used.contains(key));
    // A dangling target reference must not begin resolving to an incoming style.
    let mut reserved = Vec::new();
    collect_style_refs(destination_xml, &mut reserved);
    collect_style_refs(&target, &mut reserved);
    used.extend(reserved);
    let mut mapping = HashMap::new();
    let selected: HashSet<_> = imported
        .iter()
        .filter_map(|e| e.attr("id").map(str::to_owned))
        .collect();
    for style in &mut imported {
        let old = style.attr("id").context("缺少样式 ID")?.to_owned();
        if !used.insert(old.clone()) {
            let mut next = id();
            while selected.contains(&next) || !used.insert(next.clone()) {
                next = id();
            }
            style.set("id", next.clone());
            mapping.insert(old, next);
        }
    }
    for node in branches
        .iter_mut()
        .chain(relationships)
        .chain(&mut imported)
    {
        rewrite_style_refs(node, &mapping, &missing);
    }
    if imported.is_empty() {
        return Ok(None);
    }
    Ok(Some(StyleImport { target, imported }))
}

// Only rejoin a group when all original members are present, contiguous,
// and the current group has not acquired other members in the meantime.
fn restore_group_ranges(parent: &mut Element, original: &Element, moved: &HashSet<String>) {
    let positions: HashMap<String, usize> = topics(parent, "attached")
        .into_iter()
        .enumerate()
        .filter_map(|(i, e)| e.attr("id").map(|id| (id.to_owned(), i)))
        .collect();
    let previous = groups(original);
    let current = groups(parent);
    for (container, kind) in [("boundaries", "boundary"), ("summaries", "summary")] {
        let Some(items) = parent.child_mut(container) else {
            continue;
        };
        let old = previous.iter().filter(|g| g.kind == kind);
        let now = current.iter().filter(|g| g.kind == kind);
        for (entry, (prior, active)) in items
            .elements_mut()
            .filter(|e| e.local() == kind)
            .zip(old.zip(now))
        {
            if prior.id != active.id
                || prior.summary != active.summary
                || prior.members.len() <= active.members.len()
            {
                continue;
            }
            // Never undo a later edit to an unrelated member of this group.
            let remaining: HashSet<_> = prior
                .members
                .iter()
                .filter(|id| !moved.contains(*id))
                .collect();
            if remaining.len() != active.members.len()
                || !active.members.iter().all(|key| remaining.contains(key))
            {
                continue;
            }
            let Some(indices) = prior
                .members
                .iter()
                .map(|id| positions.get(id).copied())
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            if let (Some(start), Some(end)) = (indices.iter().min(), indices.iter().max()) {
                if end - start + 1 == indices.len() {
                    entry.set("range", format!("({start},{end})"));
                }
            }
        }
    }
}

// Use the same reference rules for cut validation, copying, rewriting and cleanup.
fn points_to(value: &str, targets: &HashSet<&str>) -> bool {
    value
        .strip_prefix("xmind:#")
        .is_some_and(|key| targets.contains(key))
}

fn clean_links(node: &mut Element, removed: &HashSet<&str>) {
    node.attrs
        .retain(|(key, value)| !is_link_attr(key) || !points_to(value, removed));
    for child in node.elements_mut() {
        clean_links(child, removed);
    }
}

// The cut snapshot is used only for incoming references. Never overwrite a
// link or note that has since been edited in the destination.
#[derive(Default)]
struct IncomingLinks {
    attrs: Vec<(String, String)>,
    notes: Option<(Element, Element)>,
}
fn collect_incoming(
    node: &Element,
    moved: &HashSet<&str>,
    out: &mut HashMap<String, IncomingLinks>,
) {
    if node.local() == "topic" {
        if let Some(key) = node.attr("id").filter(|id| !moved.contains(id)) {
            let mut links = IncomingLinks::default();
            links.attrs.extend(
                node.attrs
                    .iter()
                    .filter(|(k, v)| is_link_attr(k) && points_to(v, moved))
                    .cloned(),
            );
            if let Some(notes) = node.child("notes") {
                let mut cleaned = notes.clone();
                clean_links(&mut cleaned, moved);
                if cleaned != *notes {
                    links.notes = Some((cleaned, notes.clone()));
                }
            }
            if !links.attrs.is_empty() || links.notes.is_some() {
                out.insert(key.to_owned(), links);
            }
        }
    }
    for child in node.elements() {
        collect_incoming(child, moved, out);
    }
}

// Match each link against its own post-cut state. A different sibling
// may legitimately have lost its target between cut and paste.
fn restore_note_links(current: &mut Element, cleaned: &Element, original: &Element) {
    if current.name != cleaned.name || current.attr("id") != cleaned.attr("id") {
        return;
    }
    if original.attrs != cleaned.attrs && current == cleaned {
        for (key, value) in &original.attrs {
            if is_link_attr(key) && cleaned.attr(key).is_none() {
                current.set(key, value.clone());
            }
        }
    }
    if current.items.len() != cleaned.items.len() {
        return;
    }
    for ((now, after), before) in current
        .items
        .iter_mut()
        .zip(&cleaned.items)
        .zip(&original.items)
    {
        if let (Item::Element(n), Item::Element(a), Item::Element(b)) = (now, after, before) {
            restore_note_links(n, a, b);
        }
    }
}

fn restore_links(node: &mut Element, incoming: &HashMap<String, IncomingLinks>) {
    if node.local() == "topic" {
        if let Some(links) = node.attr("id").and_then(|id| incoming.get(id)) {
            for (key, value) in &links.attrs {
                if node.attr(key).is_none() {
                    node.set(key, value.clone());
                }
            }
            if let (Some(current), Some((cleaned, original))) =
                (node.child_mut("notes"), &links.notes)
            {
                restore_note_links(current, cleaned, original);
            }
        }
    }
    for child in node.elements_mut() {
        restore_links(child, incoming);
    }
}

fn rewrite_topic_link(
    value: &mut String,
    topics: &HashMap<String, String>,
    live: &HashSet<&str>,
) -> bool {
    let Some(target) = value.strip_prefix("xmind:#") else {
        return true;
    };
    if let Some(next) = topics.get(target) {
        *value = format!("xmind:#{next}");
        true
    } else {
        live.contains(target)
    }
}

fn collect_anchors(node: &Element, anchors: &mut HashMap<String, String>) {
    for (key, value) in &node.attrs {
        if key == "id" || (key == "name" && node.local() == "a") {
            anchors.entry(value.clone()).or_insert_with(id);
        }
    }
    for child in node.elements() {
        collect_anchors(child, anchors);
    }
}

// Consume a CSS name, including a hex escape's optional whitespace terminator.
// Non-ASCII bytes are consumed together before the caller slices UTF-8.
fn css_name_end(bytes: &[u8], mut i: usize) -> usize {
    while let Some(&b) = bytes.get(i) {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') || !b.is_ascii() {
            i += 1;
        } else if b == b'\\' && i + 1 < bytes.len() && !matches!(bytes[i + 1], b'\r' | b'\n' | 0x0c)
        {
            i += 1;
            if !bytes[i].is_ascii_hexdigit() {
                i += 1;
                continue;
            }
            for _ in 0..6 {
                if !bytes.get(i).is_some_and(u8::is_ascii_hexdigit) {
                    break;
                }
                i += 1;
            }
            if bytes[i..].starts_with(b"\r\n") {
                i += 2;
            } else if bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                i += 1;
            }
        } else {
            break;
        }
    }
    i
}

// Only rewrite hashes in selector lists (terminated by '{'). Hashes in
// declarations can be colors; strings and comments can contain arbitrary CSS.
fn rewrite_style(css: &str, anchors: &HashMap<String, String>) -> String {
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut pending = Vec::new();
    let mut at_rule = false;
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < bytes.len() && !bytes[i..].starts_with(b"*/") {
                    i += 1;
                }
                i += 2;
            }
            quote @ (b'"' | b'\'') => {
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'\\' => i += 2,
            // Hashes in @supports and @media conditions can be colors.
            b'@' => {
                at_rule = true;
                i += 1;
            }
            b'#' if !at_rule => {
                i += 1;
                let name = i;
                i = css_name_end(bytes, i);
                if let Some(next) = anchors.get(&decode_css_escapes(&css[name..i])) {
                    pending.push((name, i, next.as_str()));
                }
            }
            b'{' => {
                at_rule = false;
                for (from, to, replacement) in pending.drain(..) {
                    out.push_str(&css[start..from]);
                    out.push_str(replacement);
                    start = to;
                }
                i += 1;
            }
            b';' | b'}' => {
                at_rule = false;
                pending.clear();
                i += 1;
            }
            _ => i += 1,
        }
    }
    out.push_str(&css[start..]);
    out
}

// A shared stylesheet may need different selectors for each copied note.
// Prepare private versions only when a local ID changes its contents. Allocate
// the entire import graph first so cyclic imports also resolve in the copy.
struct NoteSheets<'a> {
    entries: Cow<'a, BTreeMap<String, Vec<u8>>>,
    extra_bytes: usize,
}

impl NoteSheets<'_> {
    fn scope(&mut self, note: &mut Element, anchors: &HashMap<String, String>) -> Result<()> {
        if anchors.is_empty() {
            return Ok(());
        }
        let mut paths = Vec::new();
        collect_assets(note, &mut paths);
        let sheets = stylesheet_dependencies(&self.entries, &mut paths)?;
        let mut versions = HashMap::new();
        let mut changed = false;
        for path in sheets {
            let bytes = self
                .entries
                .get(&path)
                .with_context(|| format!("复制的附件数据不存在：{path}"))?;
            let original = std::str::from_utf8(bytes)?;
            let mut css = rewrite_style(original, anchors);
            rewrite_css_urls(&mut css, |url, _| {
                anchors
                    .get(url.strip_prefix('#')?)
                    .map(|id| format!("#{id}"))
            });
            changed |= css != original;
            versions.insert(path, css);
        }
        if !changed {
            return Ok(());
        }
        let names: HashMap<_, _> = versions
            .keys()
            .map(|path| (path.clone(), format!("attachments/{}.css", id())))
            .collect();
        let mut replacements = HashMap::new();
        for (kind, src) in paths {
            if kind != "@import" {
                continue;
            }
            let (base, fragment) = resolve_asset(&self.entries, &src);
            if let Some(dest) = names.get(base) {
                let next = format!("xap:{dest}{fragment}");
                replacements.insert(src, next);
            }
        }
        for (path, mut css) in versions {
            rewrite_css_urls(&mut css, |url, _| {
                let src = css_asset_url(Some(&path), url)?;
                Some(replacements.get(&src).cloned().unwrap_or(src))
            });
            self.extra_bytes = self.extra_bytes.saturating_add(css.len());
            ensure!(
                self.extra_bytes <= MAX_UNCOMPRESSED_BYTES,
                "导入的样式表过大"
            );
            self.entries
                .to_mut()
                .insert(names[&path].clone(), css.into_bytes());
        }
        rewrite_assets(note, &HashMap::new(), &replacements, &self.entries);
        Ok(())
    }
}

fn rewrite_note(
    node: &mut Element,
    anchors: &HashMap<String, String>,
    topics: &HashMap<String, String>,
    live: &HashSet<&str>,
) {
    let local_url = |url: &str, _: bool| {
        anchors
            .get(url.strip_prefix('#')?)
            .map(|id| format!("#{id}"))
    };
    if node.local() == "style" && !anchors.is_empty() {
        for item in &mut node.items {
            if let Item::Text(css) = item {
                *css = rewrite_style(css, anchors);
                rewrite_css_urls(css, local_url);
            }
        }
    }
    let anchor = node.local() == "a";
    node.attrs.retain_mut(|(key, value)| {
        if is_css_attr(key) && !anchors.is_empty() {
            rewrite_css_urls(value, local_url);
        }
        if is_link_attr(key) {
            if let Some(next) = value.strip_prefix('#').and_then(|key| anchors.get(key)) {
                *value = format!("#{next}");
            }
            return rewrite_topic_link(value, topics, live);
        }
        if key == "id" || (key == "name" && anchor) {
            if let Some(next) = anchors.get(value) {
                *value = next.clone();
            }
        }
        true
    });
    for child in node.elements_mut() {
        rewrite_note(child, anchors, topics, live);
    }
}

// Preserve literal legacy ZIP names unless a delimiter in the name
// would hide the beginning of the query. Never encode the suffix itself.
fn asset_url(path: &str, suffix: &str) -> String {
    if suffix.starts_with('?') && path.contains(['#', '?']) {
        const ESCAPE: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
            .add(b'%')
            .add(b'#')
            .add(b'?')
            .add(b' ')
            .add(b',');
        format!(
            "{}{suffix}",
            percent_encoding::utf8_percent_encode(path, ESCAPE)
        )
    } else {
        format!("{path}{suffix}")
    }
}

/// Prefer literal ZIP names. Return any query and fragment as an opaque suffix
/// so copying a resource preserves both without treating them as a filename.
pub(crate) fn resolve_asset<'a>(
    entries: &'a BTreeMap<String, Vec<u8>>,
    src: &'a str,
) -> (&'a str, &'a str) {
    let path = src.strip_prefix("xap:").unwrap_or(src);
    // Preserve literal ZIP names, including '%' and '#'. Only fall back to
    // decoding the path once, never the fragment or a directory separator.
    let query = path.split('#').next().and_then(|base| base.find('?'));
    let candidates = || {
        std::iter::once(path.len())
            .chain(path.rmatch_indices('#').map(|(pos, _)| pos))
            .chain(query)
    };
    for pos in candidates() {
        if entries.contains_key(&path[..pos]) {
            return path.split_at(pos);
        }
    }
    // Normalize only the path. Query and fragment text may contain /../
    // and must never redirect a lookup to another archive entry.
    let end = path.find(['?', '#']).unwrap_or(path.len());
    let normalized = match attachment_path("content.xml", &path[..end]) {
        Some(Cow::Owned(mut base)) => {
            base.push_str(&path[end..]);
            for pos in candidates() {
                let suffix = &path[pos..];
                if let Some((name, _)) = entries.get_key_value(&base[..base.len() - suffix.len()]) {
                    return (name, suffix);
                }
            }
            Cow::Owned(base)
        }
        _ => Cow::Borrowed(path),
    };
    if path.contains('%') {
        for pos in candidates() {
            let fragment = &path[pos..];
            let raw = &normalized[..normalized.len() - fragment.len()];
            let Ok(decoded) = percent_encoding::percent_decode_str(raw).decode_utf8() else {
                continue;
            };
            if decoded.contains('\\')
                || decoded.split('/').count() != raw.split('/').count()
                || decoded
                    .split('/')
                    .any(|segment| matches!(segment, "." | ".."))
            {
                continue;
            }
            if let Some((key, _)) = entries.get_key_value(decoded.as_ref()) {
                return (key, fragment);
            }
        }
    }
    (path, "")
}

fn stylesheet_link(node: &Element) -> bool {
    node.local() == "link"
        && node
            .attr("rel")
            .or_else(|| node.attr("xhtml:rel"))
            .is_some_and(|rel| {
                rel.split_ascii_whitespace()
                    .any(|token| token.eq_ignore_ascii_case("stylesheet"))
            })
}

fn is_link_attr(key: &str) -> bool {
    matches!(key, "href" | "xhtml:href" | "xlink:href")
}

// Preserve external and inline URLs verbatim. Bare ZIP paths and xap:
// references still require an entry in the archive.
pub(crate) fn is_embedded_image(src: &str) -> bool {
    let value = src.trim();
    if value.starts_with("//") || value.starts_with('#') {
        return false;
    }
    !value.split_once(':').is_some_and(|(scheme, _)| {
        ["http", "https", "data", "file", "ftp", "blob"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s))
    })
}

fn image_extension(path: &str) -> Option<String> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg"
    )
    .then_some(ext)
}

fn asset_reference<'a>(tag: &str, key: &str, value: &'a str) -> Option<&'a str> {
    let value = value.trim();
    if tag == "img" && matches!(key, "src" | "xhtml:src") {
        return is_embedded_image(value).then_some(value);
    }
    if is_link_attr(key) || (tag == "object" && matches!(key, "data" | "xhtml:data")) {
        if value.starts_with("xap:attachments/") {
            return Some(value);
        }
        let path = value.strip_prefix("xap:").unwrap_or(value);
        let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
        return attachment_path("content.xml", path).map(|_| value);
    }
    None
}

fn is_css_attr(key: &str) -> bool {
    matches!(
        key,
        "style"
            | "xhtml:style"
            | "fill"
            | "stroke"
            | "filter"
            | "mask"
            | "clip-path"
            | "marker"
            | "marker-start"
            | "marker-mid"
            | "marker-end"
            | "cursor"
    )
}

// Decode CSS escapes only at the CSS boundary. ZIP names and ordinary
// attributes are already literal strings.
fn decode_css_escapes(raw: &str) -> String {
    let mut chars = raw.chars().peekable();
    let mut out = String::with_capacity(raw.len());
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(c) = chars.next() else { break };
        if c.is_ascii_hexdigit() {
            let mut code = c.to_digit(16).unwrap();
            for _ in 1..6 {
                let Some(digit) = chars.peek().and_then(|c| c.to_digit(16)) else {
                    break;
                };
                code = code * 16 + digit;
                chars.next();
            }
            if chars.next_if(char::is_ascii_whitespace) == Some('\r') {
                chars.next_if_eq(&'\n');
            }
            out.push(
                char::from_u32(code)
                    .filter(|&c| c != '\0')
                    .unwrap_or(char::REPLACEMENT_CHARACTER),
            );
        } else if c == '\r' {
            chars.next_if_eq(&'\n');
        } else if !matches!(c, '\n' | '\x0c') {
            out.push(c);
        }
    }
    out
}

fn append_css_url(out: &mut String, url: &str, quote: Option<u8>) {
    for c in url.chars() {
        if c.is_ascii_control() {
            out.push_str(&format!("\\{:x} ", c as u32));
            continue;
        }
        if c == '\\'
            || quote.map_or(matches!(c, ' ' | '(' | ')' | '\'' | '"'), |q| {
                c == char::from(q)
            })
        {
            out.push('\\');
        }
        out.push(c);
    }
}

// Comments between CSS tokens are trivia. Never strip them inside a URL string.
fn skip_css_trivia(bytes: &[u8], mut pos: usize) -> usize {
    loop {
        while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
            pos += 1;
        }
        if !bytes[pos..].starts_with(b"/*") {
            return pos;
        }
        let Some(end) = bytes[pos + 2..].windows(2).position(|w| w == b"*/") else {
            return bytes.len();
        };
        pos += end + 4;
    }
}

// Return byte spans for the URI alone. Both reference counting and rewriting
// use this scanner so quotes, whitespace and unrelated CSS stay unchanged.
fn css_urls(css: &str, mut visit: impl FnMut(std::ops::Range<usize>, &str, Option<u8>, bool)) {
    let b = css.as_bytes();
    let mut functions = Vec::new();
    let mut import_string = None;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !b[i..].starts_with(b"*/") {
                    i += 1;
                }
                i += 2;
            }
            b'@' => {
                let end = css_name_end(b, i + 1);
                if decode_css_escapes(&css[i + 1..end]).eq_ignore_ascii_case("import") {
                    i = skip_css_trivia(b, end);
                    import_string = Some(i);
                } else {
                    i = end;
                }
            }
            b'(' => {
                functions.push(false);
                i += 1;
            }
            b')' => {
                functions.pop();
                i += 1;
            }
            quote @ (b'\'' | b'"') => {
                i += 1;
                let start = i;
                while i < b.len() && b[i] != quote {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                if i < b.len()
                    && (import_string == Some(start - 1) || functions.last() == Some(&true))
                {
                    visit(
                        start..i,
                        &decode_css_escapes(&css[start..i]),
                        Some(quote),
                        import_string == Some(start - 1),
                    );
                }
                i += 1;
            }
            _ => {
                let end = css_name_end(b, i);
                if end == i {
                    i += 1;
                    continue;
                }
                let start = i;
                i = end;
                if b.get(i) != Some(&b'(') {
                    continue;
                }
                let imported = import_string == Some(start);
                let name = decode_css_escapes(&css[start..end]);
                i += 1;
                if !name.eq_ignore_ascii_case("url") {
                    functions.push(
                        name.eq_ignore_ascii_case("image-set")
                            || name.eq_ignore_ascii_case("-webkit-image-set"),
                    );
                    continue;
                }
                i = skip_css_trivia(b, i);
                let quote = b.get(i).copied().filter(|c| matches!(c, b'\'' | b'"'));
                if quote.is_some() {
                    i += 1;
                }
                let start = i;
                while i < b.len() && b[i] != quote.unwrap_or(b')') {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                if i >= b.len() {
                    break;
                }
                let mut end = i;
                if quote.is_some() {
                    i = skip_css_trivia(b, i + 1);
                } else {
                    while end > start && b[end - 1].is_ascii_whitespace() {
                        if b[start..end - 1]
                            .iter()
                            .rev()
                            .take_while(|&&c| c == b'\\')
                            .count()
                            % 2
                            == 1
                        {
                            break;
                        }
                        end -= 1;
                    }
                }
                if b.get(i) == Some(&b')') {
                    let url = decode_css_escapes(&css[start..end]);
                    visit(start..end, &url, quote, imported);
                    i += 1;
                }
            }
        }
    }
}

// Candidate whitespace separates the URL from its descriptor. Escape literal
// percent signs too when encoding so one decode restores the exact ZIP key.
fn srcset_url(path: &str, suffix: &str) -> String {
    if !path.ends_with(',') && !path.bytes().any(|c| c.is_ascii_whitespace()) {
        return asset_url(path, suffix);
    }
    const ESCAPE: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
        .add(b' ')
        .add(b'%')
        .add(b',')
        .add(b'#')
        .add(b'?');
    format!(
        "{}{suffix}",
        percent_encoding::utf8_percent_encode(path, ESCAPE)
    )
}

fn is_srcset(image_or_source: bool, key: &str) -> bool {
    image_or_source && matches!(key, "srcset" | "xhtml:srcset")
}

// A candidate URL runs to whitespace, with trailing commas acting as separators.
// Internal commas (including the one in a data URL) belong to the URL.
fn srcset_urls(value: &str, mut visit: impl FnMut(std::ops::Range<usize>)) {
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() || bytes[i] == b',' {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let url = value[start..i].trim_end_matches(',');
        if is_embedded_image(url) {
            visit(start..start + url.len());
        }
        if !value[start..i].ends_with(',') {
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
        }
    }
}

// Imported CSS resolves relative URLs against the source sheet's ZIP directory.
// Keep URI fragments intact and never follow external schemes or escape the archive.
fn css_asset_url(sheet: Option<&str>, url: &str) -> Option<String> {
    if url.starts_with("xap:attachments/") {
        return Some(url.to_owned());
    }
    // Inline CSS is relative to content.xml at the archive root.
    let sheet = sheet.unwrap_or("content.xml");
    let (path, suffix) = url.split_at(url.find(['?', '#']).unwrap_or(url.len()));
    let path = attachment_path(sheet, path)?;
    Some(format!("xap:{path}{suffix}"))
}

// ZIP paths always use '/', including on Windows. Only resolve references
// inside attachments/ and reject attempts to walk above the archive root.
fn attachment_path<'a>(sheet: &str, path: &'a str) -> Option<Cow<'a, str>> {
    if path.is_empty() || path.starts_with('/') || path.contains(':') || path.contains('\\') {
        return None;
    }
    if sheet == "content.xml"
        && path.starts_with("attachments/")
        && !path.contains("/./")
        && !path.contains("/../")
        && !path.contains("//")
    {
        return Some(Cow::Borrowed(path));
    }
    let mut parts: Vec<_> = sheet.split('/').collect();
    parts.pop();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            component => parts.push(component),
        }
    }
    if parts.first() != Some(&"attachments") || parts.len() < 2 {
        return None;
    }
    Some(Cow::Owned(parts.join("/")))
}

// Resolve child sheets before parents so reused paths are reflected in
// the parent's final bytes. Keep cycles and their dependents on private paths.
fn stylesheet_order<'a>(
    entries: &BTreeMap<String, Vec<u8>>,
    sheets: &'a HashSet<String>,
) -> Result<Vec<(&'a String, bool)>> {
    let mut parents: HashMap<&String, Vec<&String>> = HashMap::new();
    let mut pending = HashMap::new();
    let mut ready = Vec::new();
    for sheet in sheets {
        let mut count = 0usize;
        let css = std::str::from_utf8(&entries[sheet])?;
        css_urls(css, |_, url, _, imported| {
            if !imported {
                return;
            }
            if let Some(src) = css_asset_url(Some(sheet), url) {
                if let Some(child) = sheets.get(resolve_asset(entries, &src).0) {
                    parents.entry(child).or_default().push(sheet);
                    count += 1;
                }
            }
        });
        if count == 0 {
            ready.push(sheet);
        } else {
            pending.insert(sheet, count);
        }
    }
    let mut order = Vec::with_capacity(sheets.len());
    while let Some(sheet) = ready.pop() {
        order.push((sheet, true));
        for parent in parents.remove(sheet).unwrap_or_default() {
            if let Some(count) = pending.get_mut(parent) {
                *count -= 1;
                if *count == 0 {
                    pending.remove(parent);
                    ready.push(parent);
                }
            }
        }
    }
    order.extend(pending.into_keys().map(|sheet| (sheet, false)));
    Ok(order)
}

fn stylesheet_dependencies(
    entries: &BTreeMap<String, Vec<u8>>,
    paths: &mut Vec<(String, String)>,
) -> Result<HashSet<String>> {
    let mut seen = HashSet::new();
    let mut i = 0;
    while i < paths.len() {
        let (kind, url) = &paths[i];
        i += 1;
        // A file attached as a download is opaque even when its name ends in .css.
        if kind != "@import" {
            continue;
        }
        let path = resolve_asset(entries, url).0.to_owned();
        if !seen.insert(path.clone()) {
            continue;
        }
        let Some(bytes) = entries.get(&path) else {
            continue;
        };
        let css =
            std::str::from_utf8(bytes).with_context(|| format!("无法读取样式表附件：{path}"))?;
        collect_css(css, Some(&path), paths);
    }
    Ok(seen)
}

fn collect_css(css: &str, sheet: Option<&str>, paths: &mut Vec<(String, String)>) {
    css_urls(css, |_, url, _, imported| {
        if let Some(src) = css_asset_url(sheet, url) {
            paths.push((if imported { "@import" } else { "style" }.into(), src));
        }
    });
}

fn collect_assets(e: &Element, paths: &mut Vec<(String, String)>) {
    for (key, value) in &e.attrs {
        if let Some(url) = asset_reference(e.local(), key, value) {
            let kind = if stylesheet_link(e) && is_link_attr(key) {
                "@import"
            } else {
                key
            };
            paths.push((kind.to_owned(), url.to_owned()));
        } else if is_srcset(matches!(e.local(), "img" | "source"), key) {
            srcset_urls(value, |span| {
                paths.push((key.clone(), value[span].to_owned()))
            });
        } else if is_css_attr(key) {
            collect_css(value, None, paths);
        }
    }
    if e.local() == "style" {
        for item in &e.items {
            if let Item::Text(css) = item {
                collect_css(css, None, paths);
            }
        }
    }
    for child in e.elements() {
        collect_assets(child, paths);
    }
}

fn rewrite_css_urls(css: &mut String, lookup: impl Fn(&str, bool) -> Option<String>) {
    let mut out = String::new();
    let mut start = 0;
    css_urls(css, |span, url, quote, imported| {
        if let Some(dest) = lookup(url, imported) {
            out.push_str(&css[start..span.start]);
            append_css_url(&mut out, &dest, quote);
            start = span.end;
        }
    });
    if start != 0 {
        out.push_str(&css[start..]);
        *css = out;
    }
}
fn rewrite_assets(
    node: &mut Element,
    replacements: &HashMap<String, String>,
    imports: &HashMap<String, String>,
    entries: &BTreeMap<String, Vec<u8>>,
) {
    let link = stylesheet_link(node);
    let lookup = |url: &str, imported: bool| {
        let replacements = if imported { imports } else { replacements };
        replacements.get(&css_asset_url(None, url)?).cloned()
    };
    let tag = node.name.rsplit(':').next().unwrap_or_default();
    for (attr, value) in &mut node.attrs {
        if is_css_attr(attr) {
            rewrite_css_urls(value, lookup);
        } else if is_srcset(matches!(tag, "img" | "source"), attr) {
            let mut out = String::new();
            let mut start = 0;
            srcset_urls(value, |span| {
                if let Some(dest) = replacements.get(&value[span.clone()]) {
                    out.push_str(&value[start..span.start]);
                    // Resolve against the destination to distinguish literal # and ?
                    // in legacy ZIP names from an already encoded URL suffix.
                    let (path, suffix) = resolve_asset(entries, dest);
                    if dest.starts_with("xap:") {
                        out.push_str("xap:");
                    }
                    out.push_str(&srcset_url(path, suffix));
                    start = span.end;
                }
            });
            if start != 0 {
                out.push_str(&value[start..]);
                *value = out;
            }
        } else if let Some(url) = asset_reference(tag, attr, value) {
            let replacements = if link && is_link_attr(attr) {
                imports
            } else {
                replacements
            };
            if let Some(next) = replacements.get(url) {
                value.clone_from(next);
            }
        }
    }
    if node.local() == "style" {
        for item in &mut node.items {
            if let Item::Text(css) = item {
                rewrite_css_urls(css, lookup);
            }
        }
    }
    for child in node.elements_mut() {
        rewrite_assets(child, replacements, imports, entries);
    }
}

fn collect_topic_ids<'a>(node: &'a Element, ids: &mut HashSet<&'a str>) {
    if node.local() == "topic" {
        ids.extend(node.attr("id"));
    }
    for child in node.elements() {
        collect_topic_ids(child, ids);
    }
}

fn is_attached(e: &Element, id: &str) -> bool {
    ["attached", "summary", "detached"].into_iter().any(|kind| {
        topics(e, kind)
            .iter()
            .any(|n| (kind == "attached" && n.attr("id") == Some(id)) || is_attached(n, id))
    })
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
    atomic_write_checked(path, data, || Ok(()))
}

/// Recheck the destination after writing and syncing the temporary file.
pub fn atomic_write_checked(
    path: &Path,
    data: &[u8],
    check: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let create_only = !path.try_exists()?;
    persist_checked(path, data, create_only, check)
}

/// Create without overwriting a destination that appeared after the user chose it.
pub fn atomic_create(path: &Path, data: &[u8]) -> Result<()> {
    persist_checked(path, data, true, || Ok(()))
}

fn persist_checked(
    path: &Path,
    data: &[u8],
    create_only: bool,
    check: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .context("无法创建临时文件，请检查文件夹写入权限")?;
    temp.write_all(data)?;
    temp.as_file().sync_all()?;
    check()?;
    if create_only {
        temp.persist_noclobber(path)
    } else {
        temp.persist(path)
    }
    .map_err(|e| anyhow::anyhow!("无法替换文件（原文件保持不变）：{}", e.error))?;
    Ok(())
}
