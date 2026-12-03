#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! LobotomyOS — Windows 11 Gaming Console Deployment Kit Builder (Desktop GUI).

mod ui;

use eframe::egui;
use lobotomy_os::{APP_TITLE, APP_VERSION};
use std::io::Cursor;
use std::sync::Arc;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn load_app_icon() -> Option<Arc<egui::IconData>> {
    let mut decoder = png::Decoder::new(Cursor::new(APP_ICON_PNG));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());

    if info.color_type != png::ColorType::Rgba {
        return None;
    }

    Some(Arc::new(egui::IconData {
        rgba: buf,
        width: info.width,
        height: info.height,
    }))
}

fn main() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!(
            "{APP_TITLE} v{APP_VERSION} — Console Deployment Kit Builder"
        ))
        .with_inner_size([980.0, 800.0])
        .with_min_inner_size([840.0, 680.0]);

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(|cc| Ok(Box::new(ui::LobotomyApp::new(cc)))),
    )
}
