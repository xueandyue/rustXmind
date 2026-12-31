#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod app;
#[cfg(target_os = "macos")]
mod macos;
fn main() {
    #[cfg(target_os = "macos")]
    let _observer = macos::observe_launch();
    let font = match rust_xmind::layout::Typography::load() {
        Ok(f) => f,
        Err(e) => {
            rfd::MessageDialog::new()
                .set_title("RustXmind")
                .set_description(e.to_string())
                .show();
            return;
        }
    };
    let path = std::env::args_os()
        .nth(1)
        .filter(|s| !s.to_string_lossy().starts_with("--"))
        .map(std::path::PathBuf::from);
    let icon_image = image::load_from_memory(include_bytes!("../assets/rustxmind.png"))
        .expect("内置 RustXmind 图标无效")
        .to_rgba8();
    let icon = eframe::egui::IconData {
        width: icon_image.width(),
        height: icon_image.height(),
        rgba: icon_image.into_raw(),
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1360., 880.])
            .with_min_inner_size([1200., 740.])
            .with_title("RustXmind")
            .with_icon(icon)
            .with_drag_and_drop(true),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        "RustXmind",
        options,
        Box::new(move |cc| Box::new(app::MindApp::new(cc, font, path))),
    ) {
        rfd::MessageDialog::new()
            .set_title("RustXmind 启动失败")
            .set_description(format!("无法创建图形窗口：{e}\n请确认系统图形驱动可用。"))
            .show();
    }
}
