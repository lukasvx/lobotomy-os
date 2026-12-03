#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! LobotomyOS — Windows 11 Gaming Console Deployment Kit Builder (Desktop GUI).

mod ui;

use eframe::egui;
use lobotomy_os::{APP_TITLE, APP_VERSION};

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!(
                "{APP_TITLE} v{APP_VERSION} — Console Deployment Kit Builder"
            ))
            .with_inner_size([980.0, 800.0])
            .with_min_inner_size([840.0, 680.0]),
        ..Default::default()
    };

    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(|cc| Ok(Box::new(ui::LobotomyApp::new(cc)))),
    )
}
