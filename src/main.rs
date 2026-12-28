#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod camera;

fn main() -> eframe::Result {
    eframe::run_simple_native(
        "Microcapture",
        eframe::NativeOptions::default(),
        |ctx, _| {
            eframe::egui::CentralPanel::default().show(ctx, |ui| {
                ui.heading("Microcapture");
            });
        },
    )
}
