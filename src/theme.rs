//! Colour palettes (dark / light) and the appearance preferences (theme, text size, accent
//! colour, collapsed sidebar).
//! Preferences live in `Documents/Project-Paradise 2/launcher_ui.json` – not in `dbData.db`,
//! which the C# launcher rewrites without unknown keys.

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::RwLock;

#[derive(Clone, Copy)]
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
    pub blue: Color32,
    pub console: Color32,
    pub selection: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub const DARK: Palette = Palette {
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
    blue: rgb(0x6A, 0xB4, 0xFF),
    console: rgb(0x12, 0x14, 0x19),
    selection: rgb(0x1E, 0x7F, 0x76),
};

/// Near-black dark theme (good on OLED screens).
pub const MIDNIGHT: Palette = Palette {
    bg: rgb(0x0B, 0x0C, 0x10),
    sidebar: rgb(0x06, 0x07, 0x09),
    panel: rgb(0x16, 0x18, 0x1E),
    hover: rgb(0x22, 0x25, 0x2E),
    field: rgb(0x04, 0x05, 0x07),
    console: rgb(0x04, 0x05, 0x07),
    muted: rgb(0xAE, 0xA8, 0xA8),
    ..DARK
};

/// Blue-grey dark theme.
pub const GRAPHITE: Palette = Palette {
    bg: rgb(0x26, 0x32, 0x38),
    sidebar: rgb(0x1E, 0x28, 0x2D),
    panel: rgb(0x30, 0x3E, 0x45),
    hover: rgb(0x3C, 0x4C, 0x54),
    field: rgb(0x19, 0x22, 0x26),
    border: rgb(0x90, 0xA4, 0xAE),
    muted: rgb(0xB0, 0xBE, 0xC5),
    console: rgb(0x16, 0x1F, 0x23),
    ..DARK
};

pub const LIGHT: Palette = Palette {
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
    blue: rgb(0x1F, 0x5F, 0xBF),
    console: rgb(0x1E, 0x22, 0x2B),
    selection: rgb(0xA6, 0xE3, 0xDC),
};

static LIGHT_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Which dark palette is used: 0 = dark, 1 = midnight, 2 = graphite.
static DARK_VARIANT: AtomicU8 = AtomicU8::new(0);
/// The user accent (None = built-in) and the dark / light palettes with it applied.
static ACCENT: RwLock<Option<[u8; 3]>> = RwLock::new(None);
static CUSTOM: RwLock<Option<(Palette, Palette)>> = RwLock::new(None);

fn dark_base() -> Palette {
    match DARK_VARIANT.load(Ordering::Relaxed) {
        1 => MIDNIGHT,
        2 => GRAPHITE,
        _ => DARK,
    }
}

/// The active palette.
pub fn p() -> Palette {
    let light = LIGHT_ACTIVE.load(Ordering::Relaxed);
    if let Some((d, l)) = *CUSTOM.read().unwrap_or_else(|e| e.into_inner()) {
        return if light { l } else { d };
    }
    if light {
        LIGHT
    } else {
        dark_base()
    }
}

// ---------------------------------------------------------------- accent colour

/// Accent presets (name text id, colour as shown on the dark theme). The first one is the
/// built-in accent and is stored as "no custom accent".
pub const ACCENTS: [(usize, [u8; 3]); 14] = [
    (267, [0x27, 0xF5, 0xE0]),
    (268, [0x4D, 0xA3, 0xFF]),
    (269, [0xA7, 0x8B, 0xFA]),
    (270, [0xFF, 0x6F, 0xB5]),
    (271, [0xFF, 0x5A, 0x5A]),
    (272, [0xFF, 0x9F, 0x43]),
    (273, [0xF5, 0xC5, 0x42]),
    (274, [0x4A, 0xDE, 0x80]),
    (332, [0x81, 0x8C, 0xF8]),
    (333, [0x38, 0xBD, 0xF8]),
    (334, [0xE8, 0x79, 0xF9]),
    (335, [0xA3, 0xE6, 0x35]),
    (336, [0x6E, 0xE7, 0xB7]),
    (337, [0xC0, 0xC8, 0xD4]),
];

fn lin(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(c: Color32) -> f32 {
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// WCAG contrast ratio.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// The accent adjusted so text in it stays readable on the theme's background: lightened on
/// the dark theme, darkened on the light one (contrast ≥ 4.5 : 1).
pub fn adjust_accent(base: [u8; 3], light: bool) -> Color32 {
    let base = rgb(base[0], base[1], base[2]);
    let (bg, toward) = if light { (LIGHT.bg, Color32::BLACK) } else { (dark_base().bg, Color32::WHITE) };
    let mut t = 0.0;
    let mut c = base;
    while contrast(c, bg) < 4.5 && t < 1.0 {
        t += 0.04;
        c = mix(base, toward, t);
    }
    c
}

fn with_accent(mut pal: Palette, base: [u8; 3], light: bool) -> Palette {
    let a = adjust_accent(base, light);
    pal.accent = a;
    pal.on_accent = if contrast(a, Color32::BLACK) >= contrast(a, Color32::WHITE) { Color32::BLACK } else { Color32::WHITE };
    pal.selection = if light { mix(a, Color32::WHITE, 0.68) } else { mix(a, pal.bg, 0.45) };
    pal
}

/// Use `accent` (None = the built-in accent) for both themes.
pub fn set_accent(accent: Option<[u8; 3]>) {
    *ACCENT.write().unwrap_or_else(|e| e.into_inner()) = accent;
    let v = accent.map(|a| (with_accent(dark_base(), a, false), with_accent(LIGHT, a, true)));
    *CUSTOM.write().unwrap_or_else(|e| e.into_inner()) = v;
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
pub const THEME_MIDNIGHT: u8 = 3;
pub const THEME_GRAPHITE: u8 = 4;
/// Theme names in the settings (text ids), indexed by theme number.
pub const THEME_NAMES: [usize; 5] = [247, 248, 249, 330, 331];

/// Text size steps offered in the settings.
pub const TEXT_SCALES: [f32; 5] = [0.9, 1.0, 1.1, 1.25, 1.5];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct UiPrefs {
    pub theme: u8,
    pub text_scale: f32,
    /// Custom accent colour (RGB); None = built-in turquoise.
    pub accent: Option<[u8; 3]>,
    pub sidebar_collapsed: bool,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self { theme: THEME_SYSTEM, text_scale: 1.0, accent: None, sidebar_collapsed: false }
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
    if p.theme > THEME_GRAPHITE {
        p.theme = THEME_SYSTEM;
    }
    if p.accent == Some(ACCENTS[0].1) {
        p.accent = None;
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
        THEME_DARK | THEME_MIDNIGHT | THEME_GRAPHITE => false,
        _ => system_prefers_light(),
    }
}

/// Makes `theme` the active one (light / dark and which dark palette).
pub fn apply(theme: u8) {
    let variant = match theme {
        THEME_MIDNIGHT => 1,
        THEME_GRAPHITE => 2,
        _ => 0,
    };
    if DARK_VARIANT.swap(variant, Ordering::Relaxed) != variant {
        let accent = *ACCENT.read().unwrap_or_else(|e| e.into_inner());
        set_accent(accent);
    }
    set_light(resolve_light(theme));
}
