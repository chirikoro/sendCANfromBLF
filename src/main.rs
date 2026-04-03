#![allow(non_snake_case, dead_code)]
#![windows_subsystem = "windows"]

mod app;
mod blf_reader;
mod can_interface;
mod replay;
mod vector_xl;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([700.0, 600.0])
            .with_min_inner_size([600.0, 400.0]),
        ..Default::default()
    };

    eframe::run_native(
        "BLF CAN Sender",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
