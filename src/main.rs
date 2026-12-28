#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod align;
mod app;
mod camera;
mod feed;
mod picture;
mod settings;

use eframe::egui::ViewportBuilder;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Microcapture")
            .with_inner_size([1360.0, 800.0])
            .with_min_inner_size([940.0, 560.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Microcapture",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx)))),
    )
}
