use super::*;
use rust_xmind::xml::Element;

pub(super) fn fingerprint(data: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}
pub(super) fn read_map(path: &Path) -> anyhow::Result<(Document, u64)> {
    let bytes = Document::read_archive(path)?;
    Ok((Document::from_bytes(&bytes)?, fingerprint(&bytes)))
}
pub(super) fn same_path(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(),b.canonicalize()),(Ok(x),Ok(y)) if x==y)
}
pub(super) fn tab_name(path: Option<&Path>, doc: &Document) -> String {
    path.and_then(Path::file_name)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| {
            format!(
                "未命名 · {}",
                title(doc.root()).chars().take(18).collect::<String>()
            )
        })
}
pub(super) fn topic_count(node: &Element) -> usize {
    usize::from(node.local() == "topic") + node.elements().map(topic_count).sum::<usize>()
}

pub(super) struct BranchView {
    pub(super) id: String,
    pub(super) zoom: f32,
    pub(super) pan: Vec2,
    fit: bool,
    pub(super) folded: bool,
}

// Only the active document needs layout, textures and a decoder. Park the editable state.
macro_rules! tab_state {
    ($($field:ident:$ty:ty),*)=>{
        pub(super) struct Tab {
            pub(super) doc:Document,
            dirty:bool,
            $(pub(super) $field:$ty,)*
        }
        impl Tab {
            fn take(app:&mut MindApp)->Self {
                Self{dirty:app.dirty(),doc:std::mem::replace(&mut app.doc,Document::blank()),
                     $($field:std::mem::take(&mut app.$field),)*}
            }
            fn restore(self,app:&mut MindApp){
                app.doc=self.doc;
                $(app.$field=self.$field;)*
                app.images.clear();
                app.image_failures.clear();
                app.decoder.generation+=1;
                app.decoder.pending.clear();
                app.drag=None;
                app.drop_target=None;
                let extra=std::mem::take(&mut app.extra);
                app.rebuild();
                if !extra.is_empty(){
                    let visible:HashSet<&str>=if app.outline_mode {
                        app.outline_rows.iter().map(|row|row.id.as_str()).collect()
                    }else{
                        app.layout.nodes.iter().map(|node|node.id.as_str()).collect()
                    };
                    app.extra=extra.into_iter().filter(|id|id!=&app.selected && visible.contains(id.as_str())).collect();
                }
            }
            pub(super) fn dirty(&self)->bool {self.dirty}
        }
    }
}
tab_state!(tab_id:String, path:Option<PathBuf>,saved:Vec<u8>,disk:Option<u64>,selected:String,extra:HashSet<String>,
    closed:HashSet<String>,undo:Vec<Document>,redo:Vec<Document>,zoom:f32,pan:Vec2,fit:bool,
    search:String,replace_text:String,show_replace:bool,search_index:usize,outline_mode:bool,
    focus:Option<String>,branch:Option<BranchView>,recovery_dir:PathBuf,
    recovery_lock:Option<RecoveryLock>,recovered_from:Option<(PathBuf,RecoveryLock)>,autosaved:Vec<u8>,status:String);

impl Tab {
    pub(super) fn clear_recovery(&mut self) {
        if let Some(lock) = self.recovery_lock.take() {
            remove_recovery(&self.recovery_dir, lock);
        }
        if let Some((dir, lock)) = self.recovered_from.take() {
            remove_recovery(&dir, lock);
        }
    }
}
// Serialize replacements in the same backup directory. Never unlink this
// coordination file: a waiting process may already have its handle open.
pub(super) fn lock_save(path: &Path) -> anyhow::Result<std::fs::File> {
    let folder = path.parent().unwrap_or(Path::new(".")).join(BACKUP_FOLDER);
    std::fs::create_dir_all(&folder)?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join(".save.lock"))?;
    file.try_lock()
        .context("同一目录中有其他窗口正在保存，请稍后重试")?;
    Ok(file)
}

