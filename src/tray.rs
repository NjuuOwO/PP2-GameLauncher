//! Notification-area (tray) icon with a small menu. While the game runs the launcher window is
//! hidden completely and can be brought back from here. "Exit" never closes the game.

use crate::lang::t;
use crate::winutil;
use std::sync::atomic::{AtomicBool, Ordering};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

/// Creates the icon. Must be called on the UI thread (it owns the Win32 message loop).
pub fn create() -> Option<TrayIcon> {
    let menu = Menu::new();
    let show = MenuItem::with_id("show", t(177), true, None);
    let play = MenuItem::with_id("play", t(0), true, None);
    let up = MenuItem::with_id("upload", t(178), true, None);
    let down = MenuItem::with_id("download", t(179), true, None);
    let quit = MenuItem::with_id("quit", t(7), true, None);
    menu.append_items(&[&show, &play, &PredefinedMenuItem::separator(), &up, &down, &PredefinedMenuItem::separator(), &quit])
        .ok()?;
    let img = image::load_from_memory(crate::constants::LOGO_PNG).ok()?.thumbnail(32, 32).to_rgba8();
    let (w, h) = img.dimensions();
    let icon = tray_icon::Icon::from_rgba(img.into_raw(), w, h).ok()?;
    let tray = match TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Project Paradise 2")
        .with_icon(icon)
        .with_menu_on_left_click(false)
        .build()
    {
        Ok(t) => t,
        Err(e) => {
            crate::error!("Tray icon could not be created: {e}");
            return None;
        }
    };
    // Handlers run inside the Win32 message loop, so they also work while the window is hidden
    // (egui does not render then).
    TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| match e {
        TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
        | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => winutil::show_launcher(),
        _ => {}
    }));
    MenuEvent::set_event_handler(Some(|e: MenuEvent| match e.id.0.as_str() {
        "show" => winutil::show_launcher(),
        "play" => {
            let (can_run, running) = {
                let s = crate::state::status();
                (s.can_run, s.game_running)
            };
            if can_run && !running && crate::state::current_profile().is_some() {
                crate::game::run_game();
            } else {
                winutil::show_launcher();
            }
        }
        "upload" => crate::cloud::tray_transfer(true),
        "download" => crate::cloud::tray_transfer(false),
        "quit" => {
            if crate::state::status().game_running && !winutil::ask(&t(190), "Project Paradise 2") {
                return;
            }
            crate::game::close_launcher();
        }
        _ => {}
    }));
    ACTIVE.store(true, Ordering::SeqCst);
    Some(tray)
}
