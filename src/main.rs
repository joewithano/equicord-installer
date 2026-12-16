// Equicord Installer: an unofficial Windows app that installs and updates Equicord for
// Discord Phoenix (Equicord-2, dev branch). Not affiliated with Equicord.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod engine;
mod platform;
mod theme;

use eframe::egui;

/// The built-in icon, unless an icon.png sits next to the exe.
fn load_icon() -> (Vec<u8>, [u32; 2]) {
    let custom = std::env::current_exe()
        .ok()
        .and_then(|exe| std::fs::read(exe.with_file_name("icon.png")).ok());
    let bytes: &[u8] = include_bytes!(env!("EQI_ICON_PNG"));
    let img = custom
        .and_then(|b| image::load_from_memory(&b).ok())
        .or_else(|| image::load_from_memory(bytes).ok())
        .map(|i| i.resize_exact(256, 256, image::imageops::FilterType::Lanczos3).to_rgba8())
        .unwrap_or_else(|| image::RgbaImage::new(1, 1));
    let (w, h) = img.dimensions();
    (img.into_raw(), [w, h])
}

fn install_crash_log() {
    std::panic::set_hook(Box::new(|info| {
        let path = engine::data_dir().join("crash.log");
        let _ = std::fs::create_dir_all(engine::data_dir());
        let text = format!("v{} {info}\n{}\n\n", engine::VERSION, std::backtrace::Backtrace::force_capture());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            use std::io::Write;
            let _ = f.write_all(text.as_bytes());
        }
        platform::error_box(
            "Equicord Installer",
            &format!("Equicord Installer hit an error:\n\n{info}\n\nDetails were saved to {}", path.display()),
        );
    }));
}

fn main() -> eframe::Result {
    install_crash_log();
    let tray_start = std::env::args().any(|a| a.eq_ignore_ascii_case("--tray"));
    let Some(instance) = platform::claim_single_instance(tray_start) else {
        return Ok(()); // the running copy was asked to show itself
    };
    engine::refresh_path();
    let _ = std::fs::create_dir_all(engine::data_dir());

    let (rgba, size) = load_icon();
    let viewport = egui::ViewportBuilder::default()
        .with_title("Equicord Installer")
        .with_decorations(false)
        .with_inner_size([1100.0, 780.0])
        .with_min_inner_size([800.0, 600.0])
        .with_visible(!tray_start)
        .with_icon(egui::IconData { rgba: rgba.clone(), width: size[0], height: size[1] });
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };

    eframe::run_native(
        "Equicord Installer",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::App::new(cc, app::Startup { tray_start, instance, icon_rgba: rgba, icon_size: size })))
        }),
    )
}