pub(super) struct RecoveryLock {
    handle: same_file::Handle,
    stamp: Option<u64>,
    verified: Option<(Instant, u64, Option<std::time::SystemTime>)>,
}
impl RecoveryLock {
    pub(super) fn owns(&self, dir: &Path) -> bool {
        same_file::Handle::from_path(dir.join("session.lock"))
            .is_ok_and(|current| current == self.handle)
    }
    fn matches(&self, path: &Path) -> bool {
        self.stamp.is_some_and(|old| {
            Document::read_archive(path).is_ok_and(|bytes| fingerprint(&bytes) == old)
        })
    }
    fn remember_metadata(&mut self, path: &Path) {
        self.verified = std::fs::metadata(path)
            .ok()
            .map(|m| (Instant::now(), m.len(), m.modified().ok()));
    }
    pub(super) fn intact(&mut self, dir: &Path, force: bool) -> bool {
        if !self.owns(dir) {
            return false;
        }
        let path = dir.join("autosave.xmind");
        let Ok(m) = std::fs::metadata(&path) else {
            return !path.exists();
        };
        if !force
            && self.verified.is_some_and(|(at, size, time)| {
                at.elapsed() < Duration::from_secs(10)
                    && size == m.len()
                    && time == m.modified().ok()
            })
        {
            return true;
        }
        if !self.matches(&path) {
            return false;
        }
        self.remember_metadata(&path);
        true
    }
    pub(super) fn write(&mut self, dir: &Path, doc: &Document) -> anyhow::Result<()> {
        let path = dir.join("autosave.xmind");
        let bytes = doc.validated_bytes()?;
        anyhow::ensure!(self.owns(dir), "暂存锁已失效");
        if path.try_exists()? {
            rust_xmind::document::atomic_write_checked(&path, &bytes, || {
                anyhow::ensure!(
                    self.owns(dir) && self.matches(&path),
                    "暂存已被其他程序修改，已保留原文件"
                );
                Ok(())
            })?;
        } else {
            rust_xmind::document::atomic_create(&path, &bytes)?;
        }
        self.stamp = Some(fingerprint(&bytes));
        self.remember_metadata(&path);
        Ok(())
    }
}
pub(super) fn lock_recovery(dir: &Path) -> anyhow::Result<RecoveryLock> {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("session.lock"))?;
    lock.try_lock().context("暂存正在其他窗口使用")?;
    let guard = RecoveryLock {
        handle: same_file::Handle::from_file(lock)?,
        stamp: None,
        verified: None,
    };
    anyhow::ensure!(guard.owns(dir), "暂存目录已变化");
    Ok(guard)
}
pub(super) fn read_recovery(dir: &Path) -> anyhow::Result<(Document, RecoveryLock)> {
    let mut lock = lock_recovery(dir)?;
    let (doc, stamp) = read_map(&dir.join("autosave.xmind"))?;
    lock.stamp = Some(stamp);
    Ok((doc, lock))
}
pub(super) fn remove_recovery(dir: &Path, lock: RecoveryLock) {
    let file = dir.join("autosave.xmind");
    if !lock.owns(dir) {
        return;
    }
    if file.exists() && (!lock.matches(&file) || std::fs::remove_file(&file).is_err()) {
        return;
    }
    drop(lock);
    let _ = std::fs::remove_file(dir.join("session.lock"));
    let _ = std::fs::remove_dir(dir);
}
pub(super) fn recovery_dir_for(path: &Path, base: &Path) -> Option<PathBuf> {
    let canonical = path.canonicalize().ok();
    for p in std::iter::once(path).chain(canonical.as_deref()) {
        if !p
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("autosave.xmind"))
        {
            continue;
        }
        let Some(dir) = p.parent() else {
            continue;
        };
        if dir.file_name().is_some_and(|s| {
            s.to_string_lossy()
                .to_ascii_lowercase()
                .starts_with("session-")
        }) && (dir.join("session.lock").exists()
            || dir.parent().is_some_and(|parent| same_path(parent, base)))
        {
            return Some(dir.to_owned());
        }
    }
    None
}
pub(super) fn recovery_candidates(base: &Path) -> Vec<PathBuf> {
    let mut files = std::fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name().to_string_lossy().starts_with("session-")
                && e.file_type().is_ok_and(|t| t.is_dir())
        })
        .map(|e| e.path())
        .filter(|d| d.join("autosave.xmind").is_file() && read_recovery(d).is_ok())
        .map(|d| d.join("autosave.xmind"))
        .collect::<Vec<_>>();
    files.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    files
}
impl MindApp {
    pub(super) fn apply_view(&mut self, saved: SavedSession) {
        self.pan = saved.pan;
        self.zoom = saved.zoom;
        self.closed = saved.closed;
        self.rebuild();
        self.fit = false;
    }

