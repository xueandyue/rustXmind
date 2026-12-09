use crate::xml::{Element, Item};
use anyhow::{bail, ensure, Context, Result};
use std::{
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
impl CaseInsensitivePattern {
    pub fn new(search: &str) -> Self {
        let query = search.to_lowercase();
        let pattern = query.chars().collect::<Vec<_>>();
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
            let mut lowered_chars = ch.to_lowercase().peekable();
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
        entries.insert("meta.xml".into(),br#"<?xml version="1.0" encoding="UTF-8"?><meta xmlns="urn:xmind:xmap:xmlns:meta:2.0" version="2.0"><Creator><Name>RustXmind</Name><Version>0.1.4</Version></Creator></meta>"#.to_vec());
        entries.insert("styles.xml".into(),br#"<?xml version="1.0" encoding="UTF-8"?><xmap-styles xmlns="urn:xmind:xmap:xmlns:style:2.0" version="2.0"/>"#.to_vec());
        entries.insert("META-INF/manifest.xml".into(),br#"<?xml version="1.0" encoding="UTF-8"?><manifest xmlns="urn:xmind:xmap:xmlns:manifest:1.0"><file-entry full-path="content.xml" media-type="text/xml"/><file-entry full-path="styles.xml" media-type="text/xml"/><file-entry full-path="meta.xml" media-type="text/xml"/></manifest>"#.to_vec());
        Self {
            xml: root,
            entries: Arc::new(entries),
            owned_attachments: HashSet::new(),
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
        let data = std::fs::read(p).with_context(|| format!("无法读取 {}", p.display()))?;
        Self::from_bytes(&data)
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
        let content = self.xml.bytes();
        Ok(
            write_archive(ZipWriter::new(Cursor::new(vec![])), &self.entries, &content)?
                .into_inner(),
        )
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        let bytes = self.bytes()?;
        Self::from_bytes(&bytes).context("保存前完整性校验失败")?;
        atomic_write(path, &bytes)
    }
    /// 自动暂存专用：跳过保存前的完整重解析（`save` 会把刚写好的归档再解一遍）。
    /// 崩溃恢复只求尽快落盘，省下的解析时间直接换成更短的写盘窗口；用户主动保存
    /// 仍走 `save`，保留自校验。
    ///
    /// 名字里带 `unchecked` 是故意的：调用方要自己保证写出去的内容随后仍能被
    /// `from_bytes` 读回来，只有「反正马上会被下一次暂存覆盖」的场景才该用它。
    pub fn save_unchecked_for_autosave(&self, path: &Path) -> Result<()> {
        atomic_write(path, &self.bytes()?)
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

        let inserted = images.len();
        // Imported or hand-edited files can be valid XMind documents that never declared
        // the XHTML namespace, so add it before emitting a prefixed element. Rolling the
        // insert back below leaves only an unused declaration, which stays valid XML.
        if self.xml.attr("xmlns:xhtml").is_none() {
            self.xml.set("xmlns:xhtml", "http://www.w3.org/1999/xhtml");
        }
        let insert_at = {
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
            at
        };
        let candidate_content = self.xml.bytes();
        let previous = self
            .archive_metrics
            .map(|metrics| metrics.with_added_assets(added_assets, added_paths.len()));
        let metrics = match validate_archive_limits(&entries, &candidate_content, previous) {
            Ok(metrics) => metrics,
            Err(error) => {
                if let Some(topic) = find_mut(&mut self.xml, topic_id) {
                    topic.items.drain(insert_at..insert_at + inserted);
                }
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
        let referenced_images = self.snapshot().images.into_iter().collect::<HashSet<_>>();
        let unused_attachments = self
            .owned_attachments
            .difference(&referenced_images)
            .cloned()
            .collect::<Vec<_>>();
        if !unused_attachments.is_empty() {
            let mut entries = (*self.entries).clone();
            for path in &unused_attachments {
                entries.remove(path);
                self.owned_attachments.remove(path);
            }
            self.entries = Arc::new(entries);
            // Dropping assets only shrinks the archive, so the cached budget stays an
            // upper bound and does not need a full re-compression pass.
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
        let mut added_paths = Vec::new();
        let mut added_assets = 0usize;
        for (attribute, src) in image_paths {
            let prefixed = src.starts_with("xap:");
            let original = src.strip_prefix("xap:").unwrap_or(&src).to_owned();
            let source = source_entries
                .get(&original)
                .with_context(|| format!("复制的图片数据不存在：{original}"))?;
            let destination = if let Some(path) = remapped.get(&original) {
                path.clone()
            } else {
                let path = if entries
                    .get(&original)
                    .is_some_and(|existing| existing == source)
                {
                    original.clone()
                } else {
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
            self.archive_metrics = self
                .archive_metrics
                .map(|metrics| metrics.with_added_assets(added_assets, added_paths.len()));
            self.entries = Arc::new(entries);
            self.fix_groups(&before)?;
            self.validate_current_archive()?;
            self.owned_attachments.extend(added_paths);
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
