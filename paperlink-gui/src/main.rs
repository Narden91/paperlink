#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Desktop GUI binary for `paperlink` on Linux and Windows.

use paperlink_gui::app::PaperlinkApp;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("paperlink")
            .with_inner_size([780.0, 700.0])
            .with_min_inner_size([620.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        "paperlink",
        options,
        Box::new(|cc| Ok(Box::new(PaperlinkApp::new(cc)))),
    )
}