    fn pending_tabs(&mut self, ui: &mut Ui) {
        if self.unavailable.is_empty() {
            return;
        }
        let mut action = None;
        ui.menu_button(format!("待恢复 ({})", self.unavailable.len()), |ui| {
            ui.label("下次启动会重试普通导图。移除只会忘记标签，不会删除文件。");
            ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                for (i, saved) in self.unavailable.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button(if managed_backup(&saved.path) {
                                "打开备份副本"
                            } else {
                                "重试"
                            })
                            .clicked()
                        {
                            action = Some((i, true));
                            ui.close_menu();
                        }
                        if ui.small_button("移除").clicked() {
                            action = Some((i, false));
                            ui.close_menu();
                        }
                        ui.label(saved.path.file_name().unwrap_or_default().to_string_lossy())
                            .on_hover_text(saved.path.display().to_string());
                    });
                }
            });
        });
        if let Some((i, retry)) = action {
            if retry {
                self.load(self.unavailable[i].path.clone());
            } else {
                self.unavailable.remove(i);
            }
            self.persist_session(true);
        }
    }
    // The first record is the active tab for compatibility with single-tab sessions.
    fn cached_sessions(&self) -> (Vec<SavedSession>, usize) {
        let mut sessions = self
            .session_cache
            .lines()
            .skip(7)
            .filter_map(hex_decode)
            .filter_map(|v| parse_session(&v))
            .collect::<Vec<_>>();
        let active = self
            .session_cache
            .lines()
            .nth(6)
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(sessions.len());
        if let Some(saved) = parse_session(&self.session_cache) {
            sessions.insert(active, saved);
        }
        (sessions, active)
    }
    // 保留指定文件的视图，交给 load 应用；其他文件只保留待恢复记录。
    pub(super) fn prepare_explicit_open(&mut self, requested: &Path) {
        let (sessions, _) = self.cached_sessions();
        let pending = self
            .session_cache
            .lines()
            .last()
            .and_then(|line| line.strip_prefix("pending:"))
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0);
        let start = sessions.len().saturating_sub(pending);
        self.unavailable = sessions
            .into_iter()
            .enumerate()
            .filter_map(|(i, saved)| {
                (is_xmind_file(&saved.path)
                    && (same_path(&saved.path, requested)
                        || managed_backup(&saved.path)
                        || i >= start
                        || !saved.path.is_file()))
                .then_some(saved)
            })
            .collect();
    }
    pub(super) fn restore_session(&mut self) {
        const MAX_RESTORED: usize = 32;
        let (sessions, mut active) = self.cached_sessions();
        let mut remaining = std::collections::VecDeque::from(sessions);
        let mut target = 0;
        let mut skipped = 0;
        self.unavailable.clear();
        let total = remaining.len();
        for i in 0..total {
            // 只有最后一个名额才提前尝试活动文件。失败时留给下一个可读标签。
            let opened = self.tabs.len() + usize::from(!self.welcome);
            if opened == MAX_RESTORED - 1 && i < active && active < total {
                remaining.make_contiguous()[..=active - i].rotate_right(1);
                active = i;
            }
            let Some(saved) = remaining.pop_front() else {
                break;
            };
            if !is_xmind_file(&saved.path)
                || recovery_dir_for(&saved.path, &self.data_dir).is_some()
                || self.unavailable.iter().any(|v| v.path == saved.path)
                || self
                    .path
                    .iter()
                    .chain(self.tabs.iter().filter_map(|t| t.path.as_ref()))
                    .any(|p| same_path(p, &saved.path))
            {
                continue;
            }
            // 旧版会话中直接打开的备份只能作为副本恢复，等待用户选择。
            if managed_backup(&saved.path) || opened >= MAX_RESTORED {
                self.unavailable.push(saved);
                continue;
            }
            let Ok((doc, stamp)) = read_map(&saved.path) else {
                self.unavailable.push(saved);
                skipped += 1;
                continue;
            };
            self.park_current();
            self.replace(doc, Some(saved.path.clone()), false);
            self.disk = Some(stamp);
            self.apply_view(saved);
            if i <= active {
                target = self.active;
            }
        }
        self.switch_to(target);
        if skipped > 0 {
            self.status = format!("上次会话有 {skipped} 份导图无法打开，已跳过");
        }
    }
}

