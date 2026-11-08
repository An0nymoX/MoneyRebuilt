//! MoneyRebuilt — a fast, modern personal-finance app that reads Money (.mny) files.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() -> eframe::Result {
    let initial: Option<PathBuf> = std::env::args_os().nth(1).map(PathBuf::from);
    // Developer aid: MR_SIZE=1360x860.
    let size = std::env::var("MR_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some([w.parse::<f32>().ok()?, h.parse::<f32>().ok()?])
        })
        .unwrap_or([1360.0, 860.0]);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("MoneyRebuilt")
            .with_inner_size(size)
            .with_min_inner_size([980.0, 620.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("MoneyRebuilt", options, Box::new(move |cc| Ok(Box::new(moneyrebuilt::app::MoneyApp::new(cc, initial)))))
}
