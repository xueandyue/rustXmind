use anyhow::Context as AnyhowContext;
use eframe::egui::{self, epaint::CubicBezierShape, *};
use rust_xmind::platform::{self, shortcut};
use rust_xmind::{
    document::{title, topics, Document, ImageAsset},
    export, import,
    layout::{self, Box2, Layout, Typography, COLORS},
};
use std::{
    collections::{hash_map::DefaultHasher, BTreeMap, HashMap, HashSet},
    hash::{Hash, Hasher},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    time::{Duration, Instant},
};
const INK: Color32 = Color32::from_rgb(43, 51, 77);
const MUTED: Color32 = Color32::from_rgb(137, 145, 166);
const ACCENT: Color32 = Color32::from_rgb(99, 111, 223);
const BG: Color32 = Color32::from_rgb(248, 249, 252);
const MAX_IMAGE_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u32 = layout::MAX_IMAGE_PIXELS;
const MAX_IMAGE_BATCH_BYTES: usize = 128 * 1024 * 1024;
const MAX_IMAGE_BATCH_COUNT: usize = 32;
/// 预览纹理的最长边。画布上图片最大显示 200×145，缩放上限 3 倍，再算上高 DPI 也够用；
/// 按原尺寸上传一张 2500 万像素的图会独占约 100 MB 显存。
const PREVIEW_MAX_EDGE: u32 = 1024;
/// 同时排队等待解码的图片张数。解码在后台线程做，这个上限只用来兜住峰值内存
/// （每张结果约 4 MB）和「一次拖入 32 张」时的排队长度。
const MAX_IMAGE_DECODES_IN_FLIGHT: usize = 4;
const MAX_CLIPBOARD_TEXT_BYTES: usize = 1024 * 1024;
#[path = "workspace.rs"]
mod workspace;
use workspace::*;
#[derive(Clone)]
enum Action {
    New,
    Open,
    Load(PathBuf),
    Demo,
    CloseTab,
    Close,
}

#[derive(Clone)]
struct ClipboardBranch {
    source_tab: String,
    source: Document,
    ids: Vec<String>,
    cut: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClipboardVersion {
    #[cfg(target_os = "windows")]
    Windows(u32),
    #[cfg(target_os = "macos")]
    Mac(isize),
    #[cfg(not(target_os = "macos"))]
    Content(u64),
    #[cfg(not(target_os = "macos"))]
    Empty,
}
struct ClipboardImage {
    width: usize,
    height: usize,
    bytes: Vec<u8>,
}
enum ClipboardData {
    Image(ClipboardImage),
    Text(String),
    Empty,
}
struct ClipboardSnapshot {
    #[cfg(not(target_os = "macos"))]
    version: ClipboardVersion,
    data: ClipboardData,
}
enum PastePreview {
    Branch,
    Text(Vec<String>),
    Image(Vec<u8>),
    Unavailable(String),
}
struct OutlineRow {
    id: String,
    title: String,
    depth: usize,
    child_count: usize,
    closed: bool,
}

/// 在后台扫描文件夹。新请求会取消旧扫描，避免切换文件夹后显示过期结果。
struct LibraryScanner {
    jobs: Sender<(u64, Vec<PathBuf>, Vec<PathBuf>)>,
    results: Receiver<(u64, Vec<PathBuf>, bool)>,
    generation: Arc<AtomicU64>,
    scanning: bool,
    recent_updates: Vec<PathBuf>,
}
impl LibraryScanner {
    fn spawn() -> Self {
        let (jobs, job_rx) = mpsc::channel::<(u64, Vec<PathBuf>, Vec<PathBuf>)>();
        let (result_tx, results) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let worker_generation = Arc::clone(&generation);
        let _ = std::thread::Builder::new()
            .name("library-scan".into())
            .spawn(move || {
                while let Ok((id, roots, recent)) = job_rx.recv() {
                    let cancelled = || worker_generation.load(Ordering::Relaxed) != id;
                    let mut files: Vec<_> = recent
                        .into_iter()
                        .filter(|path| {
                            !cancelled()
                                && !in_backup_folder(path)
                                && path.is_file()
                                && is_xmind_file(path)
                        })
                        .collect();
                    if cancelled() {
                        continue;
                    }
                    if result_tx.send((id, files.clone(), false)).is_err() {
                        break;
                    }
                    for path in discover_xmind_files_until(roots, cancelled) {
                        if !files.contains(&path) {
                            files.push(path);
                        }
                        if files.len() >= 200 {
                            break;
                        }
                    }
                    if worker_generation.load(Ordering::Relaxed) == id
                        && result_tx.send((id, files, true)).is_err()
                    {
                        break;
                    }
                }
            });
        Self {
            jobs,
            results,
            generation,
            scanning: false,
            recent_updates: Vec::new(),
        }
    }
    fn request(&mut self, roots: &[PathBuf], recent: &[PathBuf]) {
        self.recent_updates.clear();
        let id = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let mut search_roots = platform::desktops();
        search_roots.extend_from_slice(roots);
        self.scanning = self.jobs.send((id, search_roots, recent.to_vec())).is_ok();
    }
    fn poll(&mut self) -> Option<Vec<PathBuf>> {
        let mut latest = None;
        while let Ok((id, files, complete)) = self.results.try_recv() {
            if id == self.generation.load(Ordering::Relaxed) {
                self.scanning = !complete;
                latest = Some(files);
            }
        }
        latest
    }
}
fn clipboard_image_png(image: ClipboardImage) -> anyhow::Result<Vec<u8>> {
    let width = u32::try_from(image.width).context("截图宽度超出支持范围")?;
    let height = u32::try_from(image.height).context("截图高度超出支持范围")?;
    let pixels = width.checked_mul(height).context("截图尺寸超出支持范围")?;
    anyhow::ensure!(pixels <= MAX_IMAGE_PIXELS, "截图超过 2500 万像素，无法粘贴");
    let expected = usize::try_from(pixels)
        .ok()
        .and_then(|pixels| pixels.checked_mul(4))
        .context("截图数据长度超出支持范围")?;
    anyhow::ensure!(image.bytes.len() == expected, "剪贴板截图数据不完整");
    let rgba =
        image::RgbaImage::from_raw(width, height, image.bytes).context("剪贴板截图格式无效")?;
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba).write_to(&mut png, image::ImageFormat::Png)?;
    Ok(png.into_inner())
}
/// 解码内嵌图片并先缩到预览尺寸再上传纹理。解码器本身没法降采样，但这里可以只保留
/// 一张缩小的 RGBA，避免「原图 + RGBA + ColorImage」三份全尺寸拷贝同时存在。
fn preview_color_image(bytes: &[u8]) -> Option<ColorImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let (width, height) = (img.width(), img.height());
    let edge = width.max(height);
    let img = if edge > PREVIEW_MAX_EDGE {
        let scale = PREVIEW_MAX_EDGE as f32 / edge as f32;
        // thumbnail 是盒式采样，比 Triangle/Lanczos 在这种 4 倍以上降采样里快一个量级，
        // 缩略图观感几乎无差别。
        img.thumbnail(
            ((width as f32 * scale) as u32).max(1),
            ((height as f32 * scale) as u32).max(1),
        )
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}
/// 内嵌图片的字节表。整表用 Arc 共享，投递一次解码任务只是克隆一个指针，
/// 不会把几十 MB 的附件再复制一遍。
type ImageEntries = Arc<BTreeMap<String, Vec<u8>>>;
/// 后台解码线程：主线程只管「要这张图」和「收结果」，25 MP 图的几百毫秒解码
/// 不再落在绘制帧里。单线程串行解码，天然就是「一次只解一张」。
struct ImageDecoder {
    jobs: Sender<(u64, String, ImageEntries)>,
    results: Receiver<(u64, String, Option<ColorImage>)>,
    /// 已投递、结果还没回来的路径，用来避免同一张图重复排队。
    pending: HashSet<String>,
    /// 文档每被整体替换一次就加一。旧文档在途的结果靠它丢掉，
    /// 否则同名的 `attachments/1.png` 会把上一张图贴到新文档上。
    generation: u64,
}
impl ImageDecoder {
    fn spawn() -> Self {
        let (jobs, job_rx) = mpsc::channel::<(u64, String, ImageEntries)>();
        let (result_tx, results) = mpsc::channel::<(u64, String, Option<ColorImage>)>();
        // 线程起不来也不致命：send 会失败，调用方退回主线程同步解码。
        let _ = std::thread::Builder::new()
            .name("image-decode".into())
            .spawn(move || {
                while let Ok((generation, path, entries)) = job_rx.recv() {
                    let decoded = entries
                        .get(&path)
                        .and_then(|bytes| preview_color_image(bytes));
                    if result_tx.send((generation, path, decoded)).is_err() {
                        break;
                    }
                }
            });
        Self {
            jobs,
            results,
            pending: HashSet::new(),
            generation: 0,
        }
    }
}
fn clipboard_text_topics(text: String) -> anyhow::Result<Option<Vec<String>>> {
    anyhow::ensure!(
        text.len() <= MAX_CLIPBOARD_TEXT_BYTES,
        "剪贴板文字超过 1 MB，无法粘贴"
    );
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut topics = Vec::new();
    for line in normalized
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
    {
        anyhow::ensure!(topics.len() < 1000, "一次最多可粘贴 1000 行文字");
        topics.push(line.to_owned());
    }
    Ok((!topics.is_empty()).then_some(topics))
}
#[cfg(not(target_os = "macos"))]
fn clipboard_content_version(
    kind: u8,
    bytes: &[u8],
    width: usize,
    height: usize,
) -> ClipboardVersion {
    let mut hasher = DefaultHasher::new();
    kind.hash(&mut hasher);
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    bytes.hash(&mut hasher);
    ClipboardVersion::Content(hasher.finish())
}

#[cfg(not(target_os = "macos"))]
fn clipboard_empty_version() -> ClipboardVersion {
    ClipboardVersion::Empty
}

fn clipboard_snapshot() -> Option<ClipboardSnapshot> {
    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return None;
    };
    if let Ok(image) = clipboard.get_image() {
        let bytes = image.bytes.into_owned();
        #[cfg(not(target_os = "macos"))]
        let version = clipboard_content_version(0, &bytes, image.width, image.height);
        return Some(ClipboardSnapshot {
            #[cfg(not(target_os = "macos"))]
            version,
            data: ClipboardData::Image(ClipboardImage {
                width: image.width,
                height: image.height,
                bytes,
            }),
        });
    }
    if let Ok(text) = clipboard.get_text() {
        #[cfg(not(target_os = "macos"))]
        let version = clipboard_content_version(1, text.as_bytes(), 0, 0);
        return Some(ClipboardSnapshot {
            #[cfg(not(target_os = "macos"))]
            version,
            data: ClipboardData::Text(text),
        });
    }
    Some(ClipboardSnapshot {
        #[cfg(not(target_os = "macos"))]
        version: clipboard_empty_version(),
        data: ClipboardData::Empty,
    })
}

fn clipboard_version() -> Option<ClipboardVersion> {
    #[cfg(target_os = "windows")]
    {
        if let Some(number) = clipboard_win::seq_num() {
            return Some(ClipboardVersion::Windows(number.get()));
        }
    }
    #[cfg(target_os = "macos")]
    {
        Some(ClipboardVersion::Mac(
            objc2_app_kit::NSPasteboard::generalPasteboard().changeCount(),
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        clipboard_snapshot().map(|snapshot| snapshot.version)
    }
}

fn clipboard_versions_match(
    previous: Option<ClipboardVersion>,
    current: Option<ClipboardVersion>,
) -> bool {
    match (previous, current) {
        (Some(previous), Some(current)) => previous == current,
        (None, None) => true,
        _ => false,
    }
}
fn is_xmind_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("xmind"))
}
fn is_outline_import_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        matches!(
            ext.to_string_lossy().to_ascii_lowercase().as_str(),
            "md" | "markdown" | "opml"
        )
    })
}
fn is_supported_image_file(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        matches!(
            ext.to_string_lossy().to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "bmp"
        )
    })
}
/// Outline files come from many Windows editors, so accept the encodings Chinese users
/// actually produce: UTF-8, UTF-16 with BOM, and GB18030 (a superset of GBK/GB2312).
fn decode_outline(bytes: &[u8]) -> Option<String> {
    let (encoding, body) = if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE][..]) {
        (encoding_rs::UTF_16LE, rest)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF][..]) {
        (encoding_rs::UTF_16BE, rest)
    } else if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_owned());
    } else {
        (encoding_rs::GB18030, bytes)
    };
    let (text, _, had_errors) = encoding.decode(body);
    (!had_errors).then(|| text.into_owned())
}
fn read_outline_file(path: &Path, format: &str) -> anyhow::Result<String> {
    let file = std::fs::File::open(path)
        .with_context(|| format!("无法读取 {format} 文件：{}", path.display()))?;
    let max_bytes = import::MAX_IMPORT_BYTES as u64;
    let size = file
        .metadata()
        .with_context(|| format!("无法读取 {format} 文件信息：{}", path.display()))?
        .len();
    anyhow::ensure!(size <= max_bytes, "{format} 文件超过 32 MB");

    let mut bytes = Vec::with_capacity(size as usize);
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("无法读取 {format} 文件：{}", path.display()))?;
    anyhow::ensure!(bytes.len() as u64 <= max_bytes, "{format} 文件超过 32 MB");
    decode_outline(&bytes).with_context(|| {
        format!(
            "{format} 文件不是 UTF-8、UTF-16 或 GB18030 编码：{}",
            path.display()
        )
    })
}
/// Validates a dropped image and keeps its original encoding, so photos stay small.
fn image_file_asset(path: &Path) -> anyhow::Result<ImageAsset> {
    let size = std::fs::metadata(path)
        .with_context(|| format!("无法读取图片信息：{}", path.display()))?
        .len();
    anyhow::ensure!(
        size <= MAX_IMAGE_FILE_BYTES,
        "图片文件超过 64 MB：{}",
        path.display()
    );
    let mut bytes = Vec::with_capacity(size as usize);
    std::fs::File::open(path)
        .with_context(|| format!("无法读取图片：{}", path.display()))?
        .take(MAX_IMAGE_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("无法读取图片：{}", path.display()))?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_IMAGE_FILE_BYTES,
        "图片文件超过 64 MB：{}",
        path.display()
    );
    let reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .with_context(|| format!("无法识别图片：{}", path.display()))?;
    let format = reader
        .format()
        .with_context(|| format!("无法识别图片：{}", path.display()))?;
    let extension = match format {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::Bmp => "bmp",
        other => anyhow::bail!("不支持的图片格式（{other:?}）：{}", path.display()),
    };
    let (width, height) = reader
        .into_dimensions()
        .with_context(|| format!("无法读取图片尺寸：{}", path.display()))?;
    let pixels = width.checked_mul(height).context("图片尺寸超出支持范围")?;
    anyhow::ensure!(
        pixels <= MAX_IMAGE_PIXELS,
        "图片超过 2500 万像素：{}",
        path.display()
    );
    Ok(ImageAsset::new(extension, bytes))
}
#[derive(Clone)]
struct SavedSession {
    path: PathBuf,
    zoom: f32,
    pan: Vec2,
    closed: HashSet<String>,
}
fn hex_encode(text: &str) -> String {
    text.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}
