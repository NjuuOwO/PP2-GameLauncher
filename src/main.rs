//! Project Paradise 2 – Game Launcher (Rust port of the C#/WPF `Uplauncher`).
#![windows_subsystem = "windows"]

mod anticheat;
mod app;
mod args;
mod backup;
mod cloud;
mod constants;
mod db;
mod discord;
mod exclusions;
mod game;
mod hwinfo;
mod jsonx;
mod lang;
#[macro_use]
mod logger;
mod mods;
mod nat;
mod net;
mod profile;
mod registry;
mod startup;
mod tray;
mod state;
mod update;
mod winutil;

#[cfg(test)]
mod tests;

use eframe::egui;
use std::sync::Arc;

fn main() -> eframe::Result {
    winutil::harden_dll_search();
    args::parse();
    logger::init();
    db::read();
    startup::start();

    let icon = image::load_from_memory(constants::LOGO_PNG)
        .ok()
        .map(|i| i.thumbnail(64, 64).to_rgba8())
        .map(|i| egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() });

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Project Paradise 2")
        .with_inner_size([1280.0, 760.0])
        .with_min_inner_size([1100.0, 680.0])
        .with_decorations(false)
        .with_resizable(false);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    eframe::run_native("Project Paradise 2", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
