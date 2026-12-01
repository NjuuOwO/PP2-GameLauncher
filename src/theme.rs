//! Colour palettes (dark / light) and the appearance preferences (theme, text size).
//! Preferences live in `Documents/Project-Paradise 2/launcher_ui.json` – not in `dbData.db`,
//! which the C# launcher rewrites without unknown keys.

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Palette {
    pub bg: Color32,
    pub sidebar: Color32,
    pub panel: Color32,
    pub hover: Color32,
    pub field: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// Accent for text, outlines and fills.
    pub accent: Color32,
    /// Text drawn on an accent fill.
    pub on_accent: Color32,
    pub red: Color32,
    pub green: Color32,
    pub orange: Color32,
    pub wheat: Color32,
    pub olive: Color32,
    pub console: Color32,
    pub selection: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub static DARK: Palette = Palette {
    bg: rgb(0x20, 0x23, 0x2B),
    sidebar: rgb(0x19, 0x1B, 0x22),
    panel: rgb(0x2A, 0x2E, 0x38),
    hover: rgb(0x36, 0x3B, 0x48),
    field: rgb(0x16, 0x18, 0x1E),
    border: rgb(0x8A, 0x93, 0xA6),
    text: rgb(0xF1, 0xF1, 0xF1),
    muted: rgb(0xB4, 0xA5, 0xA5),
    accent: rgb(0x27, 0xF5, 0xE0),
    on_accent: Color32::BLACK,
    red: rgb(0xD9, 0x41, 0x41),
    green: rgb(0x3C, 0xB3, 0x71),
    orange: rgb(0xFF, 0xA5, 0x00),
    wheat: rgb(0xF5, 0xDE, 0xB3),
    olive: rgb(0x8F, 0xB0, 0x4A),
    console: rgb(0x12, 0x14, 0x19),
    selection: rgb(0x1E, 0x7F, 0x76),
};

pub static LIGHT: Palette = Palette {
    bg: rgb(0xF2, 0xF4, 0xF7),
    sidebar: rgb(0xE3, 0xE7, 0xED),
    panel: rgb(0xFF, 0xFF, 0xFF),
    hover: rgb(0xE6, 0xEB, 0xF2),
    field: rgb(0xF7, 0xF8, 0xFA),
    border: rgb(0x6B, 0x74, 0x85),
    text: rgb(0x1C, 0x20, 0x2B),
    muted: rgb(0x5E, 0x67, 0x77),
    accent: rgb(0x0B, 0x8A, 0x7E),
    on_accent: Color32::WHITE,
    red: rgb(0xC6, 0x28, 0x28),
    green: rgb(0x1E, 0x7E, 0x45),
    orange: rgb(0xB8, 0x5C, 0x00),
    wheat: rgb(0x6B, 0x4F, 0x1D),
    olive: rgb(0x4E, 0x6E, 0x12),
    console: rgb(0x1E, 0x22, 0x2B),
    selection: rgb(0xA6, 0xE3, 0xDC),
};

static LIGHT_ACTIVE: AtomicBool = AtomicBool::new(false);

/// The active palette.
pub fn p() -> &'static Palette {
    if LIGHT_ACTIVE.load(Ordering::Relaxed) {
        &LIGHT
    } else {
        &DARK
    }
}

pub fn is_light() -> bool {
    LIGHT_ACTIVE.load(Ordering::Relaxed)
}

pub fn set_light(light: bool) {
    LIGHT_ACTIVE.store(light, Ordering::Relaxed);
}

// ---------------------------------------------------------------- preferences

pub const THEME_SYSTEM: u8 = 0;
pub const THEME_DARK: u8 = 1;
pub const THEME_LIGHT: u8 = 2;

/// Text size steps offered in the settings.
pub const TEXT_SCALES: [f32; 5] = [0.9, 1.0, 1.1, 1.25, 1.5];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct UiPrefs {
    pub theme: u8,
    pub text_scale: f32,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self { theme: THEME_SYSTEM, text_scale: 1.0 }
    }
}

fn prefs_path() -> std::path::PathBuf {
    crate::constants::DOCUMENTS_FOLDER.join("launcher_ui.json")
}

pub fn load() -> UiPrefs {
    let mut p: UiPrefs = std::fs::read(prefs_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if !TEXT_SCALES.iter().any(|s| (s - p.text_scale).abs() < 0.001) {
        p.text_scale = 1.0;
    }
    if p.theme > THEME_LIGHT {
        p.theme = THEME_SYSTEM;
    }
    p
}

pub fn save(p: &UiPrefs) {
    let _ = std::fs::create_dir_all(&*crate::constants::DOCUMENTS_FOLDER);
    if let Err(e) = std::fs::write(prefs_path(), crate::jsonx::to_pretty(p)) {
        crate::error!("Failed to save launcher_ui.json: {e}");
    }
}

/// Windows "apps use light theme" setting.
pub fn system_prefers_light() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .map(|v| v == 1)
        .unwrap_or(false)
}

pub fn resolve_light(theme: u8) -> bool {
    match theme {
        THEME_LIGHT => true,
        THEME_DARK => false,
        _ => system_prefers_light(),
    }
}