fn hex_decode(text: &str) -> Option<String> {
    fn nibble(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }

    let bytes = text.as_bytes();
    if bytes.len() % 2 != 0 {
        return None;
    }
    let decoded = bytes
        .chunks_exact(2)
        .map(|pair| Some((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(decoded).ok()
}
fn read_path_list(file: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(file)
        .ok()
        .into_iter()
        .flat_map(|text| text.lines().map(str::to_owned).collect::<Vec<_>>())
        .filter_map(|line| hex_decode(&line).map(PathBuf::from))
        .filter(|path| !path.as_os_str().is_empty())
        .collect()
}
fn write_path_list(file: &Path, paths: &[PathBuf]) -> anyhow::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = paths
        .iter()
        .map(|path| hex_encode(&path.to_string_lossy()))
        .collect::<Vec<_>>()
        .join("\n");
    rust_xmind::document::atomic_write(file, text.as_bytes())
}
#[cfg(test)]
fn read_session(file: &Path) -> Option<SavedSession> {
    let text = std::fs::read_to_string(file).ok()?;
    parse_session(&text)
}
fn parse_session(text: &str) -> Option<SavedSession> {
    let mut lines = text.lines();
    let version = lines.next()?;
    if !matches!(version, "1" | "2") {
        return None;
    }
    let path = PathBuf::from(hex_decode(lines.next()?)?);
    let zoom = lines.next()?.parse::<f32>().ok()?;
    let x = lines.next()?.parse::<f32>().ok()?;
    let y = lines.next()?.parse::<f32>().ok()?;
    if !zoom.is_finite() || !x.is_finite() || !y.is_finite() {
        return None;
    }
    let zoom = zoom.clamp(0.12, 3.0);
    let closed = lines
        .next()
        .unwrap_or("")
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|id| {
            if version == "2" {
                hex_decode(id)
            } else {
                Some(id.to_owned())
            }
        })
        .collect::<Option<HashSet<_>>>()?;
    Some(SavedSession {
        path,
        zoom,
        pan: vec2(x, y),
        closed,
    })
}
fn session_text(path: &Path, zoom: f32, pan: Vec2, closed: &HashSet<String>) -> String {
    let mut ids: Vec<_> = closed.iter().map(|id| hex_encode(id)).collect();
    ids.sort();
    format!(
        "2\n{}\n{zoom:.5}\n{:.3}\n{:.3}\n{}\n",
        hex_encode(&path.to_string_lossy()),
        pan.x,
        pan.y,
        ids.join(",")
    )
}
const BACKUP_FOLDER: &str = "RustXmind Backups";
const BACKUP_PREFIX: &str = "rustxmind-v3-";
const SHORT_BACKUP_PREFIX: &str = "rustxmind-short-";
fn in_backup_folder(path: &Path) -> bool {
    path.ancestors().any(|p| {
        p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(BACKUP_FOLDER))
    })
}
fn parse_backup_name(name: &str) -> Option<(u128, u64, u64, &str)> {
    let mut parts = name
        .strip_prefix(BACKUP_PREFIX)
        .or_else(|| name.strip_prefix(SHORT_BACKUP_PREFIX))?
        .splitn(4, '-');
    let time = parts.next()?.parse().ok()?;
    let index = parts.next()?.parse().ok()?;
    let hash = parts.next()?;
    let original = parts.next()?;
    if hash.len() != 16 || original.is_empty() {
        return None;
    }
    Some((time, index, u64::from_str_radix(hash, 16).ok()?, original))
}
fn managed_backup(path: &Path) -> bool {
    if !in_backup_folder(path) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if let Some(old) = lower.strip_prefix("rustxmind-auto-") {
        return old.rsplit_once('-').is_some_and(|(_, end)| {
            end.split('.')
                .next()
                .is_some_and(|n| n.parse::<u64>().is_ok())
        });
    }
    if let Some(old) = lower.strip_prefix("rustxmind-v2-") {
        let mut parts = old.splitn(3, '-');
        return parts.next().is_some_and(|v| v.parse::<u128>().is_ok())
            && parts.next().is_some_and(|v| v.parse::<u64>().is_ok())
            && parts.next().is_some_and(|v| !v.is_empty());
    }
    parse_backup_name(&lower).is_some()
}
fn backup_existing_file(path: &Path) -> anyhow::Result<Option<PathBuf>> {
    if !path.is_file() {
        return Ok(None);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let folder = parent.join(BACKUP_FOLDER);
    std::fs::create_dir_all(&folder)
        .with_context(|| format!("无法创建备份文件夹 {}", folder.display()))?;
    let original = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("无法识别备份文件名")?;
    // 给时间、序号和指纹预留空间。长文件名单独分组，避免和短文件同名。
    let shortened;
    let (prefix, original) = if original.len() > 160 {
        let hint: String = original.chars().take(30).collect();
        shortened = format!("{hint}-{:016x}.xmind", fingerprint(original.as_bytes()));
        (SHORT_BACKUP_PREFIX, shortened.as_str())
    } else {
        (BACKUP_PREFIX, original)
    };

    let mut versions = Vec::new();
    for entry in std::fs::read_dir(&folder)?.flatten() {
        let candidate = entry.path();
        if !candidate.is_file() {
            continue;
        }
        let Some((time, number, stamp, name)) = candidate
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|name| name.starts_with(prefix))
            .and_then(parse_backup_name)
        else {
            continue;
        };
        if name == original {
            versions.push((time, number, stamp, candidate));
        }
    }
    versions.sort_by_key(|(time, number, ..)| (*time, *number));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let (stamp, index) = match versions.last() {
        Some((time, number, ..)) if *time >= now => {
            (*time, number.checked_add(1).context("备份序号超出范围")?)
        }
        _ => (now, 0),
    };
    let bytes = Document::read_archive(path)
        .with_context(|| format!("无法读取原文件以创建备份：{}", path.display()))?;
    let hash = fingerprint(&bytes);
    let backup = folder.join(format!("{prefix}{stamp}-{index}-{hash:016x}-{original}"));
    rust_xmind::document::atomic_create(&backup, &bytes)
        .with_context(|| format!("原文件尚未覆盖，备份失败：{}", backup.display()))?;
    let keep_from = versions.len().saturating_sub(9);
    for (_, _, expected, old) in versions.into_iter().take(keep_from) {
        // 用户另行编辑过的副本和无法校验的文件都不参与删除。
        if Document::read_archive(&old).is_ok_and(|data| fingerprint(&data) == expected) {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(Some(backup))
}
pub struct MindApp {
    tabs: Vec<Tab>,
    active: usize,
    disk: Option<u64>,
    extra: HashSet<String>,
    branch: Option<BranchView>,
    editing_note: bool,
    viewer: Option<Viewer>,
    global: Option<GlobalSearch>,
    conflict: bool,
    more_recoveries: Vec<PathBuf>,
    doc: Document,
    path: Option<PathBuf>,
    saved: Vec<u8>,
    welcome: bool,
    font: Typography,
    layout: Layout,
    selected: String,
    closed: HashSet<String>,
    undo: Vec<Document>,
    redo: Vec<Document>,
    zoom: f32,
    pan: Vec2,
    fit: bool,
    search: String,
    replace_text: String,
    show_replace: bool,
    search_index: usize,
    outline_mode: bool,
    outline_rows: Vec<OutlineRow>,
    focus: Option<String>,
    editor: Option<(String, String)>,
    editor_focus: bool,
    delete_target: Option<(Vec<String>, usize)>,
    paste_preview: Option<PastePreview>,
    pending: Option<Action>,
    exit_origin: Option<usize>,
    exit_discard: HashSet<usize>,
    allow_close: bool,
    error: Option<String>,
    status: String,
    images: HashMap<String, TextureHandle>,
    image_failures: HashSet<String>,
    /// 当前文档引用到的图片路径，`rebuild` 时刷新。解码结果回来时用它判断这张图
    /// 是不是已经被删掉了，避免往缓存里塞一个没人引用的纹理。
    image_refs: HashSet<String>,
    decoder: ImageDecoder,
    drag: Option<String>,
    tab_id: String,
    clipboard: Option<ClipboardBranch>,
    branch_clipboard_version: Option<ClipboardVersion>,
    drop_target: Option<String>,
    files: Vec<PathBuf>,
    session_file: PathBuf,
    session_cache: String,
    unavailable: Vec<SavedSession>,
    last_session_write: Instant,
    last_change: Instant,
    last_draft: Option<Instant>,
    autosaved: Vec<u8>,
    recovery_dir: PathBuf,
    recover: Option<PathBuf>,
    recovery_lock: Option<RecoveryLock>,
    recovered_from: Option<(PathBuf, RecoveryLock)>,
    data_dir: PathBuf,
    library_roots: Vec<PathBuf>,
    library_filter: String,
    recent_files: Vec<PathBuf>,
    library_scanner: LibraryScanner,
    help: bool,
    preview: Option<PathBuf>,
    preview_frame: usize,
}
impl MindApp {
    pub fn new(cc: &eframe::CreationContext<'_>, font: Typography, path: Option<PathBuf>) -> Self {
        #[cfg(target_os = "macos")]
        crate::macos::route_quit_to_window();
        Self::with_context(&cc.egui_ctx, font, path)
    }
    fn with_context(ctx: &Context, font: Typography, path: Option<PathBuf>) -> Self {
        let mut fonts = FontDefinitions::default();
        fonts
            .font_data
            .insert("cjk".into(), FontData::from_owned(font.bytes.clone()));
        fonts
            .families
            .get_mut(&FontFamily::Proportional)
            .unwrap()
            .insert(0, "cjk".into());
        fonts
            .families
            .get_mut(&FontFamily::Monospace)
            .unwrap()
            .push("cjk".into());
        ctx.set_fonts(fonts);
        let mut style = (*ctx.style()).clone();
        style.visuals = Visuals::light();
        style.visuals.panel_fill = Color32::WHITE;
        style.visuals.window_fill = Color32::WHITE;
        style.visuals.window_rounding = Rounding::same(16.);
        style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(243, 245, 250);
        style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(243, 245, 250);
        style.visuals.widgets.inactive.rounding = Rounding::same(7.);
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(234, 237, 255);
        style.visuals.widgets.active.bg_fill = Color32::from_rgb(220, 225, 255);
        style.visuals.selection.bg_fill = Color32::from_rgb(211, 220, 255);
        style.visuals.selection.stroke = Stroke::new(1., ACCENT);
        style.visuals.override_text_color = Some(INK);
        style.spacing.button_padding = vec2(12., 7.);
        style.spacing.item_spacing = vec2(10., 10.);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(15.));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
        ctx.set_style(style);
        let doc = Document::blank();
        let selected = doc.root_id();
        let saved = doc.xml().bytes();
        let layout = layout::compute(&doc, &font, &HashSet::new());
        let base = platform::data_dir();
        let mut more_recoveries = recovery_candidates(&base);
        let recover = more_recoveries.pop();
        let recovery_dir = base.join(format!(
            "session-{}-{}",
            std::process::id(),
            rust_xmind::document::id()
        ));
        let session_file = base.join("last-session.txt");
        let session_cache = std::fs::read_to_string(&session_file).unwrap_or_default();
        let library_roots_file = base.join("library-folders.txt");
        let recent_files_file = base.join("recent-files.txt");
        let library_roots = read_path_list(&library_roots_file);
        let recent_files = read_path_list(&recent_files_file)
            .into_iter()
            .filter(|path| !in_backup_folder(path))
            .take(16)
            .collect::<Vec<_>>();
        let mut app = Self {
            tabs: Vec::new(),
            active: 0,
            disk: None,
            extra: HashSet::new(),
            branch: None,
            editing_note: false,
            viewer: None,
            global: None,
            conflict: false,
            more_recoveries,
            doc,
            path: None,
            saved,
            welcome: true,
            font,
            layout,
            selected,
            closed: HashSet::new(),
            undo: vec![],
            redo: vec![],
            zoom: 1.,
            pan: Vec2::ZERO,
            fit: true,
            search: String::new(),
            replace_text: String::new(),
            show_replace: false,
            search_index: 0,
            outline_mode: false,
            outline_rows: Vec::new(),
            focus: None,
            editor: None,
            editor_focus: false,
            delete_target: None,
            paste_preview: None,
            pending: None,
            exit_origin: None,
            exit_discard: HashSet::new(),
            allow_close: false,
            error: None,
            status: "所有想法，只保存在你的电脑上".into(),
            images: HashMap::new(),
            image_failures: HashSet::new(),
            image_refs: HashSet::new(),
            decoder: ImageDecoder::spawn(),
            drag: None,
            tab_id: rust_xmind::document::id(),
            clipboard: None,
            branch_clipboard_version: None,
            drop_target: None,
            files: Vec::new(),
            session_file,
            session_cache,
            unavailable: Vec::new(),
            last_session_write: Instant::now(),
            last_change: Instant::now(),
            last_draft: None,
            autosaved: vec![],
            recovery_dir,
            recover,
            recovery_lock: None,
            recovered_from: None,
            data_dir: base,
            library_roots,
            library_filter: String::new(),
            recent_files,
            library_scanner: LibraryScanner::spawn(),
            help: false,
            preview: std::env::args().find_map(|a| a.strip_prefix("--preview=").map(PathBuf::from)),
            preview_frame: 0,
        };
        app.library_scanner
            .request(&app.library_roots, &app.recent_files);
        if let Some(p) = path {
            app.open_on_startup(p);
        } else if app.preview.is_none() && !cfg!(test) {
            app.restore_session();
        }
        if app.preview.is_some() {
            app.replace(Document::demo(), None, false);
            app.saved = app.doc.xml().bytes();
            app.recover = None;
            if std::env::args().any(|a| a == "--welcome") {
                app.welcome = true;
            }
        }
        app
    }
    fn dirty(&self) -> bool {
        !self.welcome && self.doc.xml().bytes() != self.saved
    }
    fn rebuild(&mut self) {
        self.extra.clear();
        if self
            .branch
            .as_ref()
            .is_some_and(|b| self.doc.node(&b.id).is_none())
        {
            self.leave_branch();
        }
        let root = self
            .branch
            .as_ref()
            .and_then(|b| self.doc.node(&b.id))
            .unwrap_or(self.doc.root());
        self.layout = layout::compute_branch(&self.doc, &self.font, &self.closed, root);
        self.outline_rows = Self::collect_outline_rows(root, &self.closed);
        let visible = |id: &str| {
            if self.outline_mode {
                self.outline_rows.iter().any(|r| r.id == id)
            } else {
                self.layout.nodes.iter().any(|n| n.id == id)
            }
        };
        while !visible(&self.selected) {
            let Some(parent) = self.doc.parent(&self.selected) else {
                self.selected = root.attr("id").unwrap_or_default().to_owned();
                break;
            };
            self.selected = parent;
        }
        // 一次 snapshot 同时喂给「谁还在用图」和解码结果校验，别为了省事再走一遍。
        self.image_refs = self
            .doc
            .snapshot()
            .images
            .into_iter()
            .collect::<HashSet<String>>();
        self.prune_image_cache();
    }
    /// 丢掉文档已不再引用的纹理与失败记录：删除主题、撤销粘贴之后显存才会回落，
    /// 否则缓存只涨不落。
    fn prune_image_cache(&mut self) {
        if self.images.is_empty() && self.image_failures.is_empty() {
            return;
        }
        self.images.retain(|path, _| self.image_refs.contains(path));
        self.image_failures
            .retain(|path| self.image_refs.contains(path));
    }
    /// 收后台解码的结果。纹理必须在主线程上传，所以解码线程只回 `ColorImage`。
    fn poll_image_results(&mut self, ctx: &Context) {
        loop {
            let (generation, path, decoded) = match self.decoder.results.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    // 解码线程没了：清掉排队，让 ensure 退回主线程同步解码，
                    // 否则会一直停在占位上并每帧请求重绘。
                    self.decoder.pending.clear();
                    break;
                }
            };
            self.decoder.pending.remove(&path);
            if generation != self.decoder.generation {
                continue;
            }
            // 解码期间这张图可能已经被删了，别再往缓存里塞。
            if !self.image_refs.contains(&path) {
                continue;
            }
            match decoded {
                Some(col) => {
                    self.images.insert(
                        path.clone(),
                        ctx.load_texture(&path, col, TextureOptions::LINEAR),
                    );
                }
                None => {
                    self.image_failures.insert(path);
                }
            }
        }
        // 有任务在飞就必须让下一帧回来收结果，否则会一直停在占位上。
        if !self.decoder.pending.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
    /// 保证某张图最终有纹理：已缓存/已失败/在排队就什么都不做，否则投递给解码线程；
    /// 线程不可用时退回主线程同步解码，宁可卡一帧也不要留个空框。
    fn ensure_image_texture(&mut self, ctx: &Context, path: &str) {
        if self.images.contains_key(path)
            || self.image_failures.contains(path)
            || self.decoder.pending.contains(path)
            || self.decoder.pending.len() >= MAX_IMAGE_DECODES_IN_FLIGHT
        {
            return;
        }
        let entries = self.doc.entries_shared();
        if self
            .decoder
            .jobs
            .send((self.decoder.generation, path.to_owned(), entries.clone()))
            .is_ok()
        {
            self.decoder.pending.insert(path.to_owned());
            // 投递这一帧结束时必须安排下一帧，否则窗口空闲时结果没人来收，
            // 图会一直停在占位上直到用户碰一下鼠标。
            ctx.request_repaint_after(Duration::from_millis(16));
            return;
        }
        match entries
            .get(path)
            .and_then(|bytes| preview_color_image(bytes))
        {
            Some(col) => {
                self.images.insert(
                    path.to_owned(),
                    ctx.load_texture(path, col, TextureOptions::LINEAR),
                );
            }
            None => {
                self.image_failures.insert(path.to_owned());
            }
        }
    }
    fn collect_outline_rows(
        root: &rust_xmind::xml::Element,
        closed: &HashSet<String>,
    ) -> Vec<OutlineRow> {
        fn walk(
            node: &rust_xmind::xml::Element,
            depth: usize,
            closed: &HashSet<String>,
            rows: &mut Vec<OutlineRow>,
        ) {
            let Some(id) = node.attr("id") else {
                return;
            };
            let children = ["attached", "summary", "detached"]
                .into_iter()
                .flat_map(|kind| topics(node, kind))
                .collect::<Vec<_>>();
            let is_closed = closed.contains(id);
            rows.push(OutlineRow {
                id: id.to_owned(),
                title: title(node),
                depth,
                child_count: children.len(),
                closed: is_closed,
            });
            if !is_closed {
                for child in children {
                    walk(child, depth + 1, closed, rows);
                }
            }
        }

        let mut rows = Vec::new();
        walk(root, 0, closed, &mut rows);
        rows
    }
    fn change(&mut self, f: impl FnOnce(&mut Document) -> anyhow::Result<()>) {
        let old = self.doc.clone();
        match f(&mut self.doc) {
            Ok(()) => {
                if old.xml() != self.doc.xml() {
                    self.undo.push(old);
                    if self.undo.len() > 100 {
                        self.undo.remove(0);
                    }
                    self.redo.clear();
                    self.last_change = Instant::now();
                    self.rebuild();
                    self.status = "更改将在 2 秒后自动暂存".into();
                }
            }
            Err(e) => {
                self.doc = old;
                self.error = Some(format!("{e:#}"))
            }
        }
    }
    fn undo(&mut self) {
        if let Some(d) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.doc, d));
            self.last_change = Instant::now();
            self.rebuild();
        }
    }
    fn redo(&mut self) {
        if let Some(d) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.doc, d));
            self.last_change = Instant::now();
            self.rebuild();
        }
    }
    fn replace(&mut self, doc: Document, path: Option<PathBuf>, unsaved: bool) {
        self.clear_recovery();
        self.branch = None;
        self.focus = None;
        self.disk = None;
        self.editing_note = false;
        self.pan = Vec2::ZERO;
        self.zoom = 1.;
        self.drag = None;
        self.drop_target = None;
        let recent_path = path.clone();
        self.tab_id = rust_xmind::document::id();
        self.doc = doc;
        self.path = path;
        self.saved = if unsaved {
            vec![]
        } else {
            self.doc.xml().bytes()
        };
        self.welcome = false;
        self.selected = self.doc.root_id();
        self.closed.clear();
        self.undo.clear();
        self.redo.clear();
        self.images.clear();
        self.image_failures.clear();
        self.image_refs.clear();
        // 换了文档，在途的解码结果属于上一份文件，加一代让它们回来时被丢掉。
        self.decoder.generation += 1;
        self.decoder.pending.clear();
        self.editor = None;
        self.search.clear();
        self.replace_text.clear();
        self.show_replace = false;
        self.outline_mode = false;
        self.autosaved.clear();
        self.last_change = Instant::now();
        self.rebuild();
        self.fit = true;
        self.status = "Tab 子主题 · Enter 同级 · 双击编辑 · 拖动调整结构".into();
        if let Some(path) = recent_path {
            self.remember_recent(path);
        }
    }
    fn remember_recent(&mut self, path: PathBuf) {
        if in_backup_folder(&path) {
            return;
        }
        if self.library_scanner.scanning {
            self.library_scanner
                .recent_updates
                .retain(|old| old != &path);
            self.library_scanner.recent_updates.insert(0, path.clone());
            self.library_scanner.recent_updates.truncate(16);
        }
        self.recent_files.retain(|old| old != &path);
        self.recent_files.insert(0, path.clone());
        self.recent_files.truncate(16);
        self.files.retain(|old| old != &path);
        self.files.insert(0, path);
        self.files.truncate(200);
        if let Err(error) =
            write_path_list(&self.data_dir.join("recent-files.txt"), &self.recent_files)
        {
            self.error = Some(format!("导图已打开，但最近打开记录暂时无法保存：{error}"));
        }
    }
    fn add_library_root(&mut self, path: PathBuf) {
        if !path.is_dir() {
            self.status = "请选择一个有效文件夹".into();
            return;
        }
        if self.library_roots.contains(&path) {
            self.status = "这个文件夹已添加到本地导图".into();
            return;
        }
        let mut roots = self.library_roots.clone();
        roots.push(path);
        match write_path_list(&self.data_dir.join("library-folders.txt"), &roots) {
            Ok(()) => {
                self.library_roots = roots;
                self.library_scanner
                    .request(&self.library_roots, &self.recent_files);
                self.status = "已添加文件夹，正在查找导图".into();
            }
            Err(error) => self.error = Some(format!("无法保存导图文件夹：{error:#}")),
        }
    }
    fn remove_library_root(&mut self, path: &Path) {
        let mut roots = self.library_roots.clone();
        roots.retain(|root| root != path);
        match write_path_list(&self.data_dir.join("library-folders.txt"), &roots) {
            Ok(()) => {
                self.library_roots = roots;
                self.library_scanner
                    .request(&self.library_roots, &self.recent_files);
                self.status = "已从本地导图列表移除文件夹".into();
            }
            Err(error) => self.error = Some(format!("无法更新导图文件夹：{error:#}")),
        }
    }
    fn open_on_startup(&mut self, p: PathBuf) {
        // 副本没有可持久化路径，先还原工作区，再在新标签打开副本。
        if is_outline_import_file(&p)
            || managed_backup(&p)
            || recovery_dir_for(&p, &self.data_dir).is_some()
        {
            self.restore_session();
            self.load(p);
            return;
        }
        self.prepare_explicit_open(&p);
        self.load(p);
        if self.welcome {
            let error = self.error.take();
            self.restore_session();
            if error.is_some() {
                self.error = error;
            }
        }
    }
    fn load(&mut self, p: PathBuf) {
        let mut disk = None;
        if let Some(dir) = recovery_dir_for(&p, &self.data_dir) {
            match read_recovery(&dir) {
                Ok((doc, _lock)) => {
                    self.park_current();
                    self.replace(doc, None, true);
                    // 仅移除已成功打开的候选项，保留其他提示及原始暂存。
                    let opened = dir.join("autosave.xmind");
                    self.more_recoveries
                        .retain(|path| !same_path(path, &opened));
                    if self
                        .recover
                        .as_ref()
                        .is_some_and(|path| same_path(path, &opened))
                    {
                        self.recover = self.more_recoveries.pop();
                    }
                    self.status = "已打开暂存副本，请另存为新文件".into();
                }
                Err(e) => self.error = Some(format!("无法打开暂存：{e:#}")),
            }
            return;
        }
        if is_xmind_file(&p) && managed_backup(&p) {
            match Document::open(&p) {
                Ok(doc) => {
                    self.park_current();
                    self.replace(doc, None, true);
                    if let Some(index) = self
                        .unavailable
                        .iter()
                        .position(|saved| same_path(&saved.path, &p))
                    {
                        let saved = self.unavailable.remove(index);
                        self.apply_view(saved);
                    }
                    self.status = "已打开自动备份副本，请另存为新文件".into();
                }
                Err(e) => self.error = Some(format!("备份打开失败：{e:#}")),
            }
            return;
        }
        if is_xmind_file(&p) && self.activate_file(&p) {
            return;
        }
        let ext = p
            .extension()
            .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let result = match ext.as_str() {
            "xmind" => read_map(&p).map(|(doc, stamp)| {
                disk = Some(stamp);
                (doc, Some(p.clone()), false, None)
            }),
            "md" | "markdown" => read_outline_file(&p, "Markdown")
                .and_then(|text| {
                    let fallback = p
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    import::markdown(&text, &fallback)
                })
                .map(|doc| (doc, None, true, Some("Markdown 导入完成，请另存为 XMind"))),
            "opml" => read_outline_file(&p, "OPML")
                .and_then(|text| {
                    let fallback = p
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    import::opml(&text, &fallback)
                })
                .map(|doc| (doc, None, true, Some("OPML 导入完成，请另存为 XMind"))),
            _ => Err(anyhow::anyhow!("不支持的文件类型：{}", p.display())),
        };
        match result {
            Ok((doc, path, unsaved, status)) => {
                let pending = path.as_ref().and_then(|p| {
                    self.unavailable
                        .iter()
                        .position(|saved| same_path(p, &saved.path))
                });
                self.park_current();
                self.replace(doc, path, unsaved);
                self.disk = disk;
                if let Some(i) = pending {
                    let saved = self.unavailable.remove(i);
                    self.apply_view(saved);
                }
                if let Some(status) = status {
                    self.status = status.into();
                }
            }
            Err(e) => self.error = Some(format!("打开失败\n{e:#}")),
        }
    }
    fn request(&mut self, a: Action) {
        self.commit_editor();
        if self.editor.is_some() {
            return;
        }
        if matches!(a, Action::Close) {
            self.exit_origin = Some(self.active);
            self.exit_discard.clear();
        }
        if matches!(a, Action::CloseTab | Action::Close) && self.dirty() {
            self.pending = Some(a)
        } else {
            self.perform(a)
        }
    }
    fn perform(&mut self, a: Action) {
        match a {
            Action::New => {
                self.park_current();
                self.replace(Document::blank(), None, true)
            }
            Action::Demo => {
                self.park_current();
                self.replace(Document::demo(), None, true)
            }
            Action::Open => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("支持的导图", &["xmind", "md", "markdown", "opml"])
                    .pick_file()
                {
                    self.load(p)
                }
            }
            Action::Load(p) => self.load(p),
            Action::CloseTab => self.close_tab(),
            Action::Close => {
                // 逐个确认，保留全部标签直到最后一次确认。中途取消仍可继续编辑。
                if self.dirty() {
                    self.exit_discard.insert(self.active);
                }
                let next = self.tabs.iter().enumerate().find_map(|(i, t)| {
                    let index = i + usize::from(i >= self.active);
                    (t.dirty() && !self.exit_discard.contains(&index)).then_some(index)
                });
                if let Some(index) = next {
                    self.switch_to(index);
                    self.pending = Some(Action::Close);
                } else {
                    self.persist_session(true);
                    self.clear_recovery();
                    for tab in &mut self.tabs {
                        tab.clear_recovery();
                    }
                    self.allow_close = true;
                }
            }
        }
    }
    fn cancel_close(&mut self) {
        self.pending = None;
        self.exit_discard.clear();
        self.exit_origin = None;
    }
    fn save(&mut self, as_new: bool) -> bool {
        self.commit_editor();
        if self.editor.is_some() {
            return false;
        }
        let p = if as_new || self.path.is_none() {
            rfd::FileDialog::new()
                .add_filter("XMind 导图", &["xmind"])
                .set_file_name(
                    self.path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .unwrap_or("未命名导图.xmind"),
                )
                .save_file()
        } else {
            self.path.clone()
        };
        if let Some(mut p) = p {
            if p.extension().is_none() {
                p.set_extension("xmind");
            }
            if managed_backup(&p) {
                self.error = Some("不能覆盖自动备份，请另选文件名".into());
                return false;
            }
            if recovery_dir_for(&p, &self.data_dir).is_some() {
                self.error = Some("不能覆盖暂存文件，请另选保存位置".into());
                return false;
            }
            if self
                .tabs
                .iter()
                .any(|t| t.path.as_ref().is_some_and(|path| same_path(path, &p)))
            {
                self.error = Some("该文件已在其他标签页打开，请另选文件名".into());
                return false;
            }
            let same_file = self.path.as_ref().is_some_and(|path| same_path(path, &p));
            if same_file && !self.dirty() {
                self.conflict = !self.disk_matches(&p);
                return !self.conflict;
            }
            let replace_existing = p.is_file();
            let _save_lock = if replace_existing {
                match lock_save(&p) {
                    Ok(lock) => Some(lock),
                    Err(e) => {
                        self.error = Some(format!("无法取得保存锁：{e:#}"));
                        return false;
                    }
                }
            } else {
                None
            };
            if same_file && !self.disk_matches(&p) {
                self.conflict = true;
                return false;
            }

            let backup = if replace_existing {
                match backup_existing_file(&p) {
                    Ok(path) => path,
                    Err(e) => {
                        self.error = Some(format!("备份失败，原文件未覆盖\n{e:#}"));
                        return false;
                    }
                }
            } else {
                None
            };
            let result = (|| -> anyhow::Result<u64> {
                let bytes = self.doc.validated_bytes()?;
                if let Some(original) = &backup {
                    rust_xmind::document::atomic_write_checked(&p, &bytes, || {
                        if same_file {
                            anyhow::ensure!(
                                self.disk_matches(&p),
                                "文件在保存期间发生变化，请另存副本"
                            );
                        } else {
                            anyhow::ensure!(
                                Document::read_archive(&p)? == Document::read_archive(original)?,
                                "另存目标已变化，已停止覆盖"
                            );
                        }
                        Ok(())
                    })?;
                } else {
                    anyhow::ensure!(!replace_existing && !same_file, "原文件已丢失，请另存副本");
                    rust_xmind::document::atomic_create(&p, &bytes)?;
                }
                Ok(fingerprint(&bytes))
            })();
            match result {
                Ok(stamp) => {
                    self.disk = Some(stamp);
                    self.saved = self.doc.xml().bytes();
                    self.path = Some(p.clone());
                    self.unavailable.retain(|saved| !same_path(&p, &saved.path));
                    self.clear_recovery();
                    self.remember_recent(p.clone());
                    self.status = if let Some(backup) = backup {
                        format!("已保存；原文件备份在 {}", backup.display())
                    } else {
                        format!("已保存到 {}", p.display())
                    };
                    true
                }
                Err(e) => {
                    self.error = Some(format!("保存失败\n{e:#}"));
                    false
                }
            }
        } else {
            false
        }
    }
    fn export(&mut self, ext: &str) {
        self.commit_editor();
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("我的导图");
        if let Some(mut p) = rfd::FileDialog::new()
            .add_filter(ext, &[ext])
            .set_file_name(format!("{name}.{ext}"))
            .save_file()
        {
            if p.extension().is_none() {
                p.set_extension(ext);
            }
            if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
                || self
                    .path
                    .iter()
                    .chain(self.tabs.iter().filter_map(|t| t.path.as_ref()))
                    .any(|file| same_path(file, &p))
            {
                self.error = Some(format!(
                    "请选择扩展名为 .{ext} 的导出文件，不能覆盖已打开的导图"
                ));
                return;
            }
            let result = match ext {
                "md" => {
                    rust_xmind::document::atomic_write(&p, export::markdown(&self.doc).as_bytes())
                }
                "mm" => {
                    rust_xmind::document::atomic_write(&p, export::freemind(&self.doc).as_bytes())
                }
                _ => export::png(&self.doc, &self.font, &p).map(|_| ()),
            };
            match result {
                Ok(()) => self.status = format!("已导出 {}", p.display()),
                Err(e) => self.error = Some(format!("导出失败：{e:#}")),
            }
        }
    }
    fn start_edit(&mut self) {
        if let Some(n) = self.doc.node(&self.selected) {
            self.editing_note = false;
            self.editor = Some((self.selected.clone(), title(n)));
            self.editor_focus = true;
        }
    }
    fn cancel_editor(&mut self) {
        self.editing_note = false;
        self.editor_focus = false;
        self.editor = None;
        if self.last_draft.take().is_some() {
            self.last_change = Instant::now() - Duration::from_secs(3);
            self.autosave_checked(true);
            if !self.dirty() {
                self.status = "已取消编辑".into();
            }
        }
    }
    fn commit_editor(&mut self) {
        if let Some((id, t)) = self.editor.take() {
            let note = std::mem::take(&mut self.editing_note);
            if note && self.doc.has_rich_note(&id) {
                self.last_draft = None;
                return;
            }
            self.change(|d| {
                if note {
                    d.set_note(&id, t.clone())
                } else {
                    d.rename(&id, t.clone())
                }
            });
            if self.error.is_some() {
                self.editor = Some((id, t));
                self.editing_note = note;
            } else if self.last_draft.take().is_some() {
                // 完成时草稿可能已再次更改，不保留旧的编辑快照。
                self.autosave_checked(true);
            }
        }
    }
    fn add(&mut self, sibling: bool) {
        let sibling = sibling && self.branch.as_ref().is_none_or(|b| b.id != self.selected);
        let selected = self.selected.clone();
        let mut added = None;
        self.change(|d| {
            added = Some(d.add(&selected, sibling, "新主题")?);
            Ok(())
        });
        if let Some(id) = added {
            self.closed.remove(&selected);
            self.selected = id;
            self.rebuild();
            self.start_edit();
        }
    }
    fn can_add_images(&self, target: &str) -> bool {
        self.doc.node(target).is_some()
    }
    fn copy_branch(&mut self, cut: bool) {
        let Some(ids) = self.selection_roots() else {
            return;
        };
        if cut && ids.contains(&self.doc.root_id()) {
            self.status = "中心主题不能剪切，概要主题不能单独复制".into();
            return;
        }
        if cut {
            if let Err(error) = self.doc.validate_cut_assets(&ids) {
                self.error = Some(format!("{error:#}"));
                return;
            }
        }
        let clip = ClipboardBranch {
            source_tab: self.tab_id.clone(),
            source: self.doc.clone(),
            ids: ids.clone(),
            cut,
        };
        if cut {
            let before = self.doc.xml().bytes();
            self.change(|d| ids.iter().try_for_each(|id| d.delete(id)));
            if self.doc.xml().bytes() != before {
                self.clipboard = Some(clip);
                self.branch_clipboard_version = clipboard_version();
                self.status = "分支已剪切，可在目标主题上按 Ctrl+V 粘贴".into();
            }
        } else {
            self.clipboard = Some(clip);
            self.branch_clipboard_version = clipboard_version();
            self.status = "分支已复制，可在目标主题上按 Ctrl+V 粘贴".into();
        }
    }
    fn paste_clipboard(&mut self) {
        let branch_clipboard_is_current = self.clipboard.is_some()
            && clipboard_versions_match(self.branch_clipboard_version, clipboard_version());
        if branch_clipboard_is_current {
            self.paste_branch();
            return;
        }
        let data = clipboard_snapshot()
            .map(|snapshot| snapshot.data)
            .unwrap_or(ClipboardData::Empty);
        match data {
            ClipboardData::Image(image) => match clipboard_image_png(image) {
                Ok(png) => self.paste_image_topic(png),
                Err(error) => self.error = Some(format!("无法粘贴截图：{error:#}")),
            },
            ClipboardData::Text(text) => match clipboard_text_topics(text) {
                Ok(Some(lines)) => self.paste_text_topics(lines),
                Ok(None) => self.paste_branch(),
                Err(error) => self.error = Some(format!("无法粘贴文字：{error:#}")),
            },
            ClipboardData::Empty => self.paste_branch(),
        }
    }
    fn preview_paste(&mut self) {
        let branch_current = self.clipboard.is_some()
            && clipboard_versions_match(self.branch_clipboard_version, clipboard_version());
        let preview = if branch_current {
            PastePreview::Branch
        } else {
            match clipboard_snapshot().map(|s| s.data) {
                Some(ClipboardData::Image(image)) => match clipboard_image_png(image) {
                    Ok(png) => PastePreview::Image(png),
                    Err(error) => PastePreview::Unavailable(error.to_string()),
                },
                Some(ClipboardData::Text(text)) => match clipboard_text_topics(text) {
                    Ok(Some(lines)) => PastePreview::Text(lines),
                    Ok(None) => PastePreview::Unavailable("剪贴板没有可粘贴的文字".into()),
                    Err(error) => PastePreview::Unavailable(error.to_string()),
                },
                _ => PastePreview::Unavailable("剪贴板没有可粘贴的内容".into()),
            }
        };
        self.paste_preview = Some(preview);
    }
    fn paste_branch(&mut self) {
        let Some(clip) = self.clipboard.clone() else {
            self.status = "剪贴板中没有分支".into();
            return;
        };

        let parent = self.selected.clone();
        let mut inserted = None;
        let local = clip.source_tab == self.tab_id;
        self.change(|d| {
            inserted = Some(if local && clip.cut {
                d.restore_cut_branches(&parent, &clip.source, &clip.ids)?
            } else if local {
                d.copy_within_document(&parent, &clip.source, &clip.ids)?
            } else {
                d.paste_branches(&parent, &clip.source, &clip.ids)?
            });
            Ok(())
        });
        if let Some(id) = inserted.filter(|id| self.doc.node(id).is_some()) {
            self.selected = id.clone();
            self.closed.remove(&parent);
            if clip.cut {
                self.clipboard = None;
                self.branch_clipboard_version = None;
            }
            self.rebuild();
            self.status = "分支已粘贴，包含的图片也已保留".into();
        }
    }
    fn paste_text_topics(&mut self, lines: Vec<String>) {
        let parent = self.selected.clone();
        let mut inserted = None;
        self.change(|doc| {
            inserted = Some(doc.paste_outline(&parent, &lines)?);
            Ok(())
        });
        if let Some(ids) = inserted.filter(|ids| !ids.is_empty()) {
            self.closed.remove(&parent);
            self.selected = ids[0].clone();
            self.rebuild();
            self.status = format!("已从剪贴板创建 {} 个子主题", ids.len());
        }
    }
    /// 截图贴成一条新分支，而不是撑大用户已经写好的那个主题。粘贴文字本来就会新建
    /// 子主题，两边保持一致后，一次 Ctrl+V 永远只多一条分支。
    ///
    /// 子主题留空标题（和 XMind 在画布上贴图的表现一致），按 F2 可命名；概要主题
    /// 挂不了 attached 子主题，退回「贴到选中主题」的老行为。
    fn paste_image_topic(&mut self, png: Vec<u8>) {
        let parent = self.selected.clone();
        let summary = self
            .doc
            .parent(&parent)
            .and_then(|id| self.doc.node(&id))
            .is_some_and(|node| {
                topics(node, "summary")
                    .iter()
                    .any(|t| t.attr("id") == Some(parent.as_str()))
            });
        if summary {
            let mut inserted = false;
            self.change(|doc| {
                doc.add_image(&parent, png)?;
                inserted = true;
                Ok(())
            });
            if inserted {
                self.status = "截图已粘贴到选中主题".into();
            }
            return;
        }
        let mut inserted = None;
        self.change(|doc| {
            let child = doc.add_children(&parent, &[String::new()])?;
            doc.add_images(&child[0], vec![ImageAsset::png(png)])?;
            inserted = Some(child[0].clone());
            Ok(())
        });
        if let Some(child) = inserted.filter(|id| self.doc.node(id).is_some()) {
            self.closed.remove(&parent);
            self.selected = child;
            self.rebuild();
            self.status = "已新建子主题并放入截图，F2 可命名".into();
        }
    }
    fn add_image_files(&mut self, target: String, paths: Vec<PathBuf>) {
        if paths.len() > MAX_IMAGE_BATCH_COUNT {
            self.error = Some(format!("一次最多可添加 {MAX_IMAGE_BATCH_COUNT} 张图片"));
            return;
        }
        let mut images = Vec::with_capacity(paths.len());
        let mut total_bytes = 0usize;
        for path in &paths {
            match image_file_asset(path) {
                Ok(asset) => {
                    let Some(next_total) = total_bytes.checked_add(asset.bytes.len()) else {
                        self.error = Some("图片总大小超出支持范围".into());
                        return;
                    };
                    if next_total > MAX_IMAGE_BATCH_BYTES {
                        self.error = Some("一次添加的图片总大小不能超过 128 MB".into());
                        return;
                    }
                    total_bytes = next_total;
                    images.push(asset);
                }
                Err(error) => {
                    self.error = Some(format!("添加图片失败：{error:#}"));
                    return;
                }
            }
        }
        let mut added = false;
        self.change(|doc| {
            doc.add_images(&target, images)?;
            added = true;
            Ok(())
        });
        if added {
            self.selected = target;
            self.rebuild();
            self.status = format!("已向主题添加 {} 张图片", paths.len());
        }
    }
    fn handle_dropped_files(&mut self, dropped: Vec<DroppedFile>) {
        let paths = dropped
            .into_iter()
            .filter_map(|file| file.path)
            .collect::<Vec<_>>();
        if let Some(path) = paths
            .iter()
            .find(|path| is_xmind_file(path) || is_outline_import_file(path))
            .cloned()
        {
            self.request(Action::Load(path));
            return;
        }
        let images = paths
            .iter()
            .filter(|path| is_supported_image_file(path))
            .cloned()
            .collect::<Vec<_>>();
        if images.is_empty() {
            if !paths.is_empty() {
                self.status = "支持拖入 .xmind、.md、.opml、PNG、JPG、GIF 或 BMP 文件".into();
            }
            return;
        }
        let Some(target) = self.drop_target.take() else {
            self.status = "请将图片拖到一个主题上".into();
            return;
        };
        self.add_image_files(target, images);
    }
    fn delete(&mut self) {
        if !self.doc.can_delete(&self.selected) {
            return;
        }
        let Some(id) = self.selection_roots() else {
            return;
        };
        if id.contains(&self.doc.root_id()) {
            self.status = "无法删除中心主题".into();
            return;
        }
        let count = id
            .iter()
            .filter_map(|k| self.doc.node(k))
            .map(topic_count)
            .sum::<usize>();
        if count >= 6 {
            self.delete_target = Some((id, count));
        } else {
            self.delete_branch(id, count);
        }
    }
    fn delete_branch(&mut self, id: Vec<String>, count: usize) {
        self.change(|d| id.iter().try_for_each(|key| d.delete(key)));
        if self.error.is_none() {
            self.status = format!("已删除 {count} 个主题，可按 Ctrl+Z 撤销");
        }
    }
    fn choose_images(&mut self) {
        if !self.can_add_images(&self.selected) {
            self.status = "请选择有效主题添加图片".into();
            return;
        }
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter("图片", &["png", "jpg", "jpeg", "gif", "bmp"])
            .pick_files()
        {
            self.add_image_files(self.selected.clone(), paths);
        }
    }
    fn toggle(&mut self, id: String) {
        if !self.closed.remove(&id) {
            self.closed.insert(id);
        }
        self.rebuild();
    }
    fn fold_all(&mut self, fold: bool) {
        let root = self
            .branch
            .as_ref()
            .and_then(|b| self.doc.node(&b.id))
            .unwrap_or(self.doc.root());
        if self.branch.is_some() {
            for row in Self::collect_outline_rows(root, &HashSet::new()) {
                self.closed.remove(&row.id);
            }
        } else {
            self.closed.clear();
        }
        if fold {
            self.closed.extend(
                topics(root, "attached")
                    .into_iter()
                    .chain(topics(root, "detached"))
                    .chain(topics(root, "summary"))
                    .filter_map(|e| e.attr("id").map(str::to_owned)),
            );
        }
        self.rebuild();
        self.fit = true;
    }
    fn move_order(&mut self, delta: isize) {
        let id = self.selected.clone();
        if self.branch.as_ref().is_some_and(|b| b.id == id) {
            return;
        }
        if let Some(parent) = self.doc.parent(&id) {
            for kind in ["attached", "detached"] {
                let kids = topics(self.doc.node(&parent).unwrap(), kind);
                if let Some(i) = kids.iter().position(|n| n.attr("id") == Some(&id)) {
                    let j = (i as isize + delta).clamp(0, kids.len() as isize - 1) as usize;
                    if i != j {
                        self.change(|d| d.move_node(&id, &parent, j));
                    }
                    break;
                }
            }
        }
    }
    fn change_level(&mut self, indent: bool) {
        let id = self.selected.clone();
        let Some(parent) = self.doc.parent(&id) else {
            return;
        };
        if self
            .branch
            .as_ref()
            .is_some_and(|b| b.id == id || (!indent && b.id == parent))
        {
            self.status = "请先退出专注模式，再调整分支外的层级".into();
            return;
        }
        let destination = if indent {
            let Some(node) = self.doc.node(&parent) else {
                return;
            };
            let kids = topics(node, "attached");
            let Some(index) = kids.iter().position(|n| n.attr("id") == Some(id.as_str())) else {
                return;
            };
            if index == 0 {
                return;
            }
            kids[index - 1].attr("id").map(str::to_owned)
        } else {
            self.doc.parent(&parent)
        };
        let Some(destination) = destination else {
            return;
        };
        let index = if indent {
            self.doc
                .node(&destination)
                .map(|n| topics(n, "attached").len())
                .unwrap_or(0)
        } else {
            self.doc
                .node(&destination)
                .and_then(|n| {
                    topics(n, "attached")
                        .iter()
                        .position(|child| child.attr("id") == Some(parent.as_str()))
                })
                .map(|i| i + 1)
                .unwrap_or(0)
        };
        self.change(|d| d.move_node(&id, &destination, index));
        if self.error.is_none() {
            self.closed.remove(&destination);
            self.selected = id;
            self.rebuild();
            self.status = if indent {
                "已降低主题层级"
            } else {
                "已提升主题层级"
            }
            .into();
        }
    }
    fn search_results(&self) -> Vec<(String, String)> {
        if self.search.is_empty() {
            return vec![];
        }
        let matcher = rust_xmind::document::CaseInsensitivePattern::new(&self.search);
        self.doc
            .snapshot()
            .topics
            .into_iter()
            .filter(|(_, t, _)| matcher.contains(t))
            .map(|(id, t, _)| (id, t))
            .collect()
    }
    fn replace_all(&mut self) {
        if self.search.is_empty() {
            return;
        }
        let search = self.search.clone();
        let replacement = self.replace_text.clone();
        let mut count = 0;
        self.change(|doc| {
            count = doc.replace_titles(&search, &replacement)?;
            Ok(())
        });
        if self.error.is_none() {
            self.status = if count == 0 {
                "没有可替换的匹配项".into()
            } else {
                format!("已替换 {count} 处标题文字")
            };
        }
    }
    fn locate(&mut self, id: String) {
        self.leave_branch();
        self.outline_mode = false;
        let mut cur = id.clone();
        while let Some(p) = self.doc.parent(&cur) {
            self.closed.remove(&p);
            cur = p;
        }
        self.selected = id.clone();
        self.rebuild();
        if self.selected != id && self.outline_rows.iter().any(|row| row.id == id) {
            self.outline_mode = true;
            self.selected = id.clone();
        }
        self.focus = Some(id);
    }
    fn clear_recovery(&mut self) {
        self.autosaved.clear();
        if let Some(lock) = self.recovery_lock.take() {
            remove_recovery(&self.recovery_dir, lock);
        }
        if let Some((path, lock)) = self.recovered_from.take() {
            remove_recovery(&path, lock);
        }
    }
    fn persist_session(&mut self, force: bool) {
        if !force && self.last_session_write.elapsed() < Duration::from_millis(800) {
            return;
        }
        self.last_session_write = Instant::now();
        if self.preview.is_some() {
            return;
        }
        let mut records = Vec::new();
        let mut active = None;
        let mut prior = None;
        // 当前副本没有保存路径时，保留上次会话中的活动文件。
        let previous_path = self
            .session_cache
            .lines()
            .nth(1)
            .and_then(hex_decode)
            .map(PathBuf::from);
        for i in 0..=self.tabs.len() {
            let (path, zoom, pan, closed, branch) = if i == self.active {
                (&self.path, self.zoom, self.pan, &self.closed, &self.branch)
            } else {
                let t = &self.tabs[i - usize::from(i > self.active)];
                (&t.path, t.zoom, t.pan, &t.closed, &t.branch)
            };
            if let Some(path) = path {
                if i == self.exit_origin.unwrap_or(self.active) {
                    active = Some(records.len());
                }
                if previous_path.as_ref() == Some(path) {
                    prior = Some(records.len());
                }
                let (zoom, pan) = branch.as_ref().map_or((zoom, pan), |b| (b.zoom, b.pan));
                let mut folded = closed.clone();
                if let Some(view) = branch {
                    if view.folded {
                        folded.insert(view.id.clone());
                    } else {
                        folded.remove(&view.id);
                    }
                }
                records.push(session_text(path, zoom, pan, &folded));
            }
        }
        let mut active = active
            .or(prior)
            .unwrap_or_else(|| records.len().saturating_sub(1));
        for saved in &self.unavailable {
            records.push(session_text(
                &saved.path,
                saved.zoom,
                saved.pan,
                &saved.closed,
            ));
        }
        let mut text = String::new();
        if !records.is_empty() {
            active = active.min(records.len() - 1);
            text = records.remove(active);
            text.push_str(&format!("{active}\n"));
            for record in records {
                text.push_str(&hex_encode(&record));
                text.push('\n');
            }
        }
        if !self.unavailable.is_empty() {
            text.push_str(&format!("pending:{}\n", self.unavailable.len()));
        }
        // 普通刷新不抢写其他窗口的记录。退出时以磁盘实际内容为准。
        if text == self.session_cache
            && (!force
                || std::fs::read(&self.session_file).is_ok_and(|bytes| bytes == text.as_bytes()))
        {
            return;
        }
        match rust_xmind::document::atomic_write(&self.session_file, text.as_bytes()) {
            Ok(()) => self.session_cache = text,
            Err(e) => self.status = format!("无法保存上次工作位置：{e}"),
        }
    }
    fn autosave(&mut self) {
        self.autosave_checked(false);
    }
    fn draft_document(&self) -> anyhow::Result<Option<Document>> {
        let Some((id, text)) = &self.editor else {
            return Ok(None);
        };
        if self.editing_note {
            if self.doc.has_rich_note(id) || self.doc.note(id) == *text {
                return Ok(None);
            }
        } else if self.doc.node(id).is_some_and(|e| title(e) == *text) {
            return Ok(None);
        }
        // 草稿只写入恢复副本，不改当前导图、撤销历史或原文件。
        let mut draft = self.doc.clone();
        if self.editing_note {
            draft.set_note(id, text.clone())?;
        } else {
            draft.rename(id, text.clone())?;
        }
        Ok(Some(draft))
    }
    fn autosave_checked(&mut self, force: bool) {
        if self.welcome {
            return;
        }
        if self.editor.is_some()
            && !force
            && self
                .last_draft
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        if self.editor.is_none() && !self.dirty() {
            if self.recovery_lock.is_some() || !self.autosaved.is_empty() {
                self.clear_recovery();
            }
            return;
        }
        if !force && self.last_change.elapsed() <= Duration::from_secs(2) {
            return;
        }
        let first_draft = self.last_draft.is_none();
        if self.editor.is_some() {
            self.last_draft = Some(Instant::now());
        }
        match self.draft_document() {
            Ok(draft) => self.write_snapshot(draft.as_ref(), force),
            Err(e) => {
                // 本轮编辑前的暂存可能早于最近一次完成的操作。
                // 后续输入无效时保留本轮最后一个可恢复的有效草稿。
                let protected = !first_draft
                    && !self.autosaved.is_empty()
                    && self.recovery_dir.join("autosave.xmind").is_file()
                    && self
                        .recovery_lock
                        .as_mut()
                        .is_some_and(|lock| lock.intact(&self.recovery_dir, force));
                if !protected && self.dirty() {
                    self.write_snapshot(None, force);
                }
                self.status = format!("编辑草稿无法暂存：{e:#}");
            }
        }
    }
    fn write_snapshot(&mut self, draft: Option<&Document>, force: bool) {
        let doc = draft.unwrap_or(&self.doc);
        let xml = doc.xml().bytes();
        if draft.is_none() && xml == self.saved {
            if self.recovery_lock.is_some() || !self.autosaved.is_empty() {
                self.clear_recovery();
            }
            return;
        }
        if self
            .recovery_lock
            .as_mut()
            .is_some_and(|l| !l.intact(&self.recovery_dir, force))
        {
            self.recovery_lock = None;
            self.autosaved.clear();
            if self.recovery_dir.join("autosave.xmind").exists() {
                self.recovery_dir = self.data_dir.join(format!(
                    "session-{}-{}",
                    std::process::id(),
                    rust_xmind::document::id()
                ));
            }
        }
        if xml == self.autosaved && self.recovery_dir.join("autosave.xmind").is_file() {
            return;
        }
        let result = (|| -> anyhow::Result<()> {
            std::fs::create_dir_all(&self.recovery_dir)?;
            if self.recovery_lock.is_none() {
                self.recovery_lock = Some(lock_recovery(&self.recovery_dir)?);
            }
            self.recovery_lock
                .as_mut()
                .context("暂存锁不可用")?
                .write(&self.recovery_dir, doc)
        })();
        match result {
            Ok(()) => {
                self.autosaved = xml;
                self.status = if draft.is_some() {
                    "编辑草稿已暂存，完成后可保存到文件"
                } else {
                    "已自动暂存 · Ctrl+S 保存到文件"
                }
                .into();
            }
            Err(e) => {
                self.autosaved.clear();
                self.status = format!("自动暂存失败：{e:#}，请及时手动保存");
                self.last_change = Instant::now();
            }
        }
    }
    fn shortcuts(&mut self, ctx: &Context) {
        if self.viewer.is_some()
            || self.global.is_some()
            || self.recover.is_some()
            || self.conflict
            || self.pending.is_some()
            || self.error.is_some()
            || self.delete_target.is_some()
            || self.paste_preview.is_some()
        {
            return;
        }
        let ctrl = ctx.input(|i| i.modifiers.command);
        let shift = ctx.input(|i| i.modifiers.shift);
        if ctrl && shift && self.editor.is_none() && ctx.input(|i| i.key_pressed(Key::F)) {
            self.global = Some(GlobalSearch::default());
            return;
        }
        if ctrl && ctx.input(|i| i.key_pressed(Key::S)) && !self.welcome {
            self.save(shift);
        }
        if self.editor.is_some() || ctx.wants_keyboard_input() {
            return;
        }
        if platform::MAC && ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Tab)) {
            self.switch_to((self.active + 1) % (self.tabs.len() + 1));
            return;
        }
        if ctrl {
            if !platform::MAC && ctx.input(|i| i.key_pressed(Key::Tab)) {
                self.switch_to((self.active + 1) % (self.tabs.len() + 1));
                return;
            }
            if !self.welcome && ctx.input(|i| i.key_pressed(Key::W)) {
                self.request(Action::CloseTab);
                return;
            }
            if !self.welcome && ctx.input(|i| i.key_pressed(Key::C)) {
                self.copy_branch(false);
            }
            if !self.welcome && ctx.input(|i| i.key_pressed(Key::X)) {
                self.copy_branch(true);
            }
            if !self.welcome && ctx.input(|i| i.key_pressed(Key::V)) {
                self.paste_clipboard();
            }
            if ctx.input(|i| i.key_pressed(Key::O)) {
                self.request(Action::Open)
            }
            if ctx.input(|i| i.key_pressed(Key::N)) {
                self.request(Action::New)
            }
            if ctx.input(|i| i.key_pressed(Key::Z)) {
                if shift {
                    self.redo()
                } else {
                    self.undo()
                }
            }
            if ctx.input(|i| i.key_pressed(Key::Y)) {
                self.redo()
            }
            if ctx.input(|i| i.key_pressed(Key::Num0)) {
                self.fit = true
            }
            if ctx.input(|i| i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals)) {
                self.zoom = (self.zoom * 1.15).min(3.)
            }
            if ctx.input(|i| i.key_pressed(Key::Minus)) {
                self.zoom = (self.zoom / 1.15).max(0.12)
            }
        } else if !self.welcome {
            if ctx.input(|i| {
                i.key_pressed(Key::F6) || (self.branch.is_some() && i.key_pressed(Key::Escape))
            }) {
                self.toggle_branch();
                return;
            }
            if ctx.input(|i| i.key_pressed(Key::F4)) {
                self.edit_note();
                return;
            }
            if ctx.input(|i| i.key_pressed(Key::Tab)) {
                self.add(false)
            }
            if ctx.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::F2)) {
                if ctx.input(|i| i.key_pressed(Key::F2)) {
                    self.start_edit()
                } else {
                    self.add(true)
                }
            }
            // egui-winit also forwards Shift+Delete as a plain Delete key press because we
            // keep key events alongside cut/copy/paste commands. Cutting via Shift+Delete is
            // not implemented, so ignore it instead of deleting the branch outright.
            if ctx.input(|i| {
                (i.key_pressed(Key::Delete) || (platform::MAC && i.key_pressed(Key::Backspace)))
                    && !i.modifiers.shift
            }) {
                self.delete()
            }
            if ctx.input(|i| i.key_pressed(Key::Space)) {
                self.fold_selection()
            }
            if ctx.input(|i| i.modifiers.alt && i.key_pressed(Key::ArrowUp)) {
                self.move_order(-1)
            }
            if ctx.input(|i| i.modifiers.alt && i.key_pressed(Key::ArrowDown)) {
                self.move_order(1)
            }
        }
    }
    fn modal(&self) -> bool {
        self.editor.is_some()
            || self.viewer.is_some()
            || self.global.is_some()
            || self.conflict
            || self.delete_target.is_some()
            || self.paste_preview.is_some()
            || self.pending.is_some()
            || self.error.is_some()
            || self.recover.is_some()
    }
    fn header(&mut self, ctx: &Context) {
        TopBottomPanel::top("header")
            .exact_height(76.)
            .frame(
                Frame::none()
                    .fill(Color32::WHITE)
                    .inner_margin(Margin::symmetric(24., 14.)),
            )
            .show(ctx, |ui| {
                ui.set_enabled(!self.modal());
                let current_bytes = self.doc.xml().bytes();
                let dirty = !self.welcome && current_bytes != self.saved;
                let autosaved = dirty && current_bytes == self.autosaved;
                ui.horizontal_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(38., 38.), Sense::hover());
                    ui.painter().rect_filled(r, 11., ACCENT);
                    let c = r.center();
                    ui.painter()
                        .circle_filled(c + vec2(-7., 0.), 3., Color32::WHITE);
                    for y in [-9., 9.] {
                        ui.painter().line_segment(
                            [c + vec2(-4., 0.), c + vec2(7., y)],
                            Stroke::new(1.7, Color32::WHITE),
                        );
                        ui.painter()
                            .circle_filled(c + vec2(9., y), 3., Color32::WHITE);
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new("RustXmind").size(19.).strong());
                        ui.label(
                            RichText::new("给每一个想法，留一点空间")
                                .size(11.)
                                .color(MUTED),
                        );
                    });
                    ui.add_space(22.);
                    if !self.welcome {
                        ui.separator();
                        ui.vertical(|ui| {
                            let name = self
                                .path
                                .as_ref()
                                .and_then(|p| p.file_stem())
                                .and_then(|s| s.to_str())
                                .unwrap_or("未命名导图");
                            ui.label(
                                RichText::new(format!(
                                    "{}{}",
                                    name,
                                    if dirty { "  ·" } else { "" }
                                ))
                                .strong(),
                            );
                            ui.label(
                                RichText::new(
                                    if self.editor.as_ref().is_some_and(|(id, text)| {
                                        if self.editing_note {
                                            self.doc.note(id) != *text
                                        } else {
                                            self.doc.node(id).is_some_and(|n| title(n) != *text)
                                        }
                                    }) {
                                        "编辑中 · 尚未保存到文件"
                                    } else if dirty {
                                        if autosaved {
                                            "已自动暂存 · 尚未保存到文件"
                                        } else {
                                            "尚未保存到文件"
                                        }
                                    } else {
                                        "已保存到本地文件"
                                    },
                                )
                                .size(11.)
                                .color(MUTED),
                            );
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                Button::new(RichText::new("保存导图").color(Color32::WHITE))
                                    .fill(ACCENT)
                                    .min_size(vec2(96., 36.)),
                            )
                            .on_hover_text(shortcut("Ctrl+S"))
                            .clicked()
                            && !self.welcome
                        {
                            self.save(false);
                        }
                        ui.add_enabled_ui(!self.welcome, |ui| {
                            ui.menu_button("导出", |ui| {
                                for (label, ext) in [
                                    ("PNG 整图 · 无水印", "png"),
                                    ("Markdown 大纲", "md"),
                                    ("FreeMind 文件", "mm"),
                                ] {
                                    if ui.button(label).clicked() {
                                        ui.close_menu();
                                        self.export(ext)
                                    }
                                }
                                if ui.button("另存为 XMind…").clicked() {
                                    ui.close_menu();
                                    self.save(true);
                                }
                            });
                        });
                        if ui
                            .button("打开文件")
                            .on_hover_text(shortcut("Ctrl+O"))
                            .clicked()
                        {
                            self.request(Action::Open)
                        }
                    });
                });
            });
    }
    fn sidebar(&mut self, ctx: &Context) {
        SidePanel::left("library")
            .resizable(false)
            .exact_width(222.)
            .frame(
                Frame::none()
                    .fill(Color32::from_rgb(252, 252, 254))
                    .inner_margin(18.),
            )
            .show(ctx, |ui| {
                ui.set_enabled(!self.modal());
                ui.add_space(10.);
                if ui
                    .add_sized(
                        [186., 38.],
                        Button::new("＋   新建导图").fill(Color32::from_rgb(235, 238, 254)),
                    )
                    .clicked()
                {
                    self.request(Action::New)
                }
                ui.add_space(22.);
                ui.label(
                    RichText::new("我的本地导图")
                        .size(12.)
                        .color(MUTED)
                        .strong(),
                );
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.library_filter)
                            .hint_text("筛选导图名称…")
                            .desired_width(118.),
                    );
                    if ui
                        .small_button("＋ 文件夹")
                        .on_hover_text("将其他位置的文件夹加入本地导图列表")
                        .clicked()
                    {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            self.add_library_root(folder);
                        }
                    }
                });
                if !self.library_roots.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for folder in self.library_roots.clone() {
                            let label = folder
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| folder.to_string_lossy().into_owned());
                            if ui
                                .small_button(format!("文件夹：{label} ×"))
                                .on_hover_text(format!("从列表移除：{}", folder.display()))
                                .clicked()
                            {
                                self.remove_library_root(&folder);
                                break;
                            }
                        }
                    });
                }
                let files = self.files.clone();
                let recent_paths = self.recent_files.clone();
                ScrollArea::vertical().max_height(285.).show(ui, |ui| {
                    let filter = self.library_filter.to_lowercase();
                    let matches_filter = |path: &PathBuf| {
                        filter.is_empty()
                            || path.file_name().is_some_and(|name| {
                                name.to_string_lossy()
                                    .to_lowercase()
                                    .contains(filter.as_str())
                            })
                    };
                    let recent = self
                        .recent_files
                        .iter()
                        .filter(|path| files.contains(path) && matches_filter(path))
                        .cloned()
                        .collect::<Vec<_>>();
                    if !recent.is_empty() {
                        ui.label(RichText::new("最近打开").size(11.).color(MUTED));
                        for p in &recent {
                            let selected = self.path.as_ref() == Some(p);
                            let name = p.file_stem().unwrap_or_default().to_string_lossy();
                            let response = ui.add_sized(
                                [186., 32.],
                                SelectableLabel::new(selected, format!("◷   {name}")),
                            );
                            if response.on_hover_text(p.display().to_string()).clicked() {
                                self.request(Action::Load(p.clone()));
                            }
                        }
                    }
                    ui.label(RichText::new("已找到的导图").size(11.).color(MUTED));
                    if self.library_scanner.scanning {
                        ui.label(RichText::new("正在查找导图…").size(11.).color(MUTED));
                    }
                    for p in files
                        .into_iter()
                        .filter(|path| !recent_paths.contains(path) && matches_filter(path))
                    {
                        let selected = self.path.as_ref() == Some(&p);
                        let name = p.file_stem().unwrap_or_default().to_string_lossy();
                        let r = ui.add_sized(
                            [186., 32.],
                            SelectableLabel::new(selected, format!("◇   {name}")),
                        );
                        if r.on_hover_text(p.display().to_string()).clicked() {
                            self.request(Action::Load(p));
                        }
                    }
                    if !self.library_scanner.scanning
                        && recent.is_empty()
                        && self.files.iter().all(|path| !matches_filter(path))
                    {
                        ui.label(
                            RichText::new("没有匹配的文件。可打开导图，\n或添加存放导图的文件夹。")
                                .size(12.)
                                .color(MUTED),
                        );
                    }
                });
                ui.add_space(22.);
                ui.separator();
                ui.add_space(10.);
                ui.label(RichText::new("查找主题").size(12.).color(MUTED).strong());
                let response = ui.add(
                    TextEdit::singleline(&mut self.search)
                        .hint_text("输入关键词…")
                        .desired_width(186.),
                );
                if ctx.input(|i| i.modifiers.command && !i.modifiers.shift && i.key_pressed(Key::F))
                {
                    response.request_focus();
                }
                if ui
                    .small_button(if self.show_replace {
                        "隐藏替换"
                    } else {
                        "替换…"
                    })
                    .clicked()
                {
                    self.show_replace = !self.show_replace;
                }
                if self.show_replace {
                    ui.add(
                        TextEdit::singleline(&mut self.replace_text)
                            .hint_text("替换为…")
                            .desired_width(186.),
                    );
                    ui.add_enabled_ui(!self.search.is_empty(), |ui| {
                        if ui.button("替换全部").clicked() {
                            self.replace_all();
                        }
                    });
                    ui.label(
                        RichText::new("不区分大小写，仅查找主题标题")
                            .size(10.)
                            .color(MUTED),
                    );
                }
                let results = self.search_results();
                if !self.search.is_empty() {
                    ui.label(
                        RichText::new(format!("{} 个匹配", results.len()))
                            .size(12.)
                            .color(MUTED),
                    );
                    if response.lost_focus()
                        && ctx.input(|i| i.key_pressed(Key::Enter))
                        && !results.is_empty()
                    {
                        let id = results[self.search_index % results.len()].0.clone();
                        self.search_index += 1;
                        self.locate(id);
                    }
                    ScrollArea::vertical()
                        .id_source("results")
                        .max_height(210.)
                        .show(ui, |ui| {
                            for (id, t) in results {
                                if ui
                                    .selectable_label(self.selected == id, t.replace('\n', " "))
                                    .clicked()
                                {
                                    self.locate(id)
                                }
                            }
                        });
                }
                ui.with_layout(egui::Layout::bottom_up(Align::LEFT), |ui| {
                    if ui.button("?   快捷键与帮助").clicked() {
                        self.help = true
                    }
                    ui.label(
                        RichText::new("●  纯本地 · 离线可用")
                            .size(12.)
                            .color(Color32::from_rgb(67, 153, 131)),
                    );
                    ui.add_space(12.);
                });
            });
    }
    fn toolbar(&mut self, ctx: &Context) {
        if self.welcome {
            return;
        }
        TopBottomPanel::top("tools")
            .exact_height(56.)
            .frame(
                Frame::none()
                    .fill(Color32::WHITE)
                    .inner_margin(Margin::symmetric(22., 8.)),
            )
            .show(ctx, |ui| {
                ui.set_enabled(!self.modal());
                ui.horizontal_centered(|ui| {
                    if ui
                        .add_enabled(!self.undo.is_empty(), Button::new("撤销"))
                        .on_hover_text(shortcut("撤销 Ctrl+Z"))
                        .clicked()
                    {
                        self.undo()
                    }
                    if ui
                        .add_enabled(!self.redo.is_empty(), Button::new("重做"))
                        .on_hover_text(shortcut("重做 Ctrl+Y"))
                        .clicked()
                    {
                        self.redo()
                    }
                    ui.separator();
                    if ui.button("＋ 子主题").on_hover_text("Tab").clicked() {
                        self.add(false)
                    }
                    if ui.button("＋ 同级主题").on_hover_text("Enter").clicked() {
                        self.add(true)
                    }
                    if ui.button("编辑").on_hover_text("双击 / F2").clicked() {
                        self.start_edit()
                    }
                    if ui
                        .button("粘贴")
                        .on_hover_text("粘贴分支、文字或截图；文字会新建子主题，完成后可撤销")
                        .clicked()
                    {
                        self.preview_paste();
                    }
                    if ui.button("添加图片…").clicked() {
                        self.choose_images();
                    }
                    ui.separator();
                    if ui.selectable_label(!self.outline_mode, "画布").clicked() {
                        self.outline_mode = false;
                        self.rebuild();
                    }
                    if ui.selectable_label(self.outline_mode, "大纲").clicked() {
                        self.outline_mode = true;
                    }
                    ui.menu_button("更多", |ui| {
                        if ui.button(shortcut("复制整条分支    Ctrl+C")).clicked() {
                            self.copy_branch(false);
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(
                                self.doc.can_delete(&self.selected),
                                Button::new(shortcut("剪切整条分支    Ctrl+X")),
                            )
                            .clicked()
                        {
                            self.copy_branch(true);
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(
                                self.clipboard.is_some(),
                                Button::new(shortcut("粘贴为子主题    Ctrl+V")),
                            )
                            .clicked()
                        {
                            self.paste_branch();
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("上移主题    Alt+↑").clicked() {
                            self.move_order(-1);
                            ui.close_menu()
                        }
                        if ui.button("下移主题    Alt+↓").clicked() {
                            self.move_order(1);
                            ui.close_menu()
                        }
                        ui.separator();
                        if ui.button("删除主题与子树    Delete").clicked() {
                            self.delete();
                            ui.close_menu()
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .button("适应窗口")
                            .on_hover_text(shortcut("Ctrl+0"))
                            .clicked()
                        {
                            self.fit = true
                        }
                        if ui
                            .button("＋")
                            .on_hover_text(shortcut("放大 · Ctrl+滚轮"))
                            .clicked()
                        {
                            self.zoom = (self.zoom * 1.15).min(3.)
                        }
                        ui.label(
                            RichText::new(format!("{:.0}%", self.zoom * 100.))
                                .size(12.)
                                .color(MUTED),
                        );
                        if ui
                            .button("－")
                            .on_hover_text(shortcut("缩小 · Ctrl+滚轮"))
                            .clicked()
                        {
                            self.zoom = (self.zoom / 1.15).max(0.12)
                        }
                        ui.menu_button("分支", |ui| {
                            if ui.button("折叠全部分支").clicked() {
                                self.fold_all(true);
                                ui.close_menu()
                            }
                            if ui.button("展开全部分支").clicked() {
                                self.fold_all(false);
                                ui.close_menu()
                            }
                        });
                    });
                });
            });
    }
    fn welcome(&mut self, ui: &mut Ui) {
        ui.add_space((ui.available_height() * 0.12).max(24.));
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("YOUR IDEAS, CONNECTED")
                    .size(12.)
                    .color(ACCENT)
                    .extra_letter_spacing(2.),
            );
            ui.add_space(15.);
            ui.label(
                RichText::new("从一个想法，长成一片森林。")
                    .size(31.)
                    .strong(),
            );
            ui.add_space(12.);
            ui.label(
                RichText::new("打开 XMind、Markdown 或 OPML 文件，让思路重新连接。")
                    .size(15.)
                    .color(MUTED),
            );
            ui.add_space(25.);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 360.) / 2.);
                if ui
                    .add_sized(
                        [174., 44.],
                        Button::new(RichText::new("打开本地导图").color(Color32::WHITE))
                            .fill(ACCENT),
                    )
                    .clicked()
                {
                    self.request(Action::Open)
                }
                if ui
                    .add_sized([174., 44.], Button::new("新建空白导图"))
                    .clicked()
                {
                    self.request(Action::New)
                }
            });
            ui.add_space(28.);
            let (r, _) = ui.allocate_exact_size(vec2(660., 210.), Sense::hover());
            let p = ui.painter();
            let root = Rect::from_center_size(r.min + vec2(135., 105.), vec2(168., 64.));
            p.rect_filled(root, 14., INK);
            p.text(
                root.center(),
                Align2::CENTER_CENTER,
                "一个新的想法",
                FontId::proportional(18.),
                Color32::WHITE,
            );
            for (i, (s, y)) in [("收集灵感", 35.), ("梳理思路", 105.), ("付诸行动", 175.)]
                .iter()
                .enumerate()
            {
                let b = Rect::from_center_size(r.min + vec2(420., *y), vec2(158., 48.));
                let c = Color32::from_rgb(COLORS[i][0], COLORS[i][1], COLORS[i][2]);
                p.add(CubicBezierShape::from_points_stroke(
                    [
                        root.right_center(),
                        root.right_center() + vec2(65., 0.),
                        b.left_center() - vec2(65., 0.),
                        b.left_center(),
                    ],
                    false,
                    Color32::TRANSPARENT,
                    Stroke::new(2., c),
                ));
                p.rect(
                    b,
                    10.,
                    Color32::WHITE,
                    Stroke::new(1., Color32::from_gray(224)),
                );
                p.circle_filled(b.left_center() + vec2(20., 0.), 4., c);
                p.text(
                    b.center() + vec2(5., 0.),
                    Align2::CENTER_CENTER,
                    s,
                    FontId::proportional(16.),
                    INK,
                );
            }
            ui.add_space(14.);
            if ui.link("先体验一下示例导图 →").clicked() {
                self.request(Action::Demo)
            }
            ui.add_space(26.);
            ui.label(
                RichText::new("无需账号     /     不上传数据     /     导出无水印")
                    .size(12.)
                    .color(MUTED),
            );
        });
    }
    fn outline(&mut self, ui: &mut Ui) {
        ui.set_enabled(!self.modal());
        let total_rows = self.outline_rows.len();
        ui.horizontal(|ui| {
            ui.label(RichText::new("主题大纲").size(18.).strong());
            ui.label(
                RichText::new(format!("{total_rows} 个可见主题"))
                    .size(12.)
                    .color(MUTED),
            );
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.set_enabled(!self.modal());
            if ui.button("上移").clicked() {
                self.move_order(-1);
            }
            if ui.button("下移").clicked() {
                self.move_order(1);
            }
            if ui.button("降低层级").clicked() {
                self.change_level(true);
            }
            if ui.button("提升层级").clicked() {
                self.change_level(false);
            }
        });
        ui.separator();
        let mut toggle_id = None;
        let mut selected_id = None;
        let mut edit_id = None;
        let row_height = ui.spacing().interact_size.y + 6.;
        let mut scroll = ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(index) = self
            .focus
            .take()
            .and_then(|id| self.outline_rows.iter().position(|r| r.id == id))
        {
            scroll = scroll
                .vertical_scroll_offset(index as f32 * (row_height + ui.spacing().item_spacing.y));
        }
        scroll.show_rows(ui, row_height, total_rows, |ui, row_range| {
            for row in &self.outline_rows[row_range] {
                ui.horizontal(|ui| {
                    let available_width = ui.available_width();
                    let indent = (row.depth as f32 * 18.).min((available_width - 64.).max(0.));
                    ui.add_space(indent);
                    if row.child_count > 0 {
                        if ui
                            .small_button(if row.closed { "▸" } else { "▾" })
                            .on_hover_text(if row.closed {
                                "展开分支"
                            } else {
                                "折叠分支"
                            })
                            .clicked()
                        {
                            toggle_id = Some(row.id.clone());
                        }
                    } else {
                        ui.add_space(22.);
                    }
                    let label_width = ui.available_width().max(0.);
                    let max_chars = (label_width / 18.).floor().max(1.) as usize;
                    let mut display_title = row.title.replace('\n', " ↵ ");
                    if display_title.chars().count() > max_chars {
                        display_title = display_title.chars().take(max_chars - 1).collect();
                        display_title.push('…');
                    }
                    let response = ui
                        .add_sized(
                            [label_width, row_height],
                            SelectableLabel::new(
                                self.selected == row.id || self.extra.contains(&row.id),
                                display_title,
                            ),
                        )
                        .on_hover_text(&row.title);
                    if response.clicked() {
                        selected_id = Some(row.id.clone());
                    }
                    if response.double_clicked() {
                        edit_id = Some(row.id.clone());
                    }
                });
            }
        });
        if let Some(id) = toggle_id {
            self.toggle(id);
        }
        if let Some(id) = selected_id {
            self.select_topic(id, ui.input(|i| i.modifiers));
        }
        if let Some(id) = edit_id {
            self.selected = id;
            self.start_edit();
        }
    }
    fn canvas(&mut self, ui: &mut Ui) {
        let viewport = ui.max_rect();
        let response = ui.allocate_rect(viewport, Sense::click_and_drag());
        let painter = ui.painter_at(viewport);
        if self.fit {
            self.zoom = ((viewport.width() - 100.) / self.layout.bounds.w)
                .min((viewport.height() - 100.) / self.layout.bounds.h)
                .clamp(0.12, 1.);
            self.pan = viewport.size() / 2.
                - vec2(
                    self.layout.bounds.x + self.layout.bounds.w / 2.,
                    self.layout.bounds.y + self.layout.bounds.h / 2.,
                ) * self.zoom;
            self.fit = false;
        }
        if let Some(id) = self.focus.take() {
            if let Some(n) = self.layout.nodes.iter().find(|n| n.id == id) {
                self.zoom = self.zoom.max(0.8);
                self.pan =
                    viewport.size() / 2. - vec2(n.rect.x + n.rect.w / 2., n.rect.cy()) * self.zoom;
            }
        }
        let blocked = self.modal();
        if !blocked {
            // egui/winit reports Ctrl+wheel as Event::Zoom, not as raw_scroll_delta.
            // Node widgets overlap this full-canvas response, so use the pointer position
            // to keep wheel zoom working when the cursor is directly over a topic.
            let (scroll, event_zoom, pointer) =
                ui.input(|i| (i.raw_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
            let factor = if (event_zoom - 1.).abs() > f32::EPSILON {
                event_zoom
            } else if platform::MAC {
                1.
            } else {
                (scroll.y * 0.002).exp()
            };
            if let Some(pos) = pointer.filter(|p| viewport.contains(*p)) {
                if platform::MAC {
                    self.pan += scroll;
                }
                if (factor - 1.).abs() > f32::EPSILON {
                    let old = self.zoom;
                    self.zoom = (self.zoom * factor).clamp(0.12, 3.);
                    let anchor = pos - viewport.min;
                    self.pan = anchor - (anchor - self.pan) * (self.zoom / old);
                }
            }
            if response.dragged() && self.drag.is_none() {
                self.pan += ui.input(|i| i.pointer.delta());
            }
        }
        let zoom = self.zoom;
        let pan = self.pan;
        let map = |b: Box2| {
            Rect::from_min_size(
                viewport.min + pan + vec2(b.x, b.y) * zoom,
                vec2(b.w, b.h) * zoom,
            )
        };
        let file_drag_active = ui.input(|i| {
            i.raw
                .hovered_files
                .iter()
                .any(|file| file.path.as_deref().is_some_and(is_supported_image_file))
                || i.raw
                    .dropped_files
                    .iter()
                    .any(|file| file.path.as_deref().is_some_and(is_supported_image_file))
        });
        let drop_target = if file_drag_active {
            // While a drag from Explorer is in flight Windows does not always report a
            // pointer position, so fall back to the node highlighted on the previous frame
            // instead of losing the target at drop time.
            ui.input(|i| i.pointer.hover_pos())
                .and_then(|pos| {
                    self.layout
                        .nodes
                        .iter()
                        .rev()
                        .find(|node| map(node.rect).contains(pos))
                        .map(|node| node.id.clone())
                })
                .or_else(|| self.drop_target.clone())
        } else {
            None
        };
        self.drop_target = drop_target.clone();
        let point = |p: (f32, f32)| viewport.min + pan + vec2(p.0, p.1) * zoom;
        let step = 24. * zoom.max(0.6);
        let ox = (pan.x % step + step) % step;
        let oy = (pan.y % step + step) % step;
        for i in 0..(viewport.width() / step) as usize + 1 {
            for j in 0..(viewport.height() / step) as usize + 1 {
                painter.circle_filled(
                    viewport.min + vec2(ox + i as f32 * step, oy + j as f32 * step),
                    0.8,
                    Color32::from_rgb(220, 224, 234),
                );
            }
        }
        for d in &self.layout.decorations {
            let r = map(d.rect);
            let rgb = COLORS[d.branch];
            let c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            if d.summary {
                let x = r.right() + 20. * zoom;
                painter.line_segment(
                    [pos2(x - 9. * zoom, r.top()), pos2(x, r.top())],
                    Stroke::new(1.4, c),
                );
                painter.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], Stroke::new(1.4, c));
                painter.line_segment(
                    [pos2(x, r.bottom()), pos2(x - 9. * zoom, r.bottom())],
                    Stroke::new(1.4, c),
                );
            } else {
                painter.rect(
                    r,
                    12. * zoom,
                    Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], 12),
                    Stroke::new(1.2, c.gamma_multiply(0.5)),
                );
                if !d.label.is_empty() {
                    painter.text(
                        r.left_top() - vec2(0., 4.),
                        Align2::LEFT_BOTTOM,
                        &d.label,
                        FontId::proportional(13. * zoom),
                        c,
                    );
                }
            }
        }
        for edge in &self.layout.edges {
            let a = point(edge.from);
            let b = point(edge.to);
            let rgb = COLORS[edge.branch];
            let c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            painter.add(CubicBezierShape::from_points_stroke(
                [
                    a,
                    pos2((a.x + b.x) / 2., a.y),
                    pos2((a.x + b.x) / 2., b.y),
                    b,
                ],
                false,
                Color32::TRANSPARENT,
                Stroke::new((1.8 * zoom).max(1.), c.gamma_multiply(0.7)),
            ));
        }
        let nodes = self.layout.nodes.clone();
        let mut edit = false;
        let mut toggle = None;
        let mut target = None;
        let pointer = ui.input(|i| i.pointer.interact_pos());
        for n in &nodes {
            let r = map(n.rect);
            if !r.intersects(viewport) {
                continue;
            }
            let selected = n.id == self.selected || self.extra.contains(&n.id);
            let matched = !self.search.is_empty()
                && self
                    .doc
                    .node(&n.id)
                    .map(|e| {
                        title(e)
                            .to_lowercase()
                            .contains(&self.search.to_lowercase())
                    })
                    .unwrap_or(false);
            let rgb = COLORS[n.branch];
            let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            if selected {
                painter.rect(
                    r.expand(4.),
                    14. * zoom,
                    Color32::TRANSPARENT,
                    Stroke::new(2., ACCENT.gamma_multiply(0.65)),
                );
            }
            painter.rect_filled(
                r.translate(vec2(0., 3. * zoom)),
                12. * zoom,
                Color32::from_rgba_unmultiplied(36, 46, 86, 9),
            );
            let fill = if n.depth == 0 {
                INK
            } else if matched {
                Color32::from_rgb(255, 246, 209)
            } else if n.summary {
                Color32::from_rgb(245, 241, 252)
            } else {
                Color32::WHITE
            };
            painter.rect(
                r,
                12. * zoom,
                fill,
                Stroke::new(
                    if selected || drop_target.as_deref() == Some(n.id.as_str()) {
                        2.
                    } else {
                        1.
                    },
                    if drop_target.as_deref() == Some(n.id.as_str()) {
                        Color32::from_rgb(49, 164, 125)
                    } else if selected {
                        ACCENT
                    } else {
                        Color32::from_rgb(220, 225, 235)
                    },
                ),
            );
            if n.depth > 0 {
                painter.rect_filled(
                    Rect::from_min_size(
                        r.min + vec2(1., 12.) * zoom,
                        vec2(3. * zoom, (r.height() - 24. * zoom).max(1.)),
                    ),
                    2.,
                    color,
                );
            }
            for (i, line) in n.lines.iter().enumerate() {
                painter.text(
                    r.min + vec2(16., 12. + i as f32 * n.font_size * 1.45) * zoom,
                    Align2::LEFT_TOP,
                    line.replace('\t', "    "),
                    FontId::proportional(n.font_size * zoom),
                    if n.depth == 0 { Color32::WHITE } else { INK },
                );
            }
            for (path, b, preview) in &n.images {
                if *preview == layout::ImagePreview::Ready {
                    // 解码在后台线程做，这里只是投递任务，不会卡住当前帧。
                    self.ensure_image_texture(ui.ctx(), path);
                }
                if let Some(tex) = self.images.get(path) {
                    painter.image(
                        tex.id(),
                        map(*b),
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                } else {
                    let rect = map(*b);
                    let (label, color) = match preview {
                        layout::ImagePreview::TooLarge => {
                            ("图片过大，未预览", Color32::from_rgb(238, 240, 248))
                        }
                        layout::ImagePreview::Unsupported => {
                            ("图片无法预览", Color32::from_rgb(244, 239, 239))
                        }
                        // Ready 但纹理还没回来（后台解码中）：先给个安静的占位，
                        // 不要写“无法预览”误导用户。
                        layout::ImagePreview::Ready => ("", Color32::from_rgb(242, 244, 250)),
                    };
                    painter.rect_filled(rect, 5. * zoom, color);
                    painter.rect_stroke(
                        rect,
                        5. * zoom,
                        Stroke::new(1., Color32::from_rgb(190, 195, 207)),
                    );
                    if !label.is_empty() {
                        painter.text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            label,
                            FontId::proportional((11. * zoom).max(8.)),
                            MUTED,
                        );
                    }
                }
            }
            if !blocked {
                let response = ui.interact(r, Id::new(("node", &n.id)), Sense::click_and_drag());
                if response.clicked() {
                    self.select_topic(n.id.clone(), ui.input(|i| i.modifiers));
                }
                if response.double_clicked() {
                    self.selected = n.id.clone();
                    if let Some((path, _, _)) = n.images.iter().find(|(_, b, preview)| {
                        *preview == layout::ImagePreview::Ready
                            && pointer.is_some_and(|pos| map(*b).contains(pos))
                    }) {
                        self.viewer = Some(Viewer::new(
                            self.doc.entries_shared(),
                            path.clone(),
                            ui.ctx(),
                        ));
                    } else {
                        edit = true;
                    }
                }
                if response.drag_started() && self.branch.as_ref().is_none_or(|b| b.id != n.id) {
                    self.drag = Some(n.id.clone());
                    self.extra.clear();
                    self.selected = n.id.clone();
                }
                response.context_menu(|ui| {
                    if self.extra.remove(&n.id) {
                        self.extra.insert(self.selected.clone());
                    } else if self.selected != n.id {
                        self.extra.clear();
                    }
                    self.selected = n.id.clone();
                    if ui.button("主题备注    F4").clicked() {
                        self.edit_note();
                        ui.close_menu();
                    }
                    if ui.button("分支聚焦 / 返回    F6").clicked() {
                        self.toggle_branch();
                        ui.close_menu();
                    }
                    if ui.button("编辑主题    F2").clicked() {
                        edit = true;
                        ui.close_menu()
                    }
                    if ui.button("添加子主题    Tab").clicked() {
                        self.add(false);
                        ui.close_menu()
                    }
                    if ui.button("添加同级主题    Enter").clicked() {
                        self.add(true);
                        ui.close_menu()
                    }
                    ui.separator();
                    if ui.button(shortcut("复制整条分支    Ctrl+C")).clicked() {
                        self.copy_branch(false);
                        ui.close_menu()
                    }
                    let can_cut = self.doc.can_delete(&self.selected);
                    if ui
                        .add_enabled(can_cut, Button::new(shortcut("剪切整条分支    Ctrl+X")))
                        .clicked()
                    {
                        self.copy_branch(true);
                        ui.close_menu()
                    }
                    if ui
                        .add_enabled(
                            self.clipboard.is_some(),
                            Button::new(shortcut("粘贴为子主题    Ctrl+V")),
                        )
                        .clicked()
                    {
                        self.paste_branch();
                        ui.close_menu()
                    }
                    ui.separator();
                    if ui.button("折叠 / 展开").clicked() {
                        toggle = Some(n.id.clone());
                        ui.close_menu()
                    }
                    let can_delete = self.doc.can_delete(&self.selected);
                    if ui
                        .add_enabled(can_delete, Button::new("删除主题与子树    Delete"))
                        .clicked()
                    {
                        self.delete();
                        ui.close_menu()
                    }
                });
                if let (Some(drag), Some(pos)) = (&self.drag, pointer) {
                    if *drag != n.id && r.contains(pos) {
                        let mode = if self.branch.as_ref().is_some_and(|b| b.id == n.id) {
                            // 聚焦根主题没有可见的同级位置。
                            0
                        } else if pos.y < r.top() + r.height() * 0.25 {
                            -1
                        } else if pos.y > r.bottom() - r.height() * 0.25 {
                            1
                        } else {
                            0
                        };
                        target = Some((n.id.clone(), mode));
                        if mode == 0 {
                            painter.rect_stroke(r.expand(6.), 14., Stroke::new(2., ACCENT));
                        } else {
                            let y = if mode < 0 {
                                r.top() - 6.
                            } else {
                                r.bottom() + 6.
                            };
                            painter.line_segment(
                                [pos2(r.left(), y), pos2(r.right(), y)],
                                Stroke::new(3., ACCENT),
                            );
                        }
                    }
                }
            }
            if n.child_count > 0 {
                let c = pos2(r.right() + 13. * zoom, r.center().y);
                let cr = Rect::from_center_size(c, vec2(20., 20.) * zoom.max(0.6));
                painter.circle_filled(c, 9. * zoom.max(0.6), Color32::WHITE);
                painter.circle_stroke(c, 9. * zoom.max(0.6), Stroke::new(1., color));
                painter.text(
                    c,
                    Align2::CENTER_CENTER,
                    if self.closed.contains(&n.id) {
                        "+"
                    } else {
                        "−"
                    },
                    FontId::proportional(12. * zoom.max(0.7)),
                    color,
                );
                if !blocked
                    && ui
                        .interact(cr, Id::new(("fold", &n.id)), Sense::click())
                        .clicked()
                {
                    toggle = Some(n.id.clone());
                }
            }
        }
        if let Some(id) = toggle {
            self.toggle(id)
        }
        if edit {
            self.start_edit()
        }
        if blocked {
            self.drag = None;
        } else if let Some(drag) = self.drag.clone() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            if let Some(pos) = pointer {
                painter.text(
                    pos + vec2(18., 18.),
                    Align2::LEFT_TOP,
                    "放在中央：设为子主题\n放在上 / 下边缘：调整顺序",
                    FontId::proportional(12.),
                    MUTED,
                );
            }
            if ui.input(|i| i.pointer.any_released()) {
                if let Some((id, mode)) = target {
                    if mode == 0 {
                        self.change(|d| d.move_node(&drag, &id, usize::MAX));
                        if self.error.is_none() {
                            self.closed.remove(&id);
                            self.selected = drag;
                            self.rebuild();
                        }
                    } else if let Some(parent) = self.doc.parent(&id) {
                        let siblings = self.doc.node(&parent).unwrap();
                        let kind = if topics(siblings, "detached")
                            .iter()
                            .any(|n| n.attr("id") == Some(&drag))
                        {
                            "detached"
                        } else {
                            "attached"
                        };
                        let ids: Vec<String> = topics(siblings, kind)
                            .iter()
                            .filter_map(|e| e.attr("id").map(str::to_owned))
                            .filter(|s| s != &drag)
                            .collect();
                        if let Some(index) = ids.iter().position(|s| s == &id) {
                            self.change(|d| {
                                d.move_node(&drag, &parent, index + usize::from(mode > 0))
                            });
                        }
                    }
                }
                self.drag = None;
            }
        }
    }
    fn dialogs(&mut self, ctx: &Context) {
        self.workspace_dialogs(ctx);
        if let Some((id, count)) = self.delete_target.clone() {
            let mut confirm = false;
            let mut cancel = false;
            Window::new("删除分支？")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "将删除 {} 条分支，共 {count} 个主题。删除后可撤销。",
                        id.len()
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("删除").clicked() {
                            confirm = true;
                        }
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                    });
                });
            if confirm || cancel {
                self.delete_target = None;
                if confirm {
                    self.delete_branch(id, count);
                }
            }
        }
        if let Some(preview) = self.paste_preview.as_ref() {
            let mut confirm = false;
            let mut cancel = false;
            let available = !matches!(preview, PastePreview::Unavailable(_));
            let message = match preview {
                PastePreview::Branch => "将粘贴一条完整分支".to_owned(),
                PastePreview::Text(lines) => format!("按缩进创建 {} 个主题", lines.len()),
                PastePreview::Image(_) => "将截图放入新子主题".to_owned(),
                PastePreview::Unavailable(message) => message.clone(),
            };
            Window::new("粘贴预览")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(message);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(available, Button::new("粘贴")).clicked() {
                            confirm = true;
                        }
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                    });
                });
            if confirm || cancel {
                let preview = self.paste_preview.take();
                if confirm {
                    match preview {
                        Some(PastePreview::Branch) => self.paste_branch(),
                        Some(PastePreview::Text(lines)) => self.paste_text_topics(lines),
                        Some(PastePreview::Image(png)) => self.paste_image_topic(png),
                        _ => {}
                    }
                }
            }
        }
        if self.editor.is_some() {
            let mut apply = false;
            let mut cancel = false;
            let readonly = self.editing_note
                && self
                    .editor
                    .as_ref()
                    .is_some_and(|(id, _)| self.doc.has_rich_note(id));
            Window::new(if readonly {
                "富文本备注（只读）"
            } else if self.editing_note {
                "主题备注"
            } else {
                "编辑主题"
            })
            .id(Id::new("edit"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(460.)
            .show(ctx, |ui| {
                if readonly {
                    ui.label("仅显示文字，保存时保留原始排版。");
                    ScrollArea::vertical().max_height(340.).show(ui, |ui| {
                        ui.label(&self.editor.as_ref().unwrap().1);
                    });
                    cancel = ui.button("关闭").clicked()
                        || ctx.input(|i| {
                            i.key_pressed(Key::Escape)
                                || (i.modifiers.command && i.key_pressed(Key::Enter))
                        });
                    return;
                }
                ui.label(
                    RichText::new(if self.editing_note {
                        "纯文本备注将随导图保存。"
                    } else {
                        "保留换行、空格和每一个细节。"
                    })
                    .size(12.)
                    .color(MUTED),
                );
                let (_, text) = self.editor.as_mut().unwrap();
                let response = ui.add_sized(
                    [440., 160.],
                    TextEdit::multiline(text)
                        .id_source((
                            "topic-edit",
                            self.editing_note,
                            &self.selected,
                            &self.recovery_dir,
                        ))
                        .font(FontId::proportional(17.))
                        .desired_width(f32::INFINITY),
                );
                if self.editor_focus {
                    response.request_focus();
                    self.editor_focus = false;
                }
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(shortcut("Ctrl+Enter 确认 · Esc 取消"))
                            .size(12.)
                            .color(MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("完成").clicked() {
                            apply = true
                        }
                        if ui.button("取消").clicked() {
                            cancel = true
                        }
                    });
                });
                apply |= ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
                cancel |= ctx.input(|i| i.key_pressed(Key::Escape));
            });
            if cancel {
                self.cancel_editor();
            } else if apply {
                self.commit_editor();
            }
        }
        if self.pending.is_some() && !self.conflict && self.error.is_none() {
            let mut choice = 0;
            Window::new("保存这次的想法？")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "「{}」还有未保存的修改。",
                        tab_name(self.path.as_deref(), &self.doc)
                    ));
                    ui.add_space(12.);
                    ui.horizontal(|ui| {
                        if ui.button("保存并继续").clicked() {
                            choice = 1
                        }
                        if ui.button("放弃修改").clicked() {
                            choice = 2
                        }
                        if ui.button("取消").clicked() {
                            choice = 3
                        }
                    });
                });
            if choice == 1 {
                if self.save(false) {
                    let a = self.pending.take().unwrap();
                    self.perform(a);
                }
            } else if choice == 2 {
                let a = self.pending.take().unwrap();
                self.perform(a);
            } else if choice == 3 {
                self.cancel_close()
            }
        }
        if let Some(message) = self.error.clone() {
            Window::new("操作未完成")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .default_width(420.)
                .show(ctx, |ui| {
                    ui.label(message);
                    ui.add_space(12.);
                    if ui.button("知道了").clicked() {
                        self.error = None
                    }
                });
        }
        if let Some(path) = self.recover.clone() {
            let mut choice = 0;
            Window::new("发现一份未保存的导图")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("上次意外退出前的想法已自动暂存。");
                    ui.label("恢复后会作为新文件打开，不覆盖原文件。");
                    ui.horizontal(|ui| {
                        if ui.button("恢复导图").clicked() {
                            choice = 1
                        }
                        if ui.button("以后再说").clicked() {
                            choice = 2
                        }
                    });
                });
            if choice == 1 {
                let dir = path
                    .parent()
                    .expect("recovery paths have a session directory");
                match read_recovery(dir) {
                    Ok((d, lock)) => {
                        self.park_current();
                        self.replace(d, None, true);
                        self.recovered_from = Some((dir.to_owned(), lock));
                        self.status = "已恢复，请另存为文件".into();
                        // Keep the previous recovery copy as a backup until it has been saved.
                    }
                    Err(e) => self.error = Some(format!("恢复失败：{e}")),
                }
                self.recover = self.more_recoveries.pop();
            } else if choice == 2 {
                self.recover = self.more_recoveries.pop();
            }
        }
        if self.help {
            Window::new("让思路流动起来").open(&mut self.help).collapsible(false).default_width(460.).show(ctx,|ui|{for (k,v) in [("Tab / Enter","添加子主题 / 同级主题"),("双击 / F2","编辑主题，Enter 换行，Ctrl+Enter 完成"),(if platform::MAC {"Backspace / Delete"} else {"Delete"},"删除选中主题及子树"),("拖动主题","中央改父级，上下边缘调整顺序"),("Alt+↑ / Alt+↓","同级主题上移 / 下移"),("Space / + − 圆钮","折叠或展开分支"),(if platform::MAC {"双指滑动 / 捏合"} else {"拖动空白 / Ctrl+滚轮"},"平移画布 / 缩放"),("Ctrl+0 / Ctrl+F","适应窗口 / 搜索主题"),("Ctrl+Z / Ctrl+Y","撤销 / 重做"),("Ctrl+C / X / V","复制、剪切分支；Ctrl+V 可粘贴文字或截图，各自新建子主题"),("Ctrl+S / Ctrl+Shift+S","保存 / 另存为（覆盖前自动备份）"),("Ctrl+N / Ctrl+O","新建 / 打开"),("Ctrl+Shift+F","全局搜索"),("F4 / F6","备注 / 聚焦"),("Ctrl+W","关闭标签")]{ui.horizontal(|ui|{ui.add_sized([170.,22.],Label::new(RichText::new(shortcut(k)).strong()));ui.label(shortcut(v));});}ui.separator();ui.label("支持 XMind 8 单画布文件。节点右键菜单可复制、剪切和粘贴整条分支；工具栏“粘贴”也可处理文字、截图或本软件复制的分支；将 PNG/JPG/GIF/BMP 拖到主题可添加图片。覆盖保存前在同目录创建备份；下次启动恢复最近文件、缩放和折叠状态。PNG 导出包含整张导图，自动展开所有分支。概要与外框覆盖的主题需保持连续。侧栏可筛选导图并添加常用文件夹；顶部会区分自动暂存和保存到文件。");});
        }
    }
}
impl eframe::App for MindApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        if !self.modal() && !self.allow_close {
            if let Some(path) = crate::macos::next_file() {
                self.request(Action::Load(path));
            }
        }
        if let Some(mut files) = self.library_scanner.poll() {
            // 扫描期间打开或保存的文件也应保留在最近列表。
            for path in self.library_scanner.recent_updates.iter().rev() {
                files.retain(|old| old != path);
                files.insert(0, path.clone());
            }
            files.truncate(200);
            self.files = files;
            ctx.request_repaint();
        }
        // 先收后台解码结果，本帧绘制就能直接用上，少等一帧。
        self.poll_image_results(ctx);
        if let Some(path) = self.preview.clone() {
            self.preview_frame += 1;
            for event in ctx.input(|i| i.events.clone()) {
                if let Event::Screenshot { image, .. } = event {
                    let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                    let _ = image::save_buffer(
                        &path,
                        &rgba,
                        image.width() as u32,
                        image.height() as u32,
                        image::ColorType::Rgba8,
                    );
                    self.allow_close = true;
                }
            }
            if self.preview_frame == 8 {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot);
            }
            if self.preview_frame > 240 {
                self.allow_close = true;
            }
            ctx.request_repaint();
        }
        if ctx.input(|i| i.viewport().close_requested())
            && self.modal()
            && self.editor.is_none()
            && !self.allow_close
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        } else if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            self.commit_editor();
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.editor.is_none() {
                self.request(Action::Close);
            }
        }
        if self.allow_close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        self.shortcuts(ctx);
        self.header(ctx);
        self.tab_bar(ctx);
        TopBottomPanel::bottom("status")
            .exact_height(32.)
            .frame(
                Frame::none()
                    .fill(Color32::WHITE)
                    .inner_margin(Margin::symmetric(20., 7.)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(shortcut(&self.status)).size(11.).color(MUTED));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if !self.welcome {
                            let snap = self.doc.snapshot();
                            ui.label(
                                RichText::new(format!(
                                    "{} 个主题  ·  {} 层  ·  向右逻辑图",
                                    snap.topics.len(),
                                    snap.topics.iter().map(|(_, _, d)| *d).max().unwrap_or(1)
                                ))
                                .size(11.)
                                .color(MUTED),
                            );
                        }
                    });
                });
            });
        self.sidebar(ctx);
        self.toolbar(ctx);
        CentralPanel::default()
            .frame(Frame::none().fill(BG))
            .show(ctx, |ui| {
                if self.welcome {
                    self.welcome(ui)
                } else if self.outline_mode {
                    self.outline(ui)
                } else {
                    self.canvas(ui)
                }
            });
        self.dialogs(ctx);
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() && !self.modal() {
            self.handle_dropped_files(dropped);
            self.drop_target = None;
        }
        if !self.allow_close {
            self.autosave();
            self.persist_session(false);
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}
#[cfg(test)]
fn discover_xmind_files(roots: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    discover_xmind_files_until(roots, || false)
}