impl MindApp {
    pub(super) fn disk_matches(&self, path: &Path) -> bool {
        self.disk.is_some_and(|old| {
            Document::read_archive(path).is_ok_and(|bytes| fingerprint(&bytes) == old)
        })
    }

    fn park(&mut self) -> Tab {
        // Inactive tabs don't receive update ticks. Flush edits before switching.
        self.last_change = Instant::now() - Duration::from_secs(3);
        self.autosave_checked(true);
        if self.dirty()
            && (self.autosaved != self.doc.xml().bytes()
                || !self.recovery_dir.join("autosave.xmind").is_file())
        {
            self.error = Some(format!(
                "「{}」暂存失败，修改仍在原标签内，请切回并手动保存。\n{}",
                tab_name(self.path.as_deref(), &self.doc),
                self.status
            ));
        }
        Tab::take(self)
    }
    pub(super) fn park_current(&mut self) {
        if self.welcome {
            return;
        }
        let tab = self.park();
        self.tabs.insert(self.active, tab);
        self.active = self.tabs.len();
        self.recovery_dir = self.data_dir.join(format!(
            "session-{}-{}",
            std::process::id(),
            rust_xmind::document::id()
        ));
    }
    pub(super) fn switch_to(&mut self, index: usize) {
        if self.active == index || index > self.tabs.len() {
            return;
        }
        let tab = self.park();
        self.tabs.insert(self.active, tab);
        self.tabs.remove(index).restore(self);
        self.active = index;
    }
    pub(super) fn activate_file(&mut self, p: &Path) -> bool {
        if self.path.as_deref().is_some_and(|f| same_path(f, p)) {
            return true;
        }
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.path.as_deref().is_some_and(|f| same_path(f, p)))
        {
            self.switch_to(i + usize::from(i >= self.active));
            return true;
        }
        false
    }
    pub(super) fn remove_and_activate(&mut self, i: usize) {
        self.tabs.remove(i).restore(self);
        self.active = i;
    }
    pub(super) fn close_tab(&mut self) {
        self.clear_recovery();
        if self.tabs.is_empty() {
            self.replace(Document::blank(), None, false);
            self.welcome = true;
        } else {
            self.remove_and_activate(self.active.min(self.tabs.len() - 1));
        }
    }

    pub(super) fn edit_note(&mut self) {
        let id = self.selected.clone();
        self.editor = Some((id.clone(), self.doc.note(&id)));
        self.editing_note = true;
        self.editor_focus = true;
    }
    pub(super) fn leave_branch(&mut self) {
        if let Some(b) = self.branch.take() {
            self.pan = b.pan;
            self.zoom = b.zoom;
            self.fit = b.fit;
            if b.folded && self.doc.node(&b.id).is_some() {
                self.closed.insert(b.id.clone());
            } else {
                self.closed.remove(&b.id);
            }
            self.selected = b.id;
        }
    }
    pub(super) fn toggle_branch(&mut self) {
        if self.branch.is_some() {
            self.leave_branch();
        } else if self.selected != self.doc.root_id() {
            self.branch = Some(BranchView {
                id: self.selected.clone(),
                zoom: self.zoom,
                pan: self.pan,
                fit: self.fit,
                folded: self.closed.remove(&self.selected),
            });
            self.fit = true;
        } else {
            self.status = "请先选择要聚焦的分支".into();
            return;
        }
        self.focus = None;
        self.rebuild();
    }
    pub(super) fn select_topic(&mut self, id: String, m: Modifiers) {
        if m.shift && self.doc.parent(&id) == self.doc.parent(&self.selected) {
            if let Some(parent) = self.doc.parent(&id).and_then(|id| self.doc.node(&id)) {
                for kind in ["attached", "detached"] {
                    let siblings = topics(parent, kind)
                        .into_iter()
                        .filter_map(|e| e.attr("id"))
                        .collect::<Vec<_>>();
                    if let (Some(a), Some(b)) = (
                        siblings.iter().position(|s| *s == self.selected),
                        siblings.iter().position(|s| *s == id),
                    ) {
                        self.extra = siblings[a.min(b)..=a.max(b)]
                            .iter()
                            .map(|s| s.to_string())
                            .collect();
                        self.extra.remove(&self.selected);
                        return;
                    }
                }
            }
        }
        if m.command || m.ctrl {
            if self.selected == id {
                if let Some(other) = self.extra.iter().next().cloned() {
                    self.extra.remove(&other);
                    self.selected = other;
                }
            } else if !self.extra.remove(&id) {
                self.extra.insert(id);
            }
        } else {
            self.selected = id;
            self.extra.clear();
        }
    }
    pub(super) fn selection_roots(&mut self) -> Option<Vec<String>> {
        let mut roots = Vec::new();
        let mut skip_depth = usize::MAX;
        for (id, _, depth) in self.doc.snapshot().topics {
            if depth > skip_depth {
                continue;
            }
            skip_depth = usize::MAX;
            if id == self.selected || self.extra.contains(&id) {
                if id != self.doc.root_id() && !self.doc.can_delete(&id) {
                    self.status = "概要主题不能单独操作".into();
                    return None;
                }
                roots.push(id);
                skip_depth = depth;
            }
        }
        Some(roots)
    }
    pub(super) fn fold_selection(&mut self) {
        let fold = !self.closed.contains(&self.selected);
        for key in self.extra.iter().chain([&self.selected]) {
            if fold {
                self.closed.insert(key.clone());
            } else {
                self.closed.remove(key);
            }
        }
        self.rebuild();
    }

    pub(super) fn tab_bar(&mut self, ctx: &Context) {
        TopBottomPanel::top("tabs").show(ctx, |ui| {
            ui.set_enabled(!self.modal());
            ui.horizontal(|ui| {
                if ui
                    .small_button("全局搜索")
                    .on_hover_text(shortcut("Ctrl+Shift+F"))
                    .clicked()
                {
                    self.global = Some(GlobalSearch::default());
                }
                self.pending_tabs(ui);
                if self.welcome {
                    return;
                }
                if ui
                    .small_button(if self.doc.note(&self.selected).is_empty() {
                        "备注"
                    } else {
                        "查看备注"
                    })
                    .on_hover_text("F4")
                    .clicked()
                {
                    self.edit_note();
                }
                if ui
                    .small_button(if self.branch.is_some() {
                        "返回全图"
                    } else {
                        "聚焦"
                    })
                    .on_hover_text("F6 / Esc")
                    .clicked()
                {
                    self.toggle_branch();
                }
                if !self.extra.is_empty() {
                    ui.label(format!("已选 {} 项", self.extra.len() + 1));
                }
                ui.separator();
                if ui
                    .small_button("+")
                    .on_hover_text(shortcut("新建导图 Ctrl+N"))
                    .clicked()
                {
                    self.request(Action::New);
                }
                if ui
                    .small_button("×")
                    .on_hover_text(shortcut("关闭当前标签 Ctrl+W"))
                    .clicked()
                {
                    self.request(Action::CloseTab);
                }
                if self.welcome {
                    return;
                }
                ScrollArea::horizontal()
                    .id_source("tab_list")
                    .max_height(36.)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for i in 0..=self.tabs.len() {
                                let active = i == self.active;
                                let (path, doc, dirty) = if active {
                                    (self.path.as_deref(), &self.doc, self.dirty())
                                } else {
                                    let t = &self.tabs[i - usize::from(i > self.active)];
                                    (t.path.as_deref(), &t.doc, t.dirty())
                                };
                                let name = tab_name(path, doc);
                                let label = format!(
                                    "{}{}",
                                    if dirty { "● " } else { "" },
                                    name.chars().take(24).collect::<String>()
                                );
                                let r = ui
                                    .selectable_label(active, label)
                                    .on_hover_text(path.map_or(name, |p| p.display().to_string()));
                                if r.clicked() {
                                    self.switch_to(i);
                                    r.scroll_to_me(None);
                                    break;
                                }
                            }
                        });
                    });
            });
        });
    }
}
pub(super) struct Viewer {
    rx: Receiver<Option<ColorImage>>,
    texture: Option<TextureHandle>,
    zoom: f32,
    pan: Vec2,
    failed: bool,
}
impl Viewer {
    pub(super) fn new(entries: ImageEntries, path: String, ctx: &Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let edge = ctx.input(|i| i.max_texture_side) as u32;
        std::thread::spawn(move || {
            let image = entries
                .get(&path)
                .and_then(|data| image::load_from_memory(data).ok())
                .map(|img| {
                    let img = if img.width().max(img.height()) > edge {
                        img.thumbnail(edge, edge)
                    } else {
                        img
                    };
                    let rgba = img.into_rgba8();
                    ColorImage::from_rgba_unmultiplied(
                        [rgba.width() as usize, rgba.height() as usize],
                        rgba.as_raw(),
                    )
                });
            let _ = tx.send(image);
            ctx.request_repaint();
        });
        Self {
            rx,
            texture: None,
            zoom: 0.,
            pan: Vec2::ZERO,
            failed: false,
        }
    }
    fn show(&mut self, ctx: &Context) -> bool {
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        if let Ok(img) = self.rx.try_recv() {
            self.texture =
                img.map(|img| ctx.load_texture("large_image", img, TextureOptions::LINEAR));
            self.failed = self.texture.is_none();
        }
        Window::new("图片预览")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("适应窗口").clicked() {
                        self.zoom = 0.;
                        self.pan = Vec2::ZERO;
                    }
                    if ui.button("1:1").clicked() {
                        self.zoom = 1. / ctx.pixels_per_point();
                        self.pan = Vec2::ZERO;
                    }
                    ui.label("滚轮缩放 · 拖动平移");
                    if ui.button("关闭  Esc").clicked() {
                        close = true;
                    }
                });
                let (r, response) =
                    ui.allocate_exact_size(ctx.screen_rect().size() * 0.76, Sense::drag());
                let p = ui.painter_at(r);
                p.rect_filled(r, 6., BG);
                if let Some(tex) = &self.texture {
                    let size = tex.size_vec2();
                    if self.zoom == 0. {
                        self.zoom = (r.width() / size.x).min(r.height() / size.y).min(1.);
                    }
                    if response.dragged() {
                        self.pan += response.drag_delta();
                    }
                    if let Some(pos) = response.hover_pos() {
                        let factor =
                            ctx.input(|i| (i.raw_scroll_delta.y * 0.002).exp() * i.zoom_delta());
                        let old = self.zoom;
                        self.zoom = (old * factor).clamp(0.001, 16.);
                        let offset = pos - r.center();
                        self.pan = offset - (offset - self.pan) * (self.zoom / old);
                    }
                    p.image(
                        tex.id(),
                        Rect::from_center_size(r.center() + self.pan, size * self.zoom),
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                } else {
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        if self.failed {
                            "无法加载图片"
                        } else {
                            "正在加载…"
                        },
                        FontId::proportional(16.),
                        INK,
                    );
                }
            });
        close
    }
}

