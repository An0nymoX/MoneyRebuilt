//! Developer aid: render a screen, save it as PNG, then quit.
//!
//! `MR_SHOT=out.png` (with `MR_NAV`, `MR_PERIOD`, `MR_SIZE`) lets the app be
//! checked visually without any desktop automation.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, ColorImage};

pub struct DevShot {
    path: PathBuf,
    frames: u32,
    requested: bool,
    done: Arc<AtomicBool>,
}

impl DevShot {
    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os("MR_SHOT")?;
        Some(DevShot { path: PathBuf::from(path), frames: 0, requested: false, done: Arc::new(AtomicBool::new(false)) })
    }

    /// Call once per frame.
    pub fn tick(&mut self, ctx: &egui::Context) {
        self.frames += 1;
        ctx.request_repaint();
        // Give layout, scrolling and table sizing a few frames to settle.
        if !self.requested && self.frames >= 12 {
            self.requested = true;
            let path = self.path.clone();
            let done = self.done.clone();
            ctx.request_screenshot(move |img| {
                if let Err(e) = save_png(&path, &img) {
                    eprintln!("MR_SHOT: could not save {}: {e}", path.display());
                }
                done.store(true, Ordering::SeqCst);
            });
        }
        if self.done.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn save_png(path: &std::path::Path, img: &ColorImage) -> Result<(), Box<dyn std::error::Error>> {
    let [w, h] = img.size;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for px in &img.pixels {
        rgba.extend_from_slice(&px.to_srgba_unmultiplied());
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header()?;
    writer.write_image_data(&rgba)?;
    Ok(())
}
