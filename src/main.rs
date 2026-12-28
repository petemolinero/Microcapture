#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod align;
mod app;
mod camera;
mod caption;
mod compare;
mod feed;
mod header;
mod help;
mod history;
mod icon;
mod measure;
mod picture;
mod settings;
mod theme;
mod toast;
mod view;

use eframe::egui::ViewportBuilder;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Microcapture")
            .with_icon(theme::window_icon())
            .with_inner_size([1360.0, 800.0])
            .with_min_inner_size([940.0, 560.0]),
        centered: true,
        // Remembers where the window was.
        persistence_path: settings::folder().map(|f| f.join("window.ron")),
        ..Default::default()
    };
    eframe::run_native(
        "Microcapture",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx)))),
    )
}
