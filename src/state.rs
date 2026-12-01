//! Process-wide shared state between the UI thread and background workers.

use crate::profile::GameProfile;
use eframe::egui;
use serde::Deserialize;
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};

/// Poison-tolerant lock.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

static CTX: OnceLock<egui::Context> = OnceLock::new();

pub fn set_ctx(ctx: egui::Context) {
    let _ = CTX.set(ctx);
}

/// Ask the UI to redraw (call after changing shared state from a worker thread).
pub fn repaint() {
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ServerState {
    #[serde(deserialize_with = "crate::jsonx::any_str")]
    pub version: String,
    #[serde(deserialize_with = "crate::jsonx::any_str")]
    pub build: String,
    #[serde(deserialize_with = "crate::jsonx::any_i64")]
    pub serverbuild: i64,
    #[serde(deserialize_with = "crate::jsonx::any_i64")]
    pub playercount: i64,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
#[allow(non_snake_case)]
pub struct NewsEntry {
    #[serde(deserialize_with = "crate::jsonx::any_str")]
    pub Date: String,
    #[serde(deserialize_with = "crate::jsonx::nstr")]
    pub Title: String,
    #[serde(deserialize_with = "crate::jsonx::nstr")]
    pub Content: String,
}

pub enum Fetch<T> {
    Loading,
    Ready(T),
    Failed,
}

pub struct Status {
    /// NAT/UDP test finished – the play button may be shown.
    pub can_run: bool,
    pub game_running: bool,
    /// When the game process was started (for the running time on the Start page).
    pub game_started: Option<std::time::Instant>,
    pub server: Fetch<ServerState>,
    pub news: Fetch<Vec<NewsEntry>>,
    pub nat_type: String,
    pub sec_session: String,
    pub working: bool,
    pub discord_name: String,
    pub discord_avatar: Option<egui::ColorImage>,
    pub discord_avatar_rev: u64,
}

pub static STATUS: LazyLock<Mutex<Status>> = LazyLock::new(|| {
    Mutex::new(Status {
        can_run: false,
        game_running: false,
        game_started: None,
        server: Fetch::Loading,
        news: Fetch::Loading,
        nat_type: "Strict:UdpBlocked".into(),
        sec_session: String::new(),
        working: false,
        discord_name: String::new(),
        discord_avatar: None,
        discord_avatar_rev: 0,
    })
});

pub fn status() -> MutexGuard<'static, Status> {
    lock(&STATUS)
}

pub static PROFILES: LazyLock<Mutex<Vec<GameProfile>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub fn profiles() -> MutexGuard<'static, Vec<GameProfile>> {
    lock(&PROFILES)
}

pub fn current_profile() -> Option<GameProfile> {
    let idx = crate::db::get(|d| d.Usersettings.SelectedProfile);
    let p = profiles();
    usize::try_from(idx).ok().and_then(|i| p.get(i).cloned())
}

/// Mutate the selected profile in place and persist it to its `.profile` file.
pub fn update_current_profile(f: impl FnOnce(&mut GameProfile)) -> bool {
    let idx = crate::db::get(|d| d.Usersettings.SelectedProfile);
    let mut p = profiles();
    match usize::try_from(idx).ok().and_then(|i| p.get_mut(i)) {
        Some(profile) => {
            f(profile);
            profile.save()
        }
        None => false,
    }
}

/// Navigation requests coming from worker threads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NavRequest {
    LauncherUpdate,
}

pub static NAV: Mutex<Option<NavRequest>> = Mutex::new(None);

pub fn navigate(to: NavRequest) {
    *lock(&NAV) = Some(to);
    repaint();
}

/// Minimise / restore the launcher window from any thread.
pub fn set_minimized(min: bool) {
    // egui viewport commands sent from a worker thread are not reliably applied while the
    // window is idle, so use Win32 directly.
    // With the tray icon the window is hidden completely while playing (no taskbar button,
    // like the C# launcher's ShowInTaskbar = false); otherwise it is just minimised.
    match (min, crate::tray::active()) {
        (true, true) => crate::winutil::hide_own_window(),
        (true, false) => crate::winutil::show_own_window(true),
        (false, _) => crate::winutil::show_launcher(),
    }
    repaint();
}

/// Decodes PNG/JPEG bytes into an egui image (done on worker threads).
pub fn decode_image(bytes: &[u8], max_side: u32) -> Option<egui::ColorImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width() > max_side || img.height() > max_side {
        img.thumbnail(max_side, max_side)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

/// Small in-window notification (e.g. automatic cloud sync), shown for a few seconds.
pub struct Toast {
    pub text: String,
    pub ok: bool,
    pub since: std::time::Instant,
}

pub static TOAST: Mutex<Option<Toast>> = Mutex::new(None);

pub fn toast(text: String, ok: bool) {
    *lock(&TOAST) = Some(Toast { text, ok, since: std::time::Instant::now() });
    repaint();
}