fn discover_xmind_files_until(
    roots: impl IntoIterator<Item = PathBuf>,
    cancelled: impl Fn() -> bool,
) -> Vec<PathBuf> {
    const MAX_DEPTH: usize = 8;
    const MAX_FILES: usize = 200;

    let mut pending = roots
        .into_iter()
        .map(|path| (path, 0usize))
        .collect::<Vec<_>>();
    let mut files = Vec::new();

    while let Some((dir, depth)) = pending.pop() {
        if cancelled() {
            break;
        }
        if depth > MAX_DEPTH || files.len() >= MAX_FILES {
            break;
        }
        if in_backup_folder(&dir) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancelled() {
                break;
            }
            if files.len() >= MAX_FILES {
                break;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && depth < MAX_DEPTH {
                pending.push((path, depth + 1));
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("xmind"))
            {
                files.push(path);
            }
        }
    }

    files.sort();
    files.dedup();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_decoding_accepts_utf8_utf16_and_gb18030() {
        assert_eq!(decode_outline("中文".as_bytes()).unwrap(), "中文");

        let mut utf16 = vec![0xFF, 0xFE];
        for unit in "中文".encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_outline(&utf16).unwrap(), "中文");

        let (gbk, _, errors) = encoding_rs::GB18030.encode("中文");
        assert!(!errors);
        assert!(std::str::from_utf8(&gbk).is_err());
        assert_eq!(decode_outline(&gbk).unwrap(), "中文");

        assert!(decode_outline(&[0xFF]).is_none());
    }

    #[test]
    fn library_discovers_nested_xmind_files_case_insensitively() {
        let temp = tempfile::tempdir().unwrap();
        let nested = temp.path().join("maps/nested");
        std::fs::create_dir_all(&nested).unwrap();
        let first = nested.join("private-map.xmind");
        let second = temp.path().join("another.XMIND");
        std::fs::write(&first, []).unwrap();
        std::fs::write(&second, []).unwrap();
        std::fs::write(temp.path().join("ignored.mm"), []).unwrap();

        let files = discover_xmind_files([temp.path().to_path_buf()]);

        assert_eq!(files.len(), 2);
        assert!(files.contains(&first));
        assert!(files.contains(&second));
    }

    fn app() -> MindApp {
        let mut a = MindApp::with_context(&Context::default(), Typography::load().unwrap(), None);
        a.recovery_dir =
            std::env::temp_dir().join(format!("rx-test-{}", rust_xmind::document::id()));
        a.recover = None;
        a.replace(Document::demo(), None, false);
        a
    }
    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let pixels = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
        image::DynamicImage::ImageRgba8(pixels)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn preview_textures_are_capped_at_the_preview_edge() {
        // 25 MP 的图按原尺寸上传要占 100 MB 显存，预览必须缩到 PREVIEW_MAX_EDGE 以内。
        let large = preview_color_image(&png_bytes(3000, 1500)).unwrap();
        assert!(
            large.size[0] <= PREVIEW_MAX_EDGE as usize,
            "{:?}",
            large.size
        );
        assert!(
            large.size[0] + 1 >= PREVIEW_MAX_EDGE as usize,
            "{:?}",
            large.size
        );
        let ratio = large.size[1] as f32 / large.size[0] as f32;
        assert!((ratio - 0.5).abs() < 0.01, "{:?}", large.size);

        // 小图不放大，避免糊掉。
        assert_eq!(
            preview_color_image(&png_bytes(120, 80)).unwrap().size,
            [120, 80]
        );
        assert!(preview_color_image(b"not an image").is_none());
    }

    #[test]
    fn pasted_screenshot_creates_a_child_topic_with_the_image() {
        let mut a = app();
        let parent = a.selected.clone();
        a.paste_image_topic(png_bytes(32, 32));
        let child = a.selected.clone();
        assert_ne!(child, parent);
        assert_eq!(a.doc.parent(&child).as_deref(), Some(parent.as_str()));
        assert_eq!(title(a.doc.node(&child).unwrap()), "");
        assert_eq!(a.doc.snapshot().images.len(), 1);

        // 建主题和挂图在同一次 change 里，撤销应该一步撤干净。
        a.undo();
        assert_eq!(a.doc.snapshot().images.len(), 0);
        assert!(a.doc.node(&child).is_none());
    }

    #[test]
    fn deleting_an_image_topic_evicts_its_texture() {
        let mut a = app();
        let ctx = Context::default();
        a.paste_image_topic(png_bytes(32, 32));
        let path = a.doc.snapshot().images[0].clone();
        a.images.insert(
            path,
            ctx.load_texture(
                "probe",
                ColorImage::from_rgba_unmultiplied([1, 1], &[255, 255, 255, 255]),
                TextureOptions::LINEAR,
            ),
        );
        a.image_failures.insert("attachments/gone.png".into());

        a.delete();

        assert!(a.images.is_empty(), "{:?}", a.images.keys());
        assert!(a.image_failures.is_empty(), "{:?}", a.image_failures);
    }

    #[test]
    fn an_image_only_topic_does_not_reserve_an_empty_text_line() {
        // 粘贴截图建出来的子主题只有图、没有标题。`wrap("")` 会返回一个空串，
        // 按行数算高会凭空多出 23px，图被挤到框的下半截。
        let mut d = Document::blank();
        let root = d.root_id();
        let child = d.add_children(&root, &[String::new()]).unwrap()[0].clone();
        d.add_images(&child, vec![ImageAsset::png(png_bytes(100, 80))])
            .unwrap();
        let l = layout::compute(&d, &Typography::load().unwrap(), &HashSet::new());
        let n = l.nodes.iter().find(|n| n.id == child).unwrap();
        // 100×80 按 1:1 显示，节点高 = 80 + 上下各 12 的内边距。
        assert!((n.rect.h - 104.).abs() < 1.5, "{}", n.rect.h);
    }

    #[test]
    fn pruning_keeps_textures_that_are_still_referenced() {
        // 淘汰只能回收「文档已经不再引用」的纹理，不能把在用的也清掉，
        // 否则每次 rebuild 都会触发一轮重新解码。
        let mut a = app();
        let ctx = Context::default();
        a.paste_image_topic(png_bytes(16, 16));
        let path = a.doc.snapshot().images[0].clone();
        a.images.insert(
            path.clone(),
            ctx.load_texture(
                "keep",
                ColorImage::from_rgba_unmultiplied([1, 1], &[255, 255, 255, 255]),
                TextureOptions::LINEAR,
            ),
        );
        a.rebuild();
        assert!(a.images.contains_key(&path), "{:?}", a.images.keys());
    }

    #[test]
    fn queueing_a_decode_schedules_the_next_frame() {
        // 投递任务那一帧必须安排下一帧，否则窗口空闲时没人来收结果，
        // 图会一直停在占位上直到用户碰一下鼠标。
        let mut a = app();
        let ctx = Context::default();
        a.paste_image_topic(png_bytes(32, 32));
        let path = a.doc.snapshot().images[0].clone();
        a.ensure_image_texture(&ctx, &path);
        assert!(a.decoder.pending.contains(&path));
        assert!(ctx.has_requested_repaint(), "投递解码任务后没有安排重绘");
    }

    #[test]
    fn image_decode_runs_off_the_paint_thread() {
        // 投递任务那一帧不该已经拿到纹理——解码必须发生在后台线程，
        // 否则 25 MP 的图仍会卡住绘制。
        let mut a = app();
        let ctx = Context::default();
        a.paste_image_topic(png_bytes(64, 48));
        let path = a.doc.snapshot().images[0].clone();
        a.ensure_image_texture(&ctx, &path);
        assert!(a.images.is_empty(), "解码不应在调用线程同步完成");
        assert!(a.decoder.pending.contains(&path));

        let deadline = Instant::now() + Duration::from_secs(5);
        while a.images.is_empty() && Instant::now() < deadline {
            a.poll_image_results(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(a.images.contains_key(&path), "后台解码结果没有回来");
        assert!(a.decoder.pending.is_empty(), "{:?}", a.decoder.pending);
    }

    #[test]
    fn decode_results_from_a_previous_document_are_dropped() {
        // 换文档后在途的结果属于上一份文件，同名路径也不能串到新文档上。
        let mut a = app();
        let ctx = Context::default();
        a.paste_image_topic(png_bytes(32, 32));
        let path = a.doc.snapshot().images[0].clone();
        a.ensure_image_texture(&ctx, &path);
        a.decoder.generation += 1;

        let deadline = Instant::now() + Duration::from_secs(5);
        while !a.decoder.pending.is_empty() && Instant::now() < deadline {
            a.poll_image_results(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(a.decoder.pending.is_empty(), "{:?}", a.decoder.pending);
        assert!(a.images.is_empty(), "{:?}", a.images.keys());
    }
    #[test]
    fn undo_redo_restores_clean_state() {
        let mut a = app();
        let before = a.doc.snapshot();
        let id = a.doc.root_id();
        a.change(|d| d.rename(&id, "修改标题".into()));
        assert!(a.dirty());
        a.undo();
        assert!(!a.dirty());
        assert_eq!(before, a.doc.snapshot());
        a.redo();
        assert!(a.dirty());
        assert_eq!(title(a.doc.root()), "修改标题");
    }
    #[test]
    fn navigating_commits_editor_and_preserves_tab() {
        let mut a = app();
        let dir = tempfile::tempdir().unwrap();
        a.data_dir = dir.path().to_owned();
        a.recovery_dir = dir.path().join("first");
        let before = a.doc.root_id();
        a.editor = Some((before.clone(), "未保存编辑".into()));
        a.request(Action::New);
        assert!(a.pending.is_none());
        assert_eq!(a.tabs.len(), 1);
        a.switch_to(0);
        assert!(a.dirty());
        assert_eq!(a.doc.root_id(), before);
        assert_eq!(title(a.doc.root()), "未保存编辑");
    }
    #[test]
    fn search_reveals_folded_ancestors() {
        let mut a = app();
        let root = a.doc.root_id();
        let parent = topics(a.doc.root(), "attached")[0]
            .attr("id")
            .unwrap()
            .to_owned();
        let child = topics(a.doc.node(&parent).unwrap(), "attached")[0]
            .attr("id")
            .unwrap()
            .to_owned();
        a.closed.insert(root);
        a.closed.insert(parent);
        a.locate(child.clone());
        assert!(a.closed.is_empty());
        assert_eq!(a.selected, child);
    }
    #[test]
    fn recovery_roundtrip_and_undo_cleanup() {
        let mut a = app();
        let tmp = tempfile::tempdir().unwrap();
        a.recovery_dir = tmp.path().join("session");
        let id = a.doc.root_id();
        a.change(|d| d.rename(&id, "可恢复的编辑".into()));
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        let file = a.recovery_dir.join("autosave.xmind");
        assert!(file.exists());
        assert_eq!(Document::open(&file).unwrap().snapshot(), a.doc.snapshot());
        a.undo();
        a.autosave();
        assert!(!file.exists());
    }
    #[test]
    fn malformed_session_hex_is_rejected_without_panicking() {
        assert_eq!(hex_decode("😀"), None);
        assert_eq!(hex_decode("zz"), None);

        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("last-session.txt");
        std::fs::write(&file, "1\n😀\n1\n0\n0\n\n").unwrap();
        assert!(read_session(&file).is_none());
    }

    #[test]
    fn session_rejects_non_finite_camera_values() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("last-session.txt");
        for values in [("NaN", "0", "0"), ("1", "inf", "0"), ("1", "0", "-inf")] {
            std::fs::write(
                &file,
                format!("1\n78\n{}\n{}\n{}\n\n", values.0, values.1, values.2),
            )
            .unwrap();
            assert!(read_session(&file).is_none());
        }
    }

    #[test]
    fn session_preserves_comma_in_folded_id_and_reads_legacy_ids() {
        let closed = HashSet::from(["left,right".to_owned(), "主题,二".to_owned()]);
        let text = session_text(Path::new("map.xmind"), 1., Vec2::ZERO, &closed);
        assert_eq!(parse_session(&text).unwrap().closed, closed);
        let legacy = format!("1\n{}\n1\n0\n0\nleft,right\n", hex_encode("map.xmind"));
        assert_eq!(
            parse_session(&legacy).unwrap().closed,
            HashSet::from(["left".to_owned(), "right".to_owned()])
        );
    }

    #[test]
    fn session_roundtrips_unicode_path_and_fold_state() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("思维导图 😀.xmind");
        let closed: HashSet<String> = ["topic-a", "topic-b"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let file = temp.path().join("last-session.txt");
        std::fs::write(&file, session_text(&path, 1.25, vec2(12.5, -8.25), &closed)).unwrap();

        let saved = read_session(&file).unwrap();
        assert_eq!(saved.path, path);
        assert_eq!(saved.zoom, 1.25);
        assert_eq!(saved.pan, vec2(12.5, -8.25));
        assert_eq!(saved.closed, closed);
    }

    #[test]
    fn overwrite_backups_keep_only_the_ten_latest_copies() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("map.xmind");
        std::fs::write(&source, b"original map bytes").unwrap();

        for _ in 0..12 {
            backup_existing_file(&source).unwrap().unwrap();
        }

        let folder = temp.path().join("RustXmind Backups");
        let backups: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(backups.len(), 10);
        for backup in backups {
            assert_eq!(std::fs::read(backup).unwrap(), b"original map bytes");
        }
    }

    #[test]
    fn nested_paste_notes_and_focus_roundtrip() {
        let mut a = app();
        a.replace(Document::blank(), None, false);
        let lines = clipboard_text_topics("A\n    B\n\tC\nD".into())
            .unwrap()
            .unwrap();
        a.paste_text_topics(lines);
        let id = a.selected.clone();
        assert_eq!(topics(a.doc.node(&id).unwrap(), "attached").len(), 2);
        let before = a.pan;
        a.toggle_branch();
        assert_eq!(a.layout.nodes.len(), 3);
        a.pan = vec2(50., 100.);
        a.toggle_branch();
        assert_eq!(a.pan, before);
        a.edit_note();
        a.editor.as_mut().unwrap().1 = "笔记\n<&>".into();
        a.commit_editor();
        let d = Document::from_bytes(&a.doc.bytes().unwrap()).unwrap();
        assert_eq!(d.note(&id), "笔记\n<&>");
        a.undo();
        assert!(a.doc.note(&id).is_empty());
        a.undo();
        assert_eq!(a.doc.snapshot().topics.len(), 1);
    }

    #[test]
    fn overlapping_batch_delete_is_one_undo() {
        let mut a = app();
        a.replace(Document::blank(), None, false);
        a.paste_text_topics(vec!["A".into(), "  B".into(), "C".into()]);
        let items = a.doc.snapshot().topics;
        a.extra.extend([items[2].0.clone(), items[3].0.clone()]);
        assert_eq!(a.selection_roots().unwrap().len(), 2);
        a.delete();
        assert_eq!(a.doc.snapshot().topics.len(), 1);
        a.undo();
        assert_eq!(a.doc.snapshot().topics, items);
    }

    #[test]
    fn external_edits_are_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("shared.xmind");
        Document::blank().save(&p).unwrap();
        let mut a = app();
        a.data_dir = dir.path().to_owned();
        a.load(p.clone());
        a.paste_text_topics(vec!["local".into()]);
        let external = Document::demo().bytes().unwrap();
        std::fs::write(&p, &external).unwrap();
        assert!(!a.save(false));
        assert!(a.conflict && a.dirty());
        assert_eq!(std::fs::read(&p).unwrap(), external);
        std::fs::remove_file(&p).unwrap();
        assert!(!a.save(false));
        assert!(!p.exists());
    }

    #[test]
    fn tabs_keep_separate_history_and_protect_dirty_close() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app();
        a.data_dir = dir.path().to_owned();
        a.recovery_dir = dir.path().join("first");
        a.paste_text_topics(vec!["first".into()]);
        let first = a.selected.clone();
        a.request(Action::New);
        assert!(dir.path().join("first/autosave.xmind").exists());
        a.paste_text_topics(vec!["second".into()]);
        a.switch_to(0);
        assert_eq!(a.selected, first);
        a.undo();
        assert!(!a.dirty());
        a.request(Action::Close);
        assert!(a.pending.is_some() && !a.allow_close);
        assert_eq!(title(a.doc.node(&a.selected).unwrap()), "second");
    }

    #[test]
    fn active_autosaves_are_hidden_until_process_releases_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app();
        a.data_dir = dir.path().to_owned();
        a.recovery_dir = dir.path().join("session-active");
        a.paste_text_topics(vec!["pending".into()]);
        a.request(Action::New);
        let file = dir.path().join("session-active/autosave.xmind");
        assert!(file.exists());
        assert!(recovery_candidates(dir.path()).is_empty());
        assert!(lock_recovery(file.parent().unwrap()).is_err());
        drop(a);
        assert_eq!(recovery_candidates(dir.path()), vec![file]);
    }

    #[test]
    fn failed_autosave_marks_inactive_tab_dirty() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app();
        a.data_dir = dir.path().to_owned();
        a.recovery_dir = dir.path().join("blocked");
        std::fs::write(&a.recovery_dir, b"occupied").unwrap();
        a.paste_text_topics(vec!["not on disk".into()]);
        a.request(Action::New);
        assert!(a.error.as_deref().unwrap().contains("暂存失败"));
        assert!(a.tabs[0].dirty());
        assert!(a.tabs[0].autosaved.is_empty());
        assert_eq!(
            std::fs::read(dir.path().join("blocked")).unwrap(),
            b"occupied"
        );
    }

    #[test]
    fn restore_skips_missing_active_and_duplicate_paths() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("valid.xmind");
        Document::blank().save(&p).unwrap();
        let good = session_text(&p, 1.2, vec2(7., 8.), &HashSet::new());
        let gone = session_text(
            &dir.path().join("gone.xmind"),
            1.,
            Vec2::ZERO,
            &HashSet::new(),
        );
        let mut a = app();
        a.welcome = true;
        a.data_dir = dir.path().to_owned();
        a.session_cache = format!("{gone}1\n{}\n{}\n", hex_encode(&good), hex_encode(&good));
        a.restore_session();
        assert_eq!(a.path, Some(p));
        assert_eq!(a.pan, vec2(7., 8.));
        assert!(a.tabs.is_empty());
        assert!(a.status.contains("跳过"));
    }

    #[test]
    fn focused_tab_persists_original_camera_and_fold() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app();
        a.session_file = dir.path().join("last-session.txt");
        a.path = Some(dir.path().join("saved.xmind"));
        a.pan = vec2(10., 23.);
        let id = a.doc.snapshot().topics[1].0.clone();
        a.selected = id.clone();
        a.closed.insert(id.clone());
        a.toggle_branch();
        a.pan = Vec2::ZERO;
        a.persist_session(true);
        let saved = read_session(&a.session_file).unwrap();
        assert_eq!(saved.pan, vec2(10., 23.));
        assert!(saved.closed.contains(&id));
    }

    #[test]
    fn modified_destination_stops_replacement_after_temp_write() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("changed.xmind");
        std::fs::write(&file, b"before").unwrap();
        let result = rust_xmind::document::atomic_write_checked(&file, b"ours", || {
            std::fs::write(&file, b"external")?;
            anyhow::bail!("changed")
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"external");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    #[test]
    fn live_autosave_rejected_and_history_opens_as_copy() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app();
        a.data_dir = dir.path().to_owned();
        a.recovery_dir = dir.path().join("session-111-rxa");
        a.paste_text_topics(vec!["in A".into()]);
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        let p = a.recovery_dir.join("autosave.xmind");
        assert!(p.exists());
        assert!(recovery_candidates(dir.path()).is_empty());
        let mut b = app();
        b.welcome = true;
        b.data_dir = dir.path().to_owned();
        b.load(p.clone());
        assert!(b.path.is_none() && b.welcome);
        assert!(b.error.take().unwrap().contains("其他窗口"));
        drop(a);
        b.load(p.clone());
        assert!(!b.welcome && b.path.is_none() && b.dirty());
        assert!(p.is_file());
    }
    #[test]
    fn cleanup_preserves_foreign_edits() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app();
        a.recovery_dir = dir.path().join("session-foreign");
        a.paste_text_topics(vec!["A".into()]);
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        let path = a.recovery_dir.join("autosave.xmind");
        let other = Document::blank().bytes().unwrap();
        std::fs::write(&path, &other).unwrap();
        a.undo();
        a.autosave();
        assert_eq!(std::fs::read(path).unwrap(), other);
    }

    #[test]
    fn overwrite_requires_exclusive_lock_and_fresh_disk_state() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("shared.xmind");
        Document::blank().save(&p).unwrap();
        let mut a = app();
        a.welcome = true;
        a.data_dir = dir.path().to_owned();
        a.load(p.clone());
        a.paste_text_topics(vec!["first".into()]);
        let guard = lock_save(&p).unwrap();
        assert!(!a.save(false));
        assert!(a.error.take().unwrap().contains("保存锁"));
        let other = Document::demo().bytes().unwrap();
        std::fs::write(&p, &other).unwrap();
        drop(guard);
        assert!(!a.save(false));
        assert!(a.conflict);
        assert_eq!(std::fs::read(&p).unwrap(), other);
    }
    #[test]
    fn unavailable_session_survives_until_reconnected() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("disconnected.xmind");
        let mut a = app();
        a.data_dir = dir.path().to_owned();
        a.session_file = dir.path().join("last-session.txt");
        a.welcome = true;
        a.session_cache = session_text(&p, 1., Vec2::ZERO, &HashSet::new());
        std::fs::write(&a.session_file, &a.session_cache).unwrap();
        a.restore_session();
        a.persist_session(true);
        Document::demo().save(&p).unwrap();
        assert_eq!(read_session(&a.session_file).unwrap().path, p);
        assert_eq!(a.unavailable.len(), 1);
        a.restore_session();
        assert_eq!(a.path.as_ref(), Some(&p));
        assert!(a.unavailable.is_empty());
    }
    #[test]
    fn autosave_relocks_after_directory_recreation() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app();
        a.data_dir = dir.path().to_owned();
        a.recovery_dir = dir.path().join("session-111-rxa");
        a.paste_text_topics(vec!["A".into()]);
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        std::fs::remove_dir_all(&a.recovery_dir).unwrap();
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        assert!(a.recovery_dir.join("autosave.xmind").exists());
        assert!(
            recovery_candidates(dir.path()).is_empty(),
            "re-created session is not locked"
        );
    }
    #[test]
    fn concurrent_creation_has_only_one_winner() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("new.xmind");
        let barrier = std::sync::Barrier::new(2);
        let outcomes = std::thread::scope(|scope| {
            let run = |bytes: &'static [u8]| {
                rust_xmind::document::atomic_write_checked(&p, bytes, || {
                    let free = !p.try_exists()?;
                    barrier.wait();
                    anyhow::ensure!(free, "file exists");
                    Ok(())
                })
            };
            let one = scope.spawn(move || run(b"A"));
            let two = scope.spawn(move || run(b"B"));
            [one.join().unwrap(), two.join().unwrap()]
        });
        assert_eq!(
            outcomes.iter().filter(|r| r.is_ok()).count(),
            1,
            "both writers report success"
        );
    }

    #[test]
    fn explicit_open_retains_pending_until_manual_retry() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("offline.xmind");
        let explicit = dir.path().join("requested.xmind");
        Document::blank().save(&explicit).unwrap();
        let mut a = app();
        a.welcome = true;
        a.data_dir = dir.path().to_owned();
        a.session_file = dir.path().join("last-session.txt");
        a.session_cache = session_text(&missing, 1.4, vec2(8., 42.), &HashSet::new());
        a.restore_session();
        a.persist_session(true);
        Document::demo().save(&missing).unwrap();
        a.unavailable.clear();
        a.open_on_startup(explicit.clone());
        assert_eq!(a.unavailable.len(), 1);
        assert_eq!(a.path, Some(explicit));
        a.load(missing.clone());
        assert_eq!(a.path, Some(missing));
        assert!(a.unavailable.is_empty());
        assert_eq!(a.pan, vec2(8., 42.));
        assert_eq!(a.zoom, 1.4);
    }

    #[test]
    fn replaced_session_lock_never_authorizes_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app();
        a.data_dir = dir.path().to_owned();
        a.recovery_dir = dir.path().join("session-reused");
        a.paste_text_topics(vec!["first".into()]);
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        let path = a.recovery_dir.join("autosave.xmind");
        let lockfile = a.recovery_dir.join("session.lock");
        std::fs::rename(lockfile, dir.path().join("old.lock")).unwrap();
        let _other = lock_recovery(&a.recovery_dir).unwrap();
        a.clear_recovery();
        assert!(path.exists());
        assert!(lock_recovery(&a.recovery_dir).is_err());
    }
    fn blank_test_app() -> MindApp {
        let mut a = app();
        a.replace(Document::blank(), None, false);
        a
    }
    fn app_with_detached_branch() -> (MindApp, String, String) {
        let mut a = blank_test_app();
        let root = a.doc.root_id();
        let id = a.doc.add(&root, false, "floating").unwrap();
        let kid = a.doc.add(&id, false, "child").unwrap();
        rust_xmind::document::find_mut(a.doc.xml_mut(), &root)
            .unwrap()
            .child_mut("children")
            .unwrap()
            .child_mut("topics")
            .unwrap()
            .set("type", "detached");
        a.doc = Document::from_bytes(&a.doc.bytes().unwrap()).unwrap();
        a.selected = id.clone();
        a.rebuild();
        (a, id, kid)
    }

    #[test]
    fn detached_topic_accepts_toolbar_images_and_undo() {
        let (mut a, first, _) = app_with_detached_branch();
        a.selected = first.clone();
        assert!(a.can_add_images(&a.selected));
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("pic.png");
        std::fs::write(&p, png_bytes(4, 4)).unwrap();
        a.add_image_files(first.clone(), vec![p]);
        assert!(a.doc.node(&first).unwrap().child("img").is_some());
        a.undo();
        assert!(a.doc.node(&first).unwrap().child("img").is_none());
    }

    #[test]
    fn detached_branches_fold_and_add_siblings_without_parent_edges() {
        let (mut a, id, kid) = app_with_detached_branch();
        a.toggle(id.clone());
        assert!(!a.layout.nodes.iter().any(|n| n.id == kid));
        a.fold_all(true);
        assert!(!a.layout.nodes.iter().any(|n| n.id == kid));
        a.fold_all(false);
        assert!(a.layout.nodes.iter().any(|n| n.id == kid));
        a.selected = id;
        a.add(true);
        a.commit_editor();
        let doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        let detached = topics(doc.root(), "detached");
        assert_eq!(detached.len(), 2);
        assert_eq!(detached[1].attr("id"), Some(a.selected.as_str()));
        assert!(topics(doc.root(), "attached").is_empty());
    }

    #[test]
    fn regression_editing_delete_new_detached_sibling() {
        let (mut a, original, kid) = app_with_detached_branch();
        a.add(true);
        a.commit_editor();
        let new_id = a.selected.clone();
        assert_ne!(new_id, original);
        assert_eq!(topics(a.doc.root(), "detached").len(), 2);
        a.delete();
        let doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        assert!(doc.node(&new_id).is_none());
        assert_eq!(topics(doc.root(), "detached").len(), 1);
        assert_eq!(doc.parent(&kid), Some(original));
        a.undo();
        assert_eq!(topics(a.doc.root(), "detached").len(), 2);
        assert!(a.doc.node(&new_id).is_some());
    }

    #[test]
    fn regression_editing_shared_attachment_survives_cut_and_paste() {
        use rust_xmind::document::find_mut;
        let mut a = blank_test_app();
        let root = a.doc.root_id();
        let image = a.doc.add(&root, false, "image").unwrap();
        let other = a.doc.add(&root, false, "link").unwrap();
        let png = png_bytes(5, 5);
        a.doc.add_image(&image, png.clone()).unwrap();
        let path = a.doc.snapshot().images[0].clone();
        a.doc
            .xml_mut()
            .set("xmlns:xlink", "http://www.w3.org/1999/xlink");
        find_mut(a.doc.xml_mut(), &other)
            .unwrap()
            .set("xlink:href", format!("xap:{path}"));
        a.doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        a.selected = image.clone();
        a.rebuild();
        a.copy_branch(true);
        assert!(a.doc.node(&image).is_none());
        assert_eq!(a.doc.entries().get(&path), Some(&png));
        a.selected = other.clone();
        a.paste_branch();
        let mut d = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        assert_eq!(d.parent(&image), Some(other.clone()));
        assert_eq!(d.snapshot().images, [path.clone()]);
        assert_eq!(
            d.node(&other).unwrap().attr("xlink:href").unwrap(),
            format!("xap:{path}")
        );
        assert_eq!(d.entries().get(&path), Some(&png));
        d.delete(&image).unwrap();
        assert!(d.entries().contains_key(&path));
        d.delete(&other).unwrap();
        assert!(!d.entries().contains_key(&path));
    }

    #[test]
    fn regression_editing_delete_clears_incoming_links_to_descendants() {
        let (mut a, branch, child, other, dest) = cut_linked_branch();
        assert!(a.doc.node(&other).unwrap().attr("xlink:href").is_none());
        a.undo();
        let url = "https://example.org/";
        rust_xmind::document::find_mut(a.doc.xml_mut(), &dest)
            .unwrap()
            .set("xlink:href", url);
        a.selected = branch;
        a.delete();
        let d = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        assert!(d.node(&child).is_none());
        assert!(d.node(&other).unwrap().attr("xlink:href").is_none());
        assert_eq!(d.node(&dest).unwrap().attr("xlink:href"), Some(url));
        a.undo();
        assert_eq!(
            a.doc.node(&other).unwrap().attr("xlink:href").unwrap(),
            format!("xmind:#{child}")
        );
    }

    #[test]
    fn regression_editing_detached_multi_copy_and_cut() {
        for cut in [false, true] {
            let (mut a, first, kid) = app_with_detached_branch();
            a.add(true);
            a.commit_editor();
            let last = a.selected.clone();
            a.select_topic(first.clone(), Modifiers::SHIFT);
            assert_eq!(a.extra.len(), 1);
            a.copy_branch(cut);
            assert_eq!(a.clipboard.as_ref().unwrap().ids, [first.clone(), last]);
            assert_eq!(a.doc.node(&kid).is_none(), cut);
            a.selected = a.doc.root_id();
            a.paste_branch();
            let d = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
            assert_eq!(topics(d.root(), "detached").len(), if cut { 0 } else { 2 });
            let pasted = topics(d.root(), "attached");
            assert_eq!(pasted.len(), 2);
            assert_eq!(title(topics(pasted[0], "attached")[0]), "child");
            assert_eq!(pasted[0].attr("id") == Some(first.as_str()), cut);
        }
    }

    #[test]
    fn regression_editing_fold_all_keeps_summary_descendants_hidden() {
        use rust_xmind::{
            document::{children_mut, find_mut},
            xml::{Element, Item},
        };
        let mut a = blank_test_app();
        let root = a.doc.root_id();
        a.doc.add(&root, false, "A").unwrap();
        let n = find_mut(a.doc.xml_mut(), &root).unwrap();
        let group = n.ensure("summaries").ensure("summary");
        group.set("topic-id", "s");
        group.set("range", "(0,0)");
        let mut summary = Element::new("topic");
        summary.set("id", "s");
        summary.ensure("title").set_text("summary".into());
        children_mut(n, "summary")
            .items
            .push(Item::Element(summary));
        let kid = a.doc.add("s", false, "child").unwrap();
        a.doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        a.rebuild();
        a.toggle("s".into());
        for _ in 0..2 {
            a.fold_all(true);
            assert!(a.layout.nodes.iter().any(|n| n.id == "s"));
            assert!(!a.layout.nodes.iter().any(|n| n.id == kid));
            assert!(!a.outline_rows.iter().any(|n| n.id == kid));
            a.fold_all(false);
            assert!(a.layout.nodes.iter().any(|n| n.id == kid));
        }
    }

    #[test]
    fn regression_editing_missing_attachment_blocks_entire_cut() {
        let mut a = blank_test_app();
        let root = a.doc.root_id();
        let ids = a
            .doc
            .add_children(&root, &["A".into(), "B".into()])
            .unwrap();
        let child = a.doc.add(&ids[1], false, "attachment").unwrap();
        a.doc
            .xml_mut()
            .set("xmlns:xlink", "http://www.w3.org/1999/xlink");
        rust_xmind::document::find_mut(a.doc.xml_mut(), &child)
            .unwrap()
            .set("xlink:href", "xap:attachments/lost.pdf");
        a.doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        a.selected = ids[0].clone();
        a.rebuild();
        a.copy_branch(false);
        a.extra.insert(ids[1].clone());
        let before = a.doc.clone();
        let history = a.undo.len();
        a.copy_branch(true);
        assert!(a.error.as_deref().unwrap().contains("lost.pdf"));
        assert_eq!(a.doc.xml(), before.xml());
        assert_eq!(a.doc.entries(), before.entries());
        assert_eq!(a.undo.len(), history);
        let clip = a.clipboard.unwrap();
        assert!(!clip.cut);
        assert_eq!(clip.ids, [ids[0].clone()]);
    }

    #[test]
    fn regression_editing_restore_contiguous_group_on_return() {
        use rust_xmind::document::{children_mut, find_mut, groups};
        for gap in [false, true] {
            let mut a = blank_test_app();
            let root = a.doc.root_id();
            let ids = a
                .doc
                .add_children(&root, &["A".into(), "B".into()])
                .unwrap();
            let node = find_mut(a.doc.xml_mut(), &root).unwrap();
            node.ensure("boundaries")
                .ensure("boundary")
                .set("range", "(0,1)");
            let summary = node.ensure("summaries").ensure("summary");
            summary.set("range", "(0,1)");
            summary.set("topic-id", "summary-topic");
            let topic = children_mut(node, "summary").ensure("topic");
            topic.set("id", "summary-topic");
            topic.ensure("title").set_text("Summary".into());
            a.doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
            a.selected = ids[1].clone();
            a.rebuild();
            a.copy_branch(true);
            assert!(a.doc.node(&ids[1]).is_none());
            if gap {
                a.doc.add(&root, false, "unrelated").unwrap();
            }
            a.selected = root;
            a.paste_branch();
            let d = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
            assert!(d.node(&ids[1]).is_some());
            let restored = groups(d.root());
            assert_eq!(restored.len(), 2);
            for group in restored {
                assert_eq!(group.members, if gap { &ids[..1] } else { &ids[..] });
            }
        }
    }

    #[test]
    fn regression_editing_reorder_detached_siblings() {
        let (mut a, first, kid) = app_with_detached_branch();
        a.add(true);
        a.commit_editor();
        let last = a.selected.clone();
        let root = a.doc.root_id();
        let ordinary = a.doc.add(&root, false, "ordinary").unwrap();
        a.move_order(-1);
        let d = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        assert_eq!(
            topics(d.root(), "detached")[0].attr("id"),
            Some(last.as_str())
        );
        assert_eq!(
            topics(d.root(), "attached")[0].attr("id"),
            Some(ordinary.as_str())
        );
        assert_eq!(d.parent(&kid), Some(first.clone()));
        a.move_order(1);
        assert_eq!(
            topics(a.doc.root(), "detached")[0].attr("id"),
            Some(first.as_str())
        );
        a.undo();
        assert_eq!(
            topics(a.doc.root(), "detached")[0].attr("id"),
            Some(last.as_str())
        );
    }

    #[test]
    fn regression_editing_paste_preserves_unrelated_boundary_edits() {
        use rust_xmind::document::{find_mut, groups};
        let mut a = blank_test_app();
        let root = a.doc.root_id();
        let ids = a
            .doc
            .add_children(&root, &["A".into(), "B".into(), "C".into()])
            .unwrap();
        let boundary = find_mut(a.doc.xml_mut(), &root)
            .unwrap()
            .ensure("boundaries")
            .ensure("boundary");
        boundary.set("range", "(0,1)");
        boundary.set("id", "group");
        a.selected = ids[2].clone();
        a.rebuild();
        a.copy_branch(true);
        assert!(a.doc.node(&ids[2]).is_none());
        a.selected = ids[1].clone();
        a.change_level(true);
        a.change_level(false);
        assert_eq!(a.doc.parent(&ids[1]), Some(root.clone()));
        assert_eq!(groups(a.doc.root())[0].members, ids[..1]);
        a.selected = root;
        a.paste_branch();
        let doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        assert_eq!(topics(doc.root(), "attached").len(), 3);
        assert_eq!(groups(doc.root())[0].members, ids[..1]);
    }

    #[test]
    fn regression_editing_unselected_link_target_stays_local() {
        let (mut a, _, child, other, _) = cut_linked_branch();
        a.undo();
        a.selected = other;
        a.copy_branch(false);
        a.selected = a.doc.root_id();
        a.paste_branch();
        let local = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        assert_eq!(
            local.node(&a.selected).unwrap().attr("xlink:href").unwrap(),
            format!("xmind:#{child}")
        );
        a.park_current();
        a.replace(Document::blank(), None, false);
        a.paste_branch();
        let target = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        let pasted = target.node(&a.selected).unwrap();
        assert_eq!(title(pasted), "other");
        assert!(pasted.attr("xlink:href").is_none());
    }

    fn cut_linked_branch() -> (MindApp, String, String, String, String) {
        let mut a = blank_test_app();
        let root = a.doc.root_id();
        let branch = a.doc.add(&root, false, "branch").unwrap();
        let child = a.doc.add(&branch, false, "child").unwrap();
        let other = a.doc.add(&root, false, "other").unwrap();
        let dest = a.doc.add(&root, false, "dest").unwrap();
        a.doc
            .xml_mut()
            .set("xmlns:xlink", "http://www.w3.org/1999/xlink");
        rust_xmind::document::find_mut(a.doc.xml_mut(), &other)
            .unwrap()
            .set("xlink:href", format!("xmind:#{child}"));
        let links = a
            .doc
            .xml_mut()
            .child_mut("sheet")
            .unwrap()
            .ensure("relationships");
        for (key, from, to) in [
            ("in", &other, &branch),
            ("out", &child, &other),
            ("untouched", &other, &dest),
        ] {
            let mut link = rust_xmind::xml::Element::new("relationship");
            link.set("id", key);
            link.set("end1", from);
            link.set("end2", to);
            links.items.push(rust_xmind::xml::Item::Element(link));
        }
        a.doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        a.selected = branch.clone();
        a.rebuild();
        a.copy_branch(true);
        assert!(a.doc.node(&branch).is_none());
        a.selected = dest.clone();
        (a, branch, child, other, dest)
    }

    #[test]
    fn regression_editing_cut_preserves_cross_branch_relationships() {
        let (mut a, branch, child, other, dest) = cut_linked_branch();
        a.park_current();
        a.replace(Document::blank(), None, false);
        a.switch_to(0);
        a.paste_branch();
        let doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        assert_eq!(doc.parent(&branch), Some(dest.clone()));
        let links = doc
            .xml()
            .child("sheet")
            .unwrap()
            .child("relationships")
            .unwrap();
        assert_eq!(links.elements().count(), 3);
        for (from, to) in [(&other, &branch), (&child, &other), (&other, &dest)] {
            assert!(links
                .elements()
                .any(|e| e.attr("end1") == Some(from.as_str())
                    && e.attr("end2") == Some(to.as_str())));
        }
    }

    #[test]
    fn regression_editing_cut_preserves_incoming_topic_link() {
        let (mut a, branch, child, other, dest) = cut_linked_branch();
        a.paste_branch();
        let doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        assert_eq!(doc.parent(&branch), Some(dest));
        assert_eq!(doc.parent(&child), Some(branch));
        assert_eq!(
            doc.node(&other).unwrap().attr("xlink:href").unwrap(),
            format!("xmind:#{child}")
        );
    }

    #[test]
    fn paste_after_undo_or_into_another_tab_is_a_copy() {
        for undo in [true, false] {
            let (mut a, branch, _, _, dest) = cut_linked_branch();
            if undo {
                a.undo();
            } else {
                // Even a second file with matching IDs is a different document.
                let snapshot = a.doc.clone();
                a.park_current();
                a.replace(snapshot, None, false);
            }
            a.selected = dest;
            a.paste_branch();
            let doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
            assert_ne!(a.selected, branch);
            assert_eq!(title(doc.node(&a.selected).unwrap()), "branch");
            assert_eq!(
                doc.xml()
                    .child("sheet")
                    .unwrap()
                    .child("relationships")
                    .unwrap()
                    .elements()
                    .count(),
                if undo { 3 } else { 1 }
            );
        }
    }

    #[test]
    fn regression_editing_shift_select_detached_siblings() {
        let (mut a, first, _) = app_with_detached_branch();
        a.add(true);
        a.commit_editor();
        let middle = a.selected.clone();
        a.add(true);
        a.commit_editor();
        let last = a.selected.clone();
        for (start, end) in [(&first, &last), (&last, &first)] {
            a.select_topic(start.clone(), Modifiers::default());
            a.select_topic(end.clone(), Modifiers::SHIFT);
            assert_eq!(a.selected, *start);
            assert_eq!(a.extra, HashSet::from([middle.clone(), end.clone()]));
        }
    }

    #[test]
    fn regression_editing_screenshot_creates_child_of_detached_topic() {
        let (mut a, parent, kid) = app_with_detached_branch();
        a.toggle(parent.clone());
        a.paste_image_topic(png_bytes(5, 5));
        let doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        let node = doc.node(&parent).unwrap();
        assert_eq!(topics(node, "attached").len(), 2);
        assert!(node.child("img").is_none());
        assert!(doc.node(&kid).is_some());
        assert_eq!(doc.parent(&a.selected), Some(parent.clone()));
        assert!(doc.node(&a.selected).unwrap().child("img").is_some());
        assert!(!a.closed.contains(&parent));
        a.undo();
        assert!(a.doc.snapshot().images.is_empty());
        assert_eq!(topics(a.doc.node(&parent).unwrap(), "attached").len(), 1);
    }

    #[test]
    fn regression_editing_cut_branch_restores_internal_relationship() {
        let mut a = blank_test_app();
        let root = a.doc.root_id();
        let branch = a.doc.add(&root, false, "A").unwrap();
        let child = a.doc.add(&branch, false, "B").unwrap();
        let dest = a.doc.add(&root, false, "C").unwrap();
        let link = a
            .doc
            .xml_mut()
            .child_mut("sheet")
            .unwrap()
            .ensure("relationships")
            .ensure("relationship");
        link.set("id", "old-link");
        link.set("end1", &branch);
        link.set("end2", &child);
        link.ensure("title").set_text("link title".into());
        a.selected = branch.clone();
        a.rebuild();
        a.copy_branch(true);
        assert!(a.doc.node(&branch).is_none());
        a.selected = dest.clone();
        a.paste_branch();
        assert!(a.clipboard.is_none());
        let doc = Document::from_bytes(&a.doc.validated_bytes().unwrap()).unwrap();
        let first = topics(doc.node(&dest).unwrap(), "attached")[0];
        let second = topics(first, "attached")[0];
        let link = doc
            .xml()
            .child("sheet")
            .unwrap()
            .child("relationships")
            .unwrap()
            .child("relationship")
            .unwrap();
        assert_ne!(link.attr("id"), Some("old-link"));
        assert_eq!(link.attr("end1"), first.attr("id"));
        assert_eq!(link.attr("end2"), second.attr("id"));
        assert_eq!(title(link), "link title");
        a.undo();
        a.undo();
        assert!(a.doc.node(&child).is_some());
        assert_eq!(
            a.doc
                .xml()
                .child("sheet")
                .unwrap()
                .child("relationships")
                .unwrap()
                .child("relationship")
                .unwrap()
                .attr("id"),
            Some("old-link")
        );
    }
    #[test]
    fn regression_cross_image() {
        let mut source = Document::blank();
        let id = source.add(&source.root_id(), false, "branch").unwrap();
        source.add_image(&id, png_bytes(5, 5)).unwrap();
        let mut old = Document::blank();
        old.xml_mut().unset("xmlns:xhtml");
        let mut target = Document::from_bytes(&old.bytes().unwrap()).unwrap();
        target
            .paste_branch(
                &target.root_id(),
                source.node(&id).unwrap().clone(),
                source.entries(),
            )
            .unwrap();
        Document::from_bytes(&target.bytes().unwrap()).unwrap();
    }
    #[test]
    fn regression_hidden_delete() {
        let mut a = blank_test_app();
        let ids = a
            .doc
            .paste_outline(&a.doc.root_id(), &["parent".into(), " child".into()])
            .unwrap();
        a.selected = ids[1].clone();
        a.toggle(ids[0].clone());
        assert!(!a.layout.nodes.iter().any(|n| n.id == ids[1]));
        assert_eq!(a.selected, ids[0]);
    }
    #[test]
    fn regression_deep_paste() {
        let mut d = Document::blank();
        let lines: Vec<String> = (0..45).map(|n| format!("{}node", " ".repeat(n))).collect();
        let ids = d.paste_outline(&d.root_id(), &lines).unwrap();
        Document::from_bytes(&d.bytes().unwrap()).unwrap();
        let old = d.clone();
        let accepted = d
            .paste_branch(
                ids.last().unwrap(),
                old.node(&ids[0]).unwrap().clone(),
                old.entries(),
            )
            .is_ok();
        assert!(!accepted);
        assert_eq!(d.xml(), old.xml());
    }
    #[test]
    fn regression_markdown_blank_lines() {
        let mut d = Document::blank();
        let t = "line1\n\nline3\n";
        d.rename(&d.root_id(), t.into()).unwrap();
        let md = export::markdown(&d);
        let again = import::markdown(&md, "test").unwrap();
        assert_eq!(title(again.root()), t);
    }
    #[test]
    fn regression_focus_unindent() {
        let mut a = blank_test_app();
        let ids = a
            .doc
            .paste_outline(&a.doc.root_id(), &["focus".into(), " child".into()])
            .unwrap();
        a.selected = ids[0].clone();
        a.toggle_branch();
        a.selected = ids[1].clone();
        a.change_level(false);
        assert!(
            a.layout.nodes.iter().any(|n| n.id == ids[1]),
            "promoted topic silently moved outside visible branch"
        );
    }
    #[test]
    fn indent_into_folded_branch_keeps_moved_topic_selected() {
        let mut a = blank_test_app();
        let ids = a
            .doc
            .paste_outline(
                &a.doc.root_id(),
                &["first".into(), " child".into(), "second".into()],
            )
            .unwrap();
        a.toggle(ids[0].clone());
        a.selected = ids[2].clone();
        a.change_level(true);
        assert_eq!(a.selected, ids[2]);
        assert_eq!(a.doc.parent(&a.selected).as_ref(), Some(&ids[0]));
        assert!(a.layout.nodes.iter().any(|n| n.id == a.selected));
    }

    #[test]
    fn regression_undo_after_fold() {
        let mut a = blank_test_app();
        a.add(false);
        a.commit_editor();
        a.undo();
        a.redo();
        assert_eq!(a.doc.snapshot().topics.len(), 2);
    }
    #[test]
    fn regression_detached_locate() {
        let mut a = blank_test_app();
        let id = a.doc.add(&a.doc.root_id(), false, "floating").unwrap();
        let root = a.doc.root_id();
        rust_xmind::document::find_mut(a.doc.xml_mut(), &root)
            .unwrap()
            .child_mut("children")
            .unwrap()
            .child_mut("topics")
            .unwrap()
            .set("type", "detached");
        a.doc = Document::from_bytes(&a.doc.bytes().unwrap()).unwrap();
        a.outline_mode = true;
        a.search = "floating".into();
        assert_eq!(a.search_results().len(), 1);
        a.locate(id.clone());
        assert_eq!(a.selected, id);
        assert!(
            a.outline_mode || a.layout.nodes.iter().any(|n| n.id == id),
            "search target invisible"
        );
    }
    #[test]
    fn regression_notes_rich() {
        let mut a = blank_test_app();
        let id = a.doc.root_id();
        rust_xmind::document::find_mut(a.doc.xml_mut(), &id)
            .unwrap()
            .ensure("notes")
            .ensure("html")
            .ensure("p")
            .set_text("rich".into());
        a.edit_note();
        assert_eq!(a.editor.as_ref().unwrap().1, "rich");
        assert!(a.doc.has_rich_note(&id));
        let before = a.doc.xml().clone();
        a.editor.as_mut().unwrap().1.clear();
        a.commit_editor();
        assert_eq!(&before, a.doc.xml());
    }

    #[test]
    fn regression_backup_rotation() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("Plan.xmind");
        let b = tmp.path().join("Plan-1.xmind");
        Document::blank().save(&a).unwrap();
        Document::demo().save(&b).unwrap();
        let keep = backup_existing_file(&b).unwrap().unwrap();
        let legacy = keep
            .parent()
            .unwrap()
            .join("rustxmind-auto-Plan-123-1.xmind");
        std::fs::write(&legacy, b"legacy").unwrap();
        let mut backups = Vec::new();
        for _ in 0..15 {
            backups.push(backup_existing_file(&a).unwrap().unwrap());
        }
        assert!(legacy.exists());
        assert!(backups[..5].iter().all(|file| !file.exists()));
        assert!(backups[5..].iter().all(|file| file.exists()));
        assert!(keep.exists(), "backup for Plan-1 removed by Plan");
    }
    #[test]
    fn regression_detached_child() {
        let mut d = Document::blank();
        let id = d.add(&d.root_id(), false, "floating").unwrap();
        let root = d.root_id();
        rust_xmind::document::find_mut(d.xml_mut(), &root)
            .unwrap()
            .child_mut("children")
            .unwrap()
            .child_mut("topics")
            .unwrap()
            .set("type", "detached");
        let mut doc = Document::from_bytes(&d.bytes().unwrap()).unwrap();
        let child = doc.add(&id, false, "new").unwrap();
        doc.delete(&child).unwrap();
    }
    #[test]
    fn regression_markdown_root() {
        let mut d = Document::blank();
        let t = "   root  ";
        d.rename(&d.root_id(), t.into()).unwrap();
        let md = export::markdown(&d);
        assert_eq!(title(import::markdown(&md, "test").unwrap().root()), t);
    }
    #[test]
    fn regression_control_in_title() {
        let mut d = Document::blank();
        let before = d.xml().clone();
        let root = d.root_id();
        let bad = "abc\u{b}line";
        assert!(d.rename(&root, bad.into()).is_err());
        assert!(d.add(&root, false, bad).is_err());
        assert!(d.replace_titles(&title(d.root()), bad).is_err());
        assert!(d.set_note(&root, bad.into()).is_err());
        assert!(import::markdown(&format!("- {bad}"), "test").is_err());
        assert_eq!(d.xml(), &before);
    }
    #[test]
    fn regression_invalid_autosave() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = blank_test_app();
        a.recovery_dir = dir.path().join("session-test");
        let lines: Vec<String> = (0..45).map(|n| format!("{}node", " ".repeat(n))).collect();
        let ids = a.doc.paste_outline(&a.doc.root_id(), &lines).unwrap();
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        let file = a.recovery_dir.join("autosave.xmind");
        Document::open(&file).unwrap();
        let old = a.doc.clone();
        a.change(|d| {
            d.paste_branch(
                ids.last().unwrap(),
                old.node(&ids[0]).unwrap().clone(),
                old.entries(),
            )
            .map(|_| ())
        });
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        Document::open(&file).unwrap();
        let good = std::fs::read(&file).unwrap();
        a.error = None;
        a.doc.xml_mut().ensure("invalid").set_text("\u{b}".into());
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        assert_eq!(std::fs::read(&file).unwrap(), good);
    }
    #[test]
    fn managed_backup_opens_as_copy_and_modified_backup_survives_rotation() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("A.xmind");
        Document::blank().save(&p).unwrap();
        let first = backup_existing_file(&p).unwrap().unwrap();
        let mut a = blank_test_app();
        a.welcome = true;
        a.data_dir = tmp.path().into();
        a.load(first.clone());
        let root = a.doc.root_id();
        assert!(a.path.is_none() && a.dirty());
        a.change(|d| d.rename(&root, "important".into()));
        a.doc.save(&first).unwrap();
        assert_eq!(title(Document::open(&first).unwrap().root()), "important");
        for _ in 0..10 {
            backup_existing_file(&p).unwrap();
        }
        assert!(first.exists(), "manually saved file was deleted");
    }
    #[test]
    fn library_excludes_backup_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("A.xmind");
        Document::blank().save(&p).unwrap();
        backup_existing_file(&p).unwrap();
        assert_eq!(discover_xmind_files([tmp.path().to_owned()]), vec![p]);
    }
    #[test]
    fn discard_on_exit_preserves_tab_order_and_active_file() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = blank_test_app();
        a.welcome = true;
        a.data_dir = tmp.path().into();
        a.session_file = tmp.path().join("last-session.txt");
        for f in ["A.xmind", "B.xmind"] {
            let p = tmp.path().join(f);
            Document::blank().save(&p).unwrap();
            a.load(p);
            let root = a.doc.root_id();
            a.change(|d| d.rename(&root, "edit".into()));
        }
        a.request(Action::Close);
        for _ in 0..2 {
            let act = a.pending.take().unwrap();
            a.perform(act);
        }
        assert!(a.allow_close);
        let mut b = blank_test_app();
        b.welcome = true;
        b.data_dir = tmp.path().into();
        b.session_cache = a.session_cache;
        b.restore_session();
        assert_eq!(b.tabs.len() + 1, 2);
        assert_eq!(b.path, Some(tmp.path().join("B.xmind")));
        assert_eq!(b.tabs[0].path, Some(tmp.path().join("A.xmind")));
    }
    #[test]
    fn markdown_preserves_empty_root_and_unicode_spaces() {
        let mut bad = vec![];
        for t in [
            "",
            "　中文　",
            "ab\n\ncd\n",
            "a\n- abc",
            "a\n## hi",
            "a\n---",
            "a\n&#10;",
            "\t \t",
            "a\n   \nb",
            "a\n\u{a0}b",
            "x\r\ny",
        ] {
            let mut d = Document::blank();
            d.rename(&d.root_id(), t.into()).unwrap();
            let md = export::markdown(&d);
            let got = import::markdown(&md, "test")
                .map(|n| title(n.root()))
                .unwrap_or_else(|_| "ERR".into());
            if got != t {
                bad.push((t, got));
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
    #[test]
    fn corrupt_autosave_is_replaced_in_separate_session() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = blank_test_app();
        a.data_dir = tmp.path().into();
        a.recovery_dir = tmp.path().join("session-review");
        a.paste_text_topics(vec!["unsaved".into()]);
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        let p = a.recovery_dir.join("autosave.xmind");
        assert!(Document::open(&p).is_ok());
        std::fs::write(&p, b"truncated").unwrap();
        a.autosave();
        a.park_current();
        assert!(a.error.is_none());
        assert_eq!(std::fs::read(p).unwrap(), b"truncated");
        assert_eq!(
            Document::open(&a.tabs[0].recovery_dir.join("autosave.xmind"))
                .unwrap()
                .snapshot(),
            a.tabs[0].doc.snapshot()
        );
    }
    #[test]
    fn failed_file_launch_restores_previous_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("session.xmind");
        Document::demo().save(&p).unwrap();
        let mut a = blank_test_app();
        a.welcome = true;
        a.data_dir = tmp.path().into();
        a.session_file = tmp.path().join("last-session.txt");
        a.session_cache = session_text(&p, 1., vec2(7., 8.), &HashSet::new());
        std::fs::write(&a.session_file, &a.session_cache).unwrap();
        a.open_on_startup(tmp.path().join("missing.xmind"));
        assert!(a.error.is_some());
        a.persist_session(true);
        assert_eq!(read_session(&a.session_file).map(|s| s.path), Some(p));
    }
    #[test]
    fn note_draft_is_recoverable_without_committing() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = blank_test_app();
        a.data_dir = tmp.path().into();
        a.recovery_dir = tmp.path().join("session-review");
        a.edit_note();
        a.editor.as_mut().unwrap().1 = "unsaved".into();
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.autosave();
        assert!(a.recovery_dir.join("autosave.xmind").exists());

        assert!(!a.dirty() && a.undo.is_empty());
        let file = a.recovery_dir.join("autosave.xmind");
        let restored = Document::open(&file).unwrap();
        assert_eq!(restored.note(&restored.root_id()), "unsaved");
        a.cancel_editor();
        assert!(!file.exists());
    }
    #[test]
    fn cancel_title_draft_restores_uncommitted_map() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = blank_test_app();
        a.recovery_dir = tmp.path().join("session-title");
        a.paste_text_topics(vec!["first".into()]);
        a.start_edit();
        a.editor.as_mut().unwrap().1 = "draft".into();
        a.autosave_checked(true);
        let file = a.recovery_dir.join("autosave.xmind");
        assert_eq!(
            title(Document::open(&file).unwrap().node(&a.selected).unwrap()),
            "draft"
        );
        a.cancel_editor();
        assert_eq!(
            title(Document::open(&file).unwrap().node(&a.selected).unwrap()),
            "first"
        );
        assert_eq!(a.undo.len(), 1);
    }
    #[test]
    fn cancelling_exit_keeps_previously_declined_tabs_editable() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = blank_test_app();
        a.data_dir = tmp.path().into();
        a.recovery_dir = tmp.path().join("session-1");
        a.paste_text_topics(vec!["one".into()]);
        a.request(Action::New);
        a.paste_text_topics(vec!["two".into()]);
        a.request(Action::Close);
        let action = a.pending.take().unwrap();
        a.perform(action);
        assert!(a.pending.is_some());
        a.cancel_close();
        a.switch_to(1);
        assert_eq!(title(a.doc.node(&a.selected).unwrap()), "two");
        assert!(a.dirty() && !a.allow_close);
    }

    #[test]
    fn invalid_draft_preserves_completed_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = blank_test_app();
        a.recovery_dir = tmp.path().join("session-invalid");
        a.paste_text_topics(vec!["completed".into()]);
        a.edit_note();
        a.editor.as_mut().unwrap().1 = "bad\u{b}".into();
        a.autosave_checked(true);
        let file = a.recovery_dir.join("autosave.xmind");
        let restored = Document::open(&file).unwrap();
        assert_eq!(restored.snapshot(), a.doc.snapshot());
        assert!(restored.note(&a.selected).is_empty());
        assert!(a.status.contains("无法暂存"));
    }
    #[test]
    fn switching_tab_verifies_even_same_size_recovery() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = blank_test_app();
        a.data_dir = tmp.path().into();
        a.recovery_dir = tmp.path().join("session-checked");
        a.paste_text_topics(vec!["important".into()]);
        a.autosave_checked(true);
        let path = a.recovery_dir.join("autosave.xmind");
        let mut changed = std::fs::read(&path).unwrap();
        changed[0] ^= 1;
        std::fs::write(&path, &changed).unwrap();
        a.request(Action::New);
        assert_eq!(std::fs::read(path).unwrap(), changed);
        let original = &a.tabs[0];
        assert_eq!(
            Document::open(&original.recovery_dir.join("autosave.xmind"))
                .unwrap()
                .snapshot(),
            original.doc.snapshot()
        );
    }

    #[test]
    fn invalid_editor_content_still_protects_newer_completed_changes() {
        let temp = tempfile::tempdir().unwrap();
        let mut a = blank_test_app();
        a.recovery_dir = temp.path().join("session-editor");
        a.paste_text_topics(vec!["first".into()]);
        a.autosave_checked(true);
        a.paste_text_topics(vec!["second".into()]);
        a.edit_note();
        a.editor.as_mut().unwrap().1 = "bad\u{b}".into();
        a.autosave_checked(true);
        let file = a.recovery_dir.join("autosave.xmind");
        assert_eq!(Document::open(&file).unwrap().snapshot(), a.doc.snapshot());
        a.editor.as_mut().unwrap().1 = "good".into();
        a.autosave_checked(true);
        a.editor.as_mut().unwrap().1 = "bad\u{b}".into();
        a.autosave_checked(true);
        assert_eq!(Document::open(&file).unwrap().note(&a.selected), "good");
    }
    #[test]
    fn cancel_after_failed_draft_write_removes_previous_owned_copy() {
        let temp = tempfile::tempdir().unwrap();
        let mut a = blank_test_app();
        a.recovery_dir = temp.path().join("session-cancel");
        a.edit_note();
        a.editor.as_mut().unwrap().1 = "old draft".into();
        a.autosave_checked(true);
        let file = a.recovery_dir.join("autosave.xmind");
        assert!(file.is_file());
        // 模拟后一次写入失败，磁盘上的上次草稿仍归当前会话所有。
        a.autosaved.clear();
        a.cancel_editor();
        assert!(!file.exists());
    }
    #[test]
    fn ordinary_file_in_backup_folder_is_not_a_generated_backup() {
        let folder = Path::new(BACKUP_FOLDER);
        assert!(!managed_backup(&folder.join("RustXmind-project.xmind")));
        assert!(managed_backup(
            &folder.join("rustxmind-auto-Test-100.xmind")
        ));
        assert!(managed_backup(&folder.join("rustxmind-v2-100-0-A.xmind")));
    }
    fn isolated_workspace(dir: &Path) -> MindApp {
        let mut a = blank_test_app();
        a.data_dir = dir.into();
        a.session_file = dir.join("last-session.txt");
        a.recovery_dir = dir.join("session-check");
        a
    }
    #[test]
    fn tab_switch_restores_multiple_selection() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(tmp.path());
        a.paste_text_topics(vec!["one".into(), "two".into()]);
        let ids = a.doc.snapshot().topics;
        a.selected = ids[1].0.clone();
        a.select_topic(ids[2].0.clone(), Modifiers::CTRL);
        assert_eq!(a.selection_roots().unwrap().len(), 2);
        a.request(Action::New);
        a.switch_to(0);
        assert_eq!(a.selection_roots().unwrap().len(), 2);
    }
    #[test]
    fn long_filename_can_be_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(tmp.path());
        a.welcome = true;
        let path = tmp.path().join(format!("{}.xmind", "a".repeat(206)));
        Document::blank().save(&path).unwrap();
        a.load(path.clone());
        assert_eq!(a.path, Some(path.clone()));
        a.paste_text_topics(vec!["one".into()]);
        assert!(a.save(false), "{:?}", a.error);
        assert_eq!(Document::open(&path).unwrap().snapshot(), a.doc.snapshot());
        let backup = backup_existing_file(&path).unwrap().unwrap();
        assert!(managed_backup(&backup));
        assert!(backup.file_name().unwrap().to_string_lossy().len() <= 255);
    }
    #[test]
    fn launching_backup_preserves_previous_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(tmp.path());
        a.welcome = true;
        let p = tmp.path().join("doc.xmind");
        Document::demo().save(&p).unwrap();
        let backup = backup_existing_file(&p).unwrap().unwrap();
        let second = tmp.path().join("other.xmind");
        Document::blank().save(&second).unwrap();
        a.session_cache = format!(
            "{}0\n{}\n",
            session_text(&p, 1., Vec2::ZERO, &HashSet::new()),
            hex_encode(&session_text(&second, 1., Vec2::ZERO, &HashSet::new()))
        );
        std::fs::write(&a.session_file, &a.session_cache).unwrap();
        a.open_on_startup(backup);
        assert_eq!(a.tabs.len(), 2);
        assert!(a.dirty());
        a.persist_session(true);
        assert_eq!(read_session(&a.session_file).map(|s| s.path), Some(p));
    }
    #[test]
    fn invalid_recovery_skipped_without_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(tmp.path());
        a.paste_text_topics(vec!["one".into()]);
        a.autosave_checked(true);
        let old = a.recovery_dir.join("autosave.xmind");
        std::fs::write(&old, b"invalid").unwrap();
        a.autosave_checked(true);
        assert!(Document::open(&a.recovery_dir.join("autosave.xmind")).is_ok());
        drop(a);
        let items = recovery_candidates(tmp.path());
        assert_eq!(items.len(), 1);
        assert_eq!(std::fs::read(old).unwrap(), b"invalid");
        assert!(items.iter().all(|p| Document::open(p).is_ok()), "{items:?}");
    }
    #[test]
    fn folding_does_not_delay_autosave() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(tmp.path());
        a.paste_text_topics(vec!["one".into()]);
        a.last_change = Instant::now() - Duration::from_secs(3);
        a.toggle(a.doc.root_id());
        a.autosave();
        assert!(a.recovery_dir.join("autosave.xmind").is_file());
    }
    #[test]
    fn leaving_focus_restores_expanded_root() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(tmp.path());
        a.paste_text_topics(vec!["one".into(), " child".into()]);
        let key = a.selected.clone();
        a.toggle_branch();
        a.toggle(key.clone());
        a.persist_session(true);
        a.toggle_branch();
        assert!(!a.closed.contains(&key));
    }
    #[test]
    fn reopening_file_activates_dirty_tab() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(tmp.path());
        a.welcome = true;
        let p = tmp.path().join("A.xmind");
        Document::blank().save(&p).unwrap();
        a.load(p.clone());
        a.paste_text_topics(vec!["one".into()]);
        a.request(Action::New);
        a.load(p);
        assert_eq!(a.tabs.len(), 1);
        assert!(a.dirty());
    }

    #[test]
    fn outline_launch_keeps_existing_session() {
        for (name, raw) in [
            ("map.md", "- topic"),
            ("map.MARKDOWN", "- topic"),
            (
                "map.opml",
                r#"<opml><body><outline text="topic"/></body></opml>"#,
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let mut a = isolated_workspace(tmp.path());
            a.welcome = true;
            let p = tmp.path().join("doc.xmind");
            Document::demo().save(&p).unwrap();
            a.session_cache = session_text(&p, 1.5, vec2(3., 4.), &HashSet::new());
            let import = tmp.path().join(name);
            std::fs::write(&import, raw).unwrap();
            a.open_on_startup(import);
            assert!(a.dirty() && a.path.is_none());
            assert_eq!(a.tabs.len(), 1);
            assert_eq!(a.tabs[0].path.as_ref(), Some(&p));
            assert_eq!(a.tabs[0].zoom, 1.5);
            a.persist_session(true);
            assert_eq!(parse_session(&a.session_cache).unwrap().path, p);
        }
    }
    #[test]
    fn explicit_recovery_removes_only_matching_prompts() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(tmp.path());
        a.welcome = true;
        let mut copies = vec![];
        for name in ["session-first", "session-other", "session-last"] {
            let dir = tmp.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join("autosave.xmind");
            Document::blank().save(&p).unwrap();
            copies.push(p);
        }
        a.recover = Some(copies[0].clone());
        a.more_recoveries = copies[1..].to_vec();
        a.open_on_startup(copies[1].clone());
        assert!(a.dirty());
        assert_eq!(a.recover.as_ref(), Some(&copies[0]));
        assert_eq!(a.more_recoveries, &copies[2..]);
        a.load(copies[0].clone());
        assert_eq!(a.recover.as_ref(), Some(&copies[2]));
        assert!(a.more_recoveries.is_empty());
        a.load(copies[2].clone());
        assert!(a.recover.is_none());
        assert!(copies.iter().all(|p| p.exists()));
    }
    #[test]
    fn failed_recovery_keeps_prompt() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(tmp.path());
        a.welcome = true;
        let dir = tmp.path().join("session-locked");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("autosave.xmind");
        Document::blank().save(&p).unwrap();
        let _lock = lock_recovery(&dir).unwrap();
        a.recover = Some(p.clone());
        a.open_on_startup(p.clone());
        assert!(a.error.is_some());
        assert_eq!(a.recover, Some(p));
    }
    #[test]
    fn legacy_backup_remains_pending_until_copy_opens() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(tmp.path());
        a.welcome = true;
        let dir = tmp.path().join(BACKUP_FOLDER);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("rustxmind-v2-123-1-A.xmind");
        a.session_cache = session_text(&p, 1.4, vec2(7., 11.), &HashSet::new());
        a.restore_session();
        a.persist_session(true);
        assert_eq!(a.unavailable.len(), 1);
        a.load(p.clone());
        assert!(a.error.take().is_some());
        assert_eq!(a.unavailable.len(), 1);
        Document::demo().save(&p).unwrap();
        let before = std::fs::read(&p).unwrap();
        a.restore_session();
        assert_eq!(a.unavailable.len(), 1);
        a.prepare_explicit_open(&tmp.path().join("other.xmind"));
        assert_eq!(a.unavailable.len(), 1);
        a.load(p.clone());
        assert!(a.dirty() && a.path.is_none());
        assert!(a.unavailable.is_empty());
        assert_eq!(a.zoom, 1.4);
        assert_eq!(a.pan, vec2(7., 11.));
        assert_eq!(std::fs::read(p).unwrap(), before);
    }
    #[test]
    fn direct_launch_restores_the_same_view_as_session_startup() {
        let temp = tempfile::tempdir().unwrap();
        let p = temp.path().join("previous.xmind");
        let d = Document::demo();
        let key = d.root_id();
        d.save(&p).unwrap();
        let mut first = isolated_workspace(temp.path());
        first.welcome = true;
        first.load(p.clone());
        first.zoom = 1.75;
        first.pan = vec2(21., 12.);
        first.toggle(key.clone());
        let other = temp.path().join("other.xmind");
        Document::blank().save(&other).unwrap();
        first.load(other.clone());
        first.persist_session(true);
        for direct in [false, true] {
            let mut b = isolated_workspace(temp.path());
            b.welcome = true;
            b.session_cache = std::fs::read_to_string(&b.session_file).unwrap();
            if direct {
                b.open_on_startup(p.clone());
                assert!(b.tabs.is_empty() && b.unavailable.is_empty());
            } else {
                b.restore_session();
                assert_eq!(b.path.as_ref(), Some(&other));
                b.switch_to(0);
            }
            assert!(!b.fit);
            assert_eq!(b.path.as_ref(), Some(&p));
            assert!(
                b.zoom == 1.75 && b.closed.contains(&key) && b.pan == vec2(21., 12.),
                "direct={direct} zoom={} pan={:?} folded={}",
                b.zoom,
                b.pan,
                b.closed.contains(&key)
            );
        }
    }
    #[test]
    fn last_window_to_exit_restores_its_session() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("A.xmind");
        let b = temp.path().join("B.xmind");
        let mut first = isolated_workspace(temp.path());
        first.welcome = true;
        let mut second = isolated_workspace(temp.path());
        second.welcome = true;
        Document::blank().save(&a).unwrap();
        Document::blank().save(&b).unwrap();
        first.load(a.clone());
        first.persist_session(true);
        second.open_on_startup(b.clone());
        second.request(Action::Close);
        assert!(second.allow_close);
        assert_eq!(read_session(&first.session_file).unwrap().path, b);
        first.last_session_write = Instant::now() - Duration::from_secs(2);
        first.persist_session(false);
        assert_eq!(read_session(&first.session_file).unwrap().path, b);
        first.request(Action::Close);
        assert!(first.allow_close);
        assert_eq!(read_session(&first.session_file).unwrap().path, a);
    }
    #[test]
    fn restore_reserves_last_slot_for_active_file() {
        let t = tempfile::tempdir().unwrap();
        let mut a = isolated_workspace(t.path());
        a.welcome = true;
        for i in 0..33 {
            let p = t.path().join(format!("{i}.xmind"));
            Document::blank().save(&p).unwrap();
            a.load(p);
        }
        a.persist_session(true);
        let mut b = isolated_workspace(t.path());
        b.welcome = true;
        b.session_cache = a.session_cache.clone();
        b.restore_session();
        assert_eq!(b.tabs.len(), 31);
        assert_eq!(b.unavailable.len(), 1);
        assert_eq!(b.path, a.path);
        assert_eq!(b.unavailable[0].path, t.path().join("31.xmind"));
        std::fs::remove_file(t.path().join("32.xmind")).unwrap();
        let mut c = isolated_workspace(t.path());
        c.welcome = true;
        c.session_cache = a.session_cache.clone();
        c.restore_session();
        assert_eq!(c.tabs.len(), 31);
        assert_eq!(c.unavailable.len(), 1);
        assert_eq!(c.unavailable[0].path, t.path().join("32.xmind"));
    }
}
