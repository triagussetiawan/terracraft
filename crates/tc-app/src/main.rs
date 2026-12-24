#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio_play;
mod graph_editor;
mod panels;
mod theme;
mod timeline;
mod viewport;

use app::TerraCraftApp;
use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TerraCraft — Map Animation Studio")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1024.0, 640.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };

    eframe::run_native(
        "TerraCraft",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(theme::build_visuals());
            Ok(Box::new(TerraCraftApp::new(cc)))
        }),
    )
}
