use anyhow::Context as AnyhowContext;
use eframe::egui::{self, epaint::CubicBezierShape, *};
use rust_xmind::{
    document::{title, topics, Document},
    export,
    layout::{self, Box2, Layout, Typography, COLORS},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
const INK: Color32 = Color32::from_rgb(43, 51, 77);
const MUTED: Color32 = Color32::from_rgb(137, 145, 166);
const ACCENT: Color32 = Color32::from_rgb(99, 111, 223);
const BG: Color32 = Color32::from_rgb(248, 249, 252);
#[derive(Clone)]
enum Action {
    New,
    Open,
    Load(PathBuf),
    Demo,
    Close,
}

#[derive(Clone)]
struct ClipboardBranch {
    source: Document,
    id: String,
    cut: bool,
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
fn read_session(file: &Path) -> Option<SavedSession> {
    let text = std::fs::read_to_string(file).ok()?;
    let mut lines = text.lines();
    if lines.next()? != "1" {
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
        .map(str::to_owned)
        .collect();
    Some(SavedSession {
        path,
        zoom,
        pan: vec2(x, y),
        closed,
    })
}
fn session_text(path: &Path, zoom: f32, pan: Vec2, closed: &HashSet<String>) -> String {
    let mut ids: Vec<_> = closed.iter().cloned().collect();
    ids.sort();
    format!(
        "1\n{}\n{zoom:.5}\n{:.3}\n{:.3}\n{}\n",
        hex_encode(&path.to_string_lossy()),
        pan.x,
        pan.y,
        ids.join(",")
    )
}
fn backup_existing_file(path: &Path) -> anyhow::Result<Option<PathBuf>> {
    if !path.is_file() {
        return Ok(None);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let folder = parent.join("RustXmind Backups");
    std::fs::create_dir_all(&folder)
        .with_context(|| format!("无法创建备份文件夹 {}", folder.display()))?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("导图");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("xmind");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut index = 0;
    let backup = loop {
        let suffix = if index == 0 {
            String::new()
        } else {
            format!("-{index}")
        };
        let candidate = folder.join(format!("rustxmind-auto-{stem}-{stamp}{suffix}.{ext}"));
        if !candidate.exists() {
            break candidate;
        }
        index += 1;
    };
    let bytes = std::fs::read(path)
        .with_context(|| format!("无法读取原文件以创建备份：{}", path.display()))?;
    rust_xmind::document::atomic_write(&backup, &bytes)
        .with_context(|| format!("原文件尚未覆盖，备份失败：{}", backup.display()))?;
    let prefix = format!("rustxmind-auto-{stem}-");
    let suffix = format!(".{ext}");
    let mut versions = Vec::<(u64, u64, PathBuf)>::new();
    if let Ok(entries) = std::fs::read_dir(&folder) {
        for entry in entries.flatten() {
            let candidate = entry.path();
            if !candidate.is_file() {
                continue;
            }
            let Some(name) = candidate.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(tail) = name
                .strip_prefix(&prefix)
                .and_then(|s| s.strip_suffix(&suffix))
            else {
                continue;
            };
            let mut parts = tail.split('-');
            let Some(time) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
                continue;
            };
            let number = parts
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            if parts.next().is_none() {
                versions.push((time, number, candidate));
            }
        }
    }
    versions.sort_by_key(|(time, number, _)| (*time, *number));
    let keep_from = versions.len().saturating_sub(10);
    for (_, _, old) in versions.into_iter().take(keep_from) {
        let _ = std::fs::remove_file(old);
    }
    Ok(Some(backup))
}
pub struct MindApp {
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
    search_index: usize,
    focus: Option<String>,
    editor: Option<(String, String)>,
    editor_focus: bool,
    pending: Option<Action>,
    allow_close: bool,
    error: Option<String>,
    status: String,
    images: HashMap<String, TextureHandle>,
    drag: Option<String>,
    clipboard: Option<ClipboardBranch>,
    files: Vec<PathBuf>,
    session_file: PathBuf,
    session_cache: String,
    last_session_write: Instant,
    last_change: Instant,
    autosaved: Vec<u8>,
    recovery_dir: PathBuf,
    recover: Option<PathBuf>,
    help: bool,
    preview: Option<PathBuf>,
    preview_frame: usize,
}
impl MindApp {
    pub fn new(cc: &eframe::CreationContext<'_>, font: Typography, path: Option<PathBuf>) -> Self {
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
        let saved = doc.xml.bytes();
        let layout = layout::compute(&doc, &font, &HashSet::new());
        let base = std::env::var_os("RUSTXMIND_DATA_DIR")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("RustXMind"))
            })
            .unwrap_or_else(|| std::env::temp_dir().join("RustXMind"));
        let recover = std::fs::read_dir(&base)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path().join("autosave.xmind"))
            .filter(|p| p.exists())
            .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        let recovery_dir = base.join(format!(
            "session-{}-{}",
            std::process::id(),
            rust_xmind::document::id()
        ));
        let session_file = base.join("last-session.txt");
        let session_cache = std::fs::read_to_string(&session_file).unwrap_or_default();
        let session = read_session(&session_file);
        let startup_path = path.or_else(|| {
            session
                .as_ref()
                .map(|s| s.path.clone())
                .filter(|p| p.is_file())
        });
        let mut app = Self {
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
            search_index: 0,
            focus: None,
            editor: None,
            editor_focus: false,
            pending: None,
            allow_close: false,
            error: None,
            status: "所有想法，只保存在你的电脑上".into(),
            images: HashMap::new(),
            drag: None,
            clipboard: None,
            files: library_files(),
            session_file,
            session_cache,
            last_session_write: Instant::now(),
            last_change: Instant::now(),
            autosaved: vec![],
            recovery_dir,
            recover,
            help: false,
            preview: std::env::args().find_map(|a| a.strip_prefix("--preview=").map(PathBuf::from)),
            preview_frame: 0,
        };
        if let Some(p) = startup_path {
            app.load(p)
        }
        if let Some(s) = session {
            if app.path.as_ref() == Some(&s.path) {
                app.zoom = s.zoom;
                app.pan = s.pan;
                app.closed = s
                    .closed
                    .into_iter()
                    .filter(|id| app.doc.node(id).is_some())
                    .collect();
                app.rebuild();
                app.fit = false;
            }
        }
        if app.preview.is_some() {
            app.replace(Document::demo(), None, false);
            app.saved = app.doc.xml.bytes();
            app.recover = None;
            if std::env::args().any(|a| a == "--welcome") {
                app.welcome = true;
            }
        }
        app
    }
    fn dirty(&self) -> bool {
        !self.welcome && self.doc.xml.bytes() != self.saved
    }
    fn rebuild(&mut self) {
        self.layout = layout::compute(&self.doc, &self.font, &self.closed);
        self.last_change = Instant::now();
        if self.doc.node(&self.selected).is_none() {
            self.selected = self.doc.root_id();
        }
    }
    fn change(&mut self, f: impl FnOnce(&mut Document) -> anyhow::Result<()>) {
        let old = self.doc.clone();
        match f(&mut self.doc) {
            Ok(()) => {
                if old.xml != self.doc.xml {
                    self.undo.push(old);
                    if self.undo.len() > 100 {
                        self.undo.remove(0);
                    }
                    self.redo.clear();
                    self.rebuild();
                    self.status = "更改将在 2 秒后自动暂存".into();
                }
            }
            Err(e) => {
                self.doc = old;
                self.error = Some(e.to_string())
            }
        }
    }
    fn undo(&mut self) {
        if let Some(d) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.doc, d));
            self.rebuild();
        }
    }
    fn redo(&mut self) {
        if let Some(d) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.doc, d));
            self.rebuild();
        }
    }
    fn replace(&mut self, doc: Document, path: Option<PathBuf>, unsaved: bool) {
        self.clear_recovery();
        if let Some(p) = path.as_ref() {
            self.files.retain(|old| old != p);
            self.files.insert(0, p.clone());
            self.files.truncate(16);
        }
        self.doc = doc;
        self.path = path;
        self.saved = if unsaved {
            vec![]
        } else {
            self.doc.xml.bytes()
        };
        self.welcome = false;
        self.selected = self.doc.root_id();
        self.closed.clear();
        self.undo.clear();
        self.redo.clear();
        self.images.clear();
        self.editor = None;
        self.search.clear();
        self.autosaved.clear();
        self.rebuild();
        self.fit = true;
        self.status = "Tab 子主题 · Enter 同级 · 双击编辑 · 拖动调整结构".into();
    }
    fn load(&mut self, p: PathBuf) {
        match Document::open(&p) {
            Ok(d) => self.replace(d, Some(p), false),
            Err(e) => self.error = Some(format!("打开失败\n{e:#}")),
        }
    }
    fn request(&mut self, a: Action) {
        self.commit_editor();
        if self.dirty() {
            self.pending = Some(a)
        } else {
            self.perform(a)
        }
    }
    fn perform(&mut self, a: Action) {
        match a {
            Action::New => self.replace(Document::blank(), None, true),
            Action::Demo => self.replace(Document::demo(), None, true),
            Action::Open => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("XMind 8 导图", &["xmind"])
                    .pick_file()
                {
                    self.load(p)
                }
            }
            Action::Load(p) => self.load(p),
            Action::Close => {
                self.clear_recovery();
                self.persist_session(true);
                self.allow_close = true;
            }
        }
    }
    fn save(&mut self, as_new: bool) -> bool {
        self.commit_editor();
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
            let same_file = self.path.as_ref() == Some(&p);
            let backup = if p.is_file() && (!same_file || self.dirty()) {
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
            match self.doc.save(&p) {
                Ok(()) => {
                    self.saved = self.doc.xml.bytes();
                    self.path = Some(p.clone());
                    self.clear_recovery();
                    self.status = if let Some(backup) = backup {
                        format!("已保存；原文件备份在 {}", backup.display())
                    } else {
                        format!("已保存到 {}", p.display())
                    };
                    self.files.retain(|old| old != &p);
                    self.files.insert(0, p);
                    self.files.truncate(16);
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
            self.editor = Some((self.selected.clone(), title(n)));
            self.editor_focus = true;
        }
    }
    fn commit_editor(&mut self) {
        if let Some((id, t)) = self.editor.take() {
            self.change(|d| d.rename(&id, t));
        }
    }
    fn add(&mut self, sibling: bool) {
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
    fn selected_is_attached(&self) -> bool {
        if self.selected == self.doc.root_id() {
            return true;
        }
        self.doc
            .parent(&self.selected)
            .map(|p| {
                topics(self.doc.node(&p).unwrap(), "attached")
                    .iter()
                    .any(|n| n.attr("id") == Some(self.selected.as_str()))
            })
            .unwrap_or(false)
    }
    fn copy_branch(&mut self, cut: bool) {
        let id = self.selected.clone();
        if !self.selected_is_attached() || (cut && id == self.doc.root_id()) {
            self.status = "中心主题不能剪切，概要主题不能单独复制".into();
            return;
        }
        let clip = ClipboardBranch {
            source: self.doc.clone(),
            id: id.clone(),
            cut,
        };
        if cut {
            let before = self.doc.xml.bytes();
            self.change(|d| d.delete(&id));
            if self.doc.xml.bytes() != before {
                self.clipboard = Some(clip);
                self.status = "分支已剪切，可在目标主题上按 Ctrl+V 粘贴".into();
            }
        } else {
            self.clipboard = Some(clip);
            self.status = "分支已复制，可在目标主题上按 Ctrl+V 粘贴".into();
        }
    }
    fn paste_branch(&mut self) {
        let Some(clip) = self.clipboard.clone() else {
            self.status = "剪贴板中没有分支".into();
            return;
        };
        let Some(branch) = clip.source.node(&clip.id).cloned() else {
            self.status = "剪贴板中的分支已经失效".into();
            return;
        };
        let parent = self.selected.clone();
        let mut inserted = None;
        self.change(|d| {
            inserted = Some(d.paste_branch(&parent, branch, &clip.source.entries)?);
            Ok(())
        });
        if let Some(id) = inserted.filter(|id| self.doc.node(id).is_some()) {
            self.selected = id.clone();
            self.closed.remove(&parent);
            if clip.cut {
                self.clipboard = None;
            }
            self.rebuild();
            self.status = "分支已粘贴，包含的图片也已保留".into();
        }
    }
    fn delete(&mut self) {
        if !self.selected_is_attached() || self.selected == self.doc.root_id() {
            return;
        }
        let id = self.selected.clone();
        self.change(|d| d.delete(&id));
    }
    fn toggle(&mut self, id: String) {
        if !self.closed.remove(&id) {
            self.closed.insert(id);
        }
        self.rebuild();
    }
    fn fold_all(&mut self, fold: bool) {
        self.closed.clear();
        if fold {
            self.closed.extend(
                topics(self.doc.root(), "attached")
                    .iter()
                    .filter_map(|e| e.attr("id").map(str::to_owned)),
            );
        }
        self.rebuild();
        self.fit = true;
    }
    fn move_order(&mut self, delta: isize) {
        let id = self.selected.clone();
        if let Some(parent) = self.doc.parent(&id) {
            let kids = topics(self.doc.node(&parent).unwrap(), "attached");
            if let Some(i) = kids.iter().position(|n| n.attr("id") == Some(&id)) {
                let j = (i as isize + delta).clamp(0, kids.len() as isize - 1) as usize;
                self.change(|d| d.move_node(&id, &parent, j));
            }
        }
    }
    fn search_results(&self) -> Vec<(String, String)> {
        if self.search.is_empty() {
            return vec![];
        }
        let q = self.search.to_lowercase();
        self.doc
            .snapshot()
            .topics
            .into_iter()
            .filter(|(_, t, _)| t.to_lowercase().contains(&q))
            .map(|(id, t, _)| (id, t))
            .collect()
    }
    fn locate(&mut self, id: String) {
        let mut cur = id.clone();
        while let Some(p) = self.doc.parent(&cur) {
            self.closed.remove(&p);
            cur = p;
        }
        self.selected = id.clone();
        self.rebuild();
        self.focus = Some(id);
    }
    fn clear_recovery(&self) {
        let _ = std::fs::remove_file(self.recovery_dir.join("autosave.xmind"));
        let _ = std::fs::remove_dir(&self.recovery_dir);
    }
    fn persist_session(&mut self, force: bool) {
        if !force && self.last_session_write.elapsed() < Duration::from_millis(800) {
            return;
        }
        self.last_session_write = Instant::now();
        let Some(path) = self.path.as_deref() else {
            return;
        };
        let text = session_text(path, self.zoom, self.pan, &self.closed);
        if text == self.session_cache {
            return;
        }
        match rust_xmind::document::atomic_write(&self.session_file, text.as_bytes()) {
            Ok(()) => self.session_cache = text,
            Err(e) => self.status = format!("无法保存上次工作位置：{e}"),
        }
    }
    fn autosave(&mut self) {
        if !self.dirty() && !self.autosaved.is_empty() {
            self.clear_recovery();
            self.autosaved.clear();
        }
        if self.dirty() && self.last_change.elapsed() > Duration::from_secs(2) {
            let xml = self.doc.xml.bytes();
            if xml != self.autosaved {
                let result = std::fs::create_dir_all(&self.recovery_dir)
                    .map_err(anyhow::Error::from)
                    .and_then(|_| self.doc.save(&self.recovery_dir.join("autosave.xmind")));
                match result {
                    Ok(()) => {
                        self.autosaved = xml;
                        self.status = "已自动暂存 · Ctrl+S 保存到文件".into();
                    }
                    Err(e) => {
                        self.status = format!("自动暂存失败：{e}，请及时手动保存");
                        self.last_change = Instant::now();
                    }
                }
            }
        }
    }
    fn shortcuts(&mut self, ctx: &Context) {
        if self.pending.is_some() || self.error.is_some() {
            return;
        }
        let ctrl = ctx.input(|i| i.modifiers.command);
        let shift = ctx.input(|i| i.modifiers.shift);
        if ctrl && ctx.input(|i| i.key_pressed(Key::S)) && !self.welcome {
            self.save(shift);
        }
        if self.editor.is_some() || ctx.wants_keyboard_input() {
            return;
        }
        if ctrl {
            if !self.welcome && ctx.input(|i| i.key_pressed(Key::C)) {
                self.copy_branch(false);
            }
            if !self.welcome && ctx.input(|i| i.key_pressed(Key::X)) {
                self.copy_branch(true);
            }
            if !self.welcome && ctx.input(|i| i.key_pressed(Key::V)) {
                self.paste_branch();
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
            if ctx.input(|i| i.key_pressed(Key::Delete)) {
                self.delete()
            }
            if ctx.input(|i| i.key_pressed(Key::Space)) {
                self.toggle(self.selected.clone())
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
                                    if self.dirty() { "  ·" } else { "" }
                                ))
                                .strong(),
                            );
                            ui.label(
                                RichText::new(if self.dirty() {
                                    "有未保存的修改"
                                } else {
                                    "已保存 · 本地文件"
                                })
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
                            .on_hover_text("Ctrl+S")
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
                        if ui.button("打开文件").on_hover_text("Ctrl+O").clicked() {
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
                ui.add_space(4.);
                let files = self.files.clone();
                ScrollArea::vertical().max_height(285.).show(ui, |ui| {
                    for p in files {
                        let selected = self.path.as_ref() == Some(&p);
                        let name = p.file_stem().unwrap_or_default().to_string_lossy();
                        let r = ui.add_sized(
                            [186., 34.],
                            SelectableLabel::new(selected, format!("◇   {name}")),
                        );
                        if r.on_hover_text(p.display().to_string()).clicked() {
                            self.request(Action::Load(p));
                        }
                    }
                    if self.files.is_empty() {
                        ui.label(
                            RichText::new("打开一份 .xmind\n开始整理你的想法")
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
                if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
                    response.request_focus();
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
                        .on_hover_text("撤销 Ctrl+Z")
                        .clicked()
                    {
                        self.undo()
                    }
                    if ui
                        .add_enabled(!self.redo.is_empty(), Button::new("重做"))
                        .on_hover_text("重做 Ctrl+Y")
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
                    ui.menu_button("更多", |ui| {
                        if ui.button("复制整条分支    Ctrl+C").clicked() {
                            self.copy_branch(false);
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(
                                self.selected != self.doc.root_id() && self.selected_is_attached(),
                                Button::new("剪切整条分支    Ctrl+X"),
                            )
                            .clicked()
                        {
                            self.copy_branch(true);
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(
                                self.clipboard.is_some(),
                                Button::new("粘贴为子主题    Ctrl+V"),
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
                        if ui.button("适应窗口").on_hover_text("Ctrl+0").clicked() {
                            self.fit = true
                        }
                        if ui.button("＋").on_hover_text("放大 · Ctrl+滚轮").clicked() {
                            self.zoom = (self.zoom * 1.15).min(3.)
                        }
                        ui.label(
                            RichText::new(format!("{:.0}%", self.zoom * 100.))
                                .size(12.)
                                .color(MUTED),
                        );
                        if ui.button("－").on_hover_text("缩小 · Ctrl+滚轮").clicked() {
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
                RichText::new("打开熟悉的 XMind 文件，让思路重新连接。")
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
        let blocked = self.editor.is_some()
            || self.pending.is_some()
            || self.error.is_some()
            || self.recover.is_some();
        if !blocked {
            // egui/winit reports Ctrl+wheel as Event::Zoom, not as raw_scroll_delta.
            // Node widgets overlap this full-canvas response, so use the pointer position
            // to keep wheel zoom working when the cursor is directly over a topic.
            let (scroll, event_zoom, pointer) =
                ui.input(|i| (i.raw_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
            let factor = if (event_zoom - 1.).abs() > f32::EPSILON {
                event_zoom
            } else {
                (scroll * 0.002).exp()
            };
            if let Some(pos) = pointer.filter(|p| viewport.contains(*p)) {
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
            let selected = n.id == self.selected;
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
                    1.,
                    if selected {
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
            if let Some((path, b)) = &n.image {
                if !self.images.contains_key(path) {
                    if let Some(bytes) = self.doc.entries.get(path) {
                        if let Ok(img) = image::load_from_memory(bytes) {
                            let img = img.to_rgba8();
                            let col = ColorImage::from_rgba_unmultiplied(
                                [img.width() as usize, img.height() as usize],
                                img.as_raw(),
                            );
                            self.images.insert(
                                path.clone(),
                                ui.ctx().load_texture(path, col, TextureOptions::LINEAR),
                            );
                        }
                    }
                }
                if let Some(tex) = self.images.get(path) {
                    painter.image(
                        tex.id(),
                        map(*b),
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                }
            }
            if !blocked {
                let response = ui.interact(r, Id::new(("node", &n.id)), Sense::click_and_drag());
                if response.clicked() {
                    self.selected = n.id.clone();
                }
                if response.double_clicked() {
                    self.selected = n.id.clone();
                    edit = true;
                }
                if response.drag_started() {
                    self.drag = Some(n.id.clone());
                    self.selected = n.id.clone();
                }
                response.context_menu(|ui| {
                    self.selected = n.id.clone();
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
                    if ui.button("复制整条分支    Ctrl+C").clicked() {
                        self.copy_branch(false);
                        ui.close_menu()
                    }
                    let can_cut =
                        self.selected != self.doc.root_id() && self.selected_is_attached();
                    if ui
                        .add_enabled(can_cut, Button::new("剪切整条分支    Ctrl+X"))
                        .clicked()
                    {
                        self.copy_branch(true);
                        ui.close_menu()
                    }
                    if ui
                        .add_enabled(
                            self.clipboard.is_some(),
                            Button::new("粘贴为子主题    Ctrl+V"),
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
                    let can_delete =
                        self.selected != self.doc.root_id() && self.selected_is_attached();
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
                        let mode = if pos.y < r.top() + r.height() * 0.25 {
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
        if let Some(drag) = self.drag.clone() {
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
                        self.closed.remove(&id);
                        self.rebuild();
                    } else if let Some(parent) = self.doc.parent(&id) {
                        let ids: Vec<String> = topics(self.doc.node(&parent).unwrap(), "attached")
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
        if self.editor.is_some() {
            let mut apply = false;
            let mut cancel = false;
            Window::new("编辑主题")
                .id(Id::new("edit"))
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .default_width(460.)
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new("保留换行、空格和每一个细节。")
                            .size(12.)
                            .color(MUTED),
                    );
                    let (_, text) = self.editor.as_mut().unwrap();
                    let response = ui.add_sized(
                        [440., 160.],
                        TextEdit::multiline(text)
                            .font(FontId::proportional(17.))
                            .desired_width(f32::INFINITY),
                    );
                    if self.editor_focus {
                        response.request_focus();
                        self.editor_focus = false;
                    }
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Ctrl+Enter 确认 · Esc 取消")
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
                self.editor = None
            } else if apply {
                self.commit_editor();
            }
        }
        if self.pending.is_some() {
            let mut choice = 0;
            Window::new("保存这次的想法？")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("这份导图还有未保存的修改。");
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
                self.clear_recovery();
                self.perform(a);
            } else if choice == 3 {
                self.pending = None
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
                match Document::open(&path) {
                    Ok(d) => {
                        self.replace(d, None, true);
                        self.status = "已恢复，请另存为文件".into();
                        // Keep the previous recovery copy as a backup until it has been saved.
                    }
                    Err(e) => self.error = Some(format!("恢复失败：{e}")),
                }
                self.recover = None;
            } else if choice == 2 {
                self.recover = None;
            }
        }
        if self.help {
            Window::new("让思路流动起来").open(&mut self.help).collapsible(false).default_width(460.).show(ctx,|ui|{for (k,v) in [("Tab / Enter","添加子主题 / 同级主题"),("双击 / F2","编辑主题，Enter 换行，Ctrl+Enter 完成"),("Delete","删除选中主题及子树"),("拖动主题","中央改父级，上下边缘调整顺序"),("Alt+↑ / Alt+↓","同级主题上移 / 下移"),("Space / + − 圆钮","折叠或展开分支"),("拖动空白 / Ctrl+滚轮","平移画布 / 缩放"),("Ctrl+0 / Ctrl+F","适应窗口 / 搜索主题"),("Ctrl+Z / Ctrl+Y","撤销 / 重做"),("Ctrl+C / X / V","复制、剪切和粘贴整条分支"),("Ctrl+S / Ctrl+Shift+S","保存 / 另存为（覆盖前自动备份）"),("Ctrl+N / Ctrl+O","新建 / 打开")]{ui.horizontal(|ui|{ui.add_sized([170.,22.],Label::new(RichText::new(k).strong()));ui.label(v);});}ui.separator();ui.label("支持 XMind 8 单画布文件。节点右键菜单可复制、剪切和粘贴整条分支；覆盖保存前在同目录创建备份；下次启动恢复最近文件、缩放和折叠状态。Ctrl+滚轮缩放（也可直接滚轮），并以鼠标位置为缩放中心。PNG 导出包含整张导图，自动展开所有分支。概要与外框覆盖的主题需保持连续。");});
        }
    }
}
impl eframe::App for MindApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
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
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            self.commit_editor();
            if self.dirty() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.pending = Some(Action::Close);
            } else {
                self.clear_recovery();
                self.persist_session(true);
            }
        }
        if self.allow_close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        self.shortcuts(ctx);
        self.header(ctx);
        TopBottomPanel::bottom("status")
            .exact_height(32.)
            .frame(
                Frame::none()
                    .fill(Color32::WHITE)
                    .inner_margin(Margin::symmetric(20., 7.)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&self.status).size(11.).color(MUTED));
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
                } else {
                    self.canvas(ui)
                }
            });
        self.dialogs(ctx);
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(p) = dropped.into_iter().find_map(|f| f.path) {
            self.request(Action::Load(p))
        }
        self.autosave();
        self.persist_session(false);
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}
fn library_files() -> Vec<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default();
    discover_xmind_files([home.join("Desktop"), home.join("OneDrive/Desktop")])
}

fn discover_xmind_files(roots: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    const MAX_DEPTH: usize = 8;
    const MAX_FILES: usize = 200;

    let mut pending = roots
        .into_iter()
        .map(|path| (path, 0usize))
        .collect::<Vec<_>>();
    let mut files = Vec::new();

    while let Some((dir, depth)) = pending.pop() {
        if depth > MAX_DEPTH || files.len() >= MAX_FILES {
            break;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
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
    fn navigating_commits_editor_and_prompts() {
        let mut a = app();
        let before = a.doc.root_id();
        a.editor = Some((before.clone(), "未保存编辑".into()));
        a.request(Action::New);
        assert!(a.pending.is_some());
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
}