#[derive(Clone)]
enum Target {
    Tab(usize),
    File(PathBuf),
}
#[derive(Clone)]
struct Hit {
    target: Target,
    id: String,
    label: String,
}
#[derive(Default)]
struct Results {
    hits: Vec<Hit>,
    skipped: usize,
    truncated: bool,
}
impl Results {
    fn scan(
        &mut self,
        target: Target,
        doc: &Document,
        name: &str,
        pattern: &rust_xmind::document::CaseInsensitivePattern,
    ) {
        fn notes(node: &Element, out: &mut HashMap<String, String>) {
            if node.local() == "topic" {
                if let Some(key) = node.attr("id") {
                    let text = rust_xmind::document::note_text(node);
                    if !text.is_empty() {
                        out.insert(key.to_owned(), text);
                    }
                }
            }
            for c in node.elements() {
                notes(c, out);
            }
        }
        let mut by_id = HashMap::new();
        notes(doc.root(), &mut by_id);
        let mut trail: Vec<String> = Vec::new();
        for (id, t, depth) in doc.snapshot().topics {
            trail.truncate(depth - 1);
            let matched = pattern.contains(&t);
            trail.push(if t.is_empty() {
                "（无标题）".into()
            } else {
                t.replace('\n', " ").chars().take(60).collect()
            });
            if matched || by_id.get(&id).is_some_and(|note| pattern.contains(note)) {
                if self.hits.len() == 500 {
                    self.truncated = true;
                    break;
                }
                self.hits.push(Hit {
                    target: target.clone(),
                    id,
                    label: format!(
                        "{}  ·  {}{}",
                        name,
                        trail.join(" › "),
                        if matched { "" } else { "  [备注]" }
                    ),
                });
            }
        }
    }
}
#[derive(Default)]
pub(super) struct GlobalSearch {
    query: String,
    lifetime: Arc<()>,
    rx: Option<Receiver<Results>>,
    results: Option<Results>,
    focused: bool,
}
impl GlobalSearch {
    fn run(&mut self, app: &MindApp, ctx: &Context) {
        let query = self.query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        let mut open = Vec::new();
        if !app.welcome {
            open.push((app.active, app.path.clone(), app.doc.clone()));
        }
        for (i, t) in app.tabs.iter().enumerate() {
            open.push((
                i + usize::from(i >= app.active),
                t.path.clone(),
                t.doc.clone(),
            ));
        }
        let files = app.files.clone();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        let lifetime = Arc::downgrade(&self.lifetime);
        self.rx = Some(rx);
        self.results = None;
        std::thread::spawn(move || {
            let pattern = rust_xmind::document::CaseInsensitivePattern::new(&query);
            let mut results = Results::default();
            for (i, p, d) in &open {
                if lifetime.upgrade().is_none() {
                    return;
                }
                let name = format!("标签 {} · {}", i + 1, tab_name(p.as_deref(), d));
                results.scan(Target::Tab(*i), d, &name, &pattern);
            }
            for p in files {
                if lifetime.upgrade().is_none() {
                    return;
                }
                if results.truncated {
                    break;
                }
                if open
                    .iter()
                    .any(|(_, path, _)| path.as_ref().is_some_and(|f| same_path(f, &p)))
                {
                    continue;
                }
                match Document::open(&p) {
                    Ok(d) => results.scan(
                        Target::File(p.clone()),
                        &d,
                        &p.display().to_string(),
                        &pattern,
                    ),
                    Err(_) => results.skipped += 1,
                }
            }
            let _ = tx.send(results);
            ctx.request_repaint();
        });
    }
}
impl MindApp {
    pub(super) fn workspace_dialogs(&mut self, ctx: &Context) {
        if self.viewer.as_mut().is_some_and(|v| v.show(ctx)) {
            self.viewer = None;
        }
        if self.conflict {
            let mut choice = 0;
            Window::new("原文件已变化或无法读取")
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("已停止覆盖。重新加载将放弃当前标签的本地修改。");
                    ui.horizontal(|ui| {
                        if ui.button("另存副本").clicked() {
                            choice = 1;
                        }
                        if ui.button("放弃修改并重新加载").clicked() {
                            choice = 2;
                        }
                        if ui.button("取消").clicked() {
                            choice = 3;
                        }
                    });
                });
            if choice != 0 {
                self.conflict = false;
                self.cancel_close();
                if choice == 1 {
                    self.save(true);
                }
                if choice == 2 {
                    if let Some(p) = self.path.clone() {
                        match read_map(&p) {
                            Ok((doc, stamp)) => {
                                self.replace(doc, Some(p), false);
                                self.disk = Some(stamp);
                            }
                            Err(e) => self.error = Some(format!("重新加载失败：{e}")),
                        }
                    }
                }
            }
        }
        if let Some(mut search) = self.global.take() {
            let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
            let mut go = None;
            if let Some(rx) = &search.rx {
                if let Ok(results) = rx.try_recv() {
                    search.results = Some(results);
                    search.rx = None;
                }
            }
            Window::new("全局搜索")
                .default_width(640.)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label("搜索打开的标签和侧栏文件中的主题标题、纯文本备注");
                    ui.horizontal(|ui| {
                        let response = ui.add_enabled(
                            search.rx.is_none(),
                            TextEdit::singleline(&mut search.query),
                        );
                        if !search.focused {
                            response.request_focus();
                            search.focused = true;
                        }
                        if response.changed() {
                            search.results = None;
                        }
                        if search.rx.is_none()
                            && (ui.button("搜索").clicked()
                                || ctx.input(|i| i.key_pressed(Key::Enter)))
                        {
                            search.run(self, ctx);
                        }
                        if ui.button("关闭").clicked() {
                            close = true;
                        }
                    });
                    if search.rx.is_some() {
                        ui.spinner();
                    }
                    if let Some(results) = &search.results {
                        ui.label(format!(
                            "{} 条结果{} · 跳过 {} 份无法读取的文件",
                            results.hits.len(),
                            if results.truncated {
                                "（仅显示前 500 条）"
                            } else {
                                ""
                            },
                            results.skipped
                        ));
                        ScrollArea::vertical()
                            .max_height(ctx.screen_rect().height() * 0.55)
                            .show(ui, |ui| {
                                for hit in &results.hits {
                                    if ui.selectable_label(false, &hit.label).clicked() {
                                        go = Some(hit.clone());
                                    }
                                }
                            });
                    }
                });
            if let Some(hit) = go {
                match hit.target {
                    Target::Tab(i) => self.switch_to(i),
                    Target::File(p) => self.load(p),
                }
                if self.error.is_none() {
                    if self.doc.node(&hit.id).is_some() {
                        self.locate(hit.id);
                    } else {
                        self.status = "主题已变化，请重新搜索".into();
                    }
                }
            } else if !close {
                self.global = Some(search);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_includes_unsaved_notes_and_hierarchy() {
        let mut doc = Document::blank();
        let id = doc.add(&doc.root_id(), false, "分支").unwrap();
        doc.set_note(&id, "Hello 世界".into()).unwrap();
        let mut results = Results::default();
        results.scan(
            Target::Tab(0),
            &doc,
            "测试",
            &rust_xmind::document::CaseInsensitivePattern::new("hello"),
        );
        assert_eq!(results.hits.len(), 1);
        assert_eq!(results.hits[0].id, id);
        assert!(results.hits[0].label.contains("分支"));
    }
    #[test]
    fn viewer_loads_image_above_thumbnail_size() {
        let ctx = Context::default();
        let mut bytes = Cursor::new(Vec::new());
        image::RgbaImage::new(1200, 10)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let entries = Arc::new(BTreeMap::from([("shot".into(), bytes.into_inner())]));
        let view = Viewer::new(entries, "shot".into(), &ctx);
        let image = view
            .rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(image.size, [1200, 10]);
    }
}
