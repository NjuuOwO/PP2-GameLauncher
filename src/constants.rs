//! Constants and well-known paths (port of `Constans.cs`).

use std::path::PathBuf;
use std::sync::LazyLock;

pub const CDN: &str = "https://cdn.project-paradise2.de";
pub const MODLOADER: &str = "https://mods.project-paradise2.de/TDU2Mods";
pub const SERVER: &str = "proxy.project-paradise2.de";
/// Version of this (Rust) launcher: shown in the UI and compared with GitHub release tags.
pub const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// When the launcher was built (Unix seconds, UTC; set by `build.rs`).
const BUILD_EPOCH: &str = env!("PP2_BUILD_EPOCH");

/// Build time in the PC's local time zone, `YYYY-MM-DD HH:MM:SS` (24 h).
pub fn build_time() -> String {
    let secs: u64 = BUILD_EPOCH.parse().unwrap_or(0);
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    crate::winutil::to_local(t)
        .map(|l| format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", l.year, l.month, l.day, l.hour, l.minute, l.second))
        .unwrap_or_default()
}
/// Version of the C# launcher this one replaces. Still written where the game, the server or
/// the C# launcher read a launcher version (TDU2 registry key, `dbData.db`), so nothing that
/// checks it sees a "1.0" launcher as outdated.
pub const COMPAT_VERSION: &str = "3.1.8";
pub const SERVER_STATE_URL: &str = "http://194.164.199.240:8890/getwebsite";


/// `Documents/Project-Paradise 2/`
pub static DOCUMENTS_FOLDER: LazyLock<PathBuf> = LazyLock::new(|| {
    // Unit tests must never touch the real launcher data.
    if cfg!(test) {
        let d = std::env::temp_dir().join("pp2test-documents");
        let _ = std::fs::create_dir_all(d.join("Log"));
        return d;
    }
    // Debug builds only: run against a copy of the data instead of the real folder.
    if cfg!(debug_assertions) {
        if let Some(d) = std::env::var_os("PP2_DOCS_DIR") {
            return PathBuf::from(d);
        }
    }
    dirs::document_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Project-Paradise 2")
});

/// `Documents/Eden Games/Test Drive Unlimited 2/savegame/`
pub static SAVE_FOLDER: LazyLock<PathBuf> = LazyLock::new(|| {
    if cfg!(test) {
        return std::env::temp_dir().join("pp2test-savegame");
    }
    // Debug builds only: test cloud downloads against a copy of the savegame folder.
    if cfg!(debug_assertions) {
        if let Some(d) = std::env::var_os("PP2_SAVE_DIR") {
            return PathBuf::from(d);
        }
    }
    dirs::document_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Eden Games")
        .join("Test Drive Unlimited 2")
        .join("savegame")
});

pub fn profiles_dir() -> PathBuf {
    DOCUMENTS_FOLDER.join("GameProfiles")
}

pub fn backups_dir() -> PathBuf {
    DOCUMENTS_FOLDER.join("Local_Backups")
}

pub const BADWORDS: &[&str] = &[
    "idiot", "stupid", "moron", "loser", "retard", "dumb", "bastard", "asshole", "shit", "fuck",
    "fucker", "fucking", "bitch", "cunt", "dick", "prick", "cock", "pussy", "slut", "whore", "hoe",
    "twat", "bollocks", "wanker", "fag", "faggot", "dyke", "tranny", "queer", "gay", "homo", "spic",
    "kike", "chink", "gook", "nigger", "nigga", "arsch", "arschloch", "scheisse", "scheiße",
    "wichser", "fotze", "hure", "schlampe", "nutte", "opfer", "spast", "spasti", "dummkopf",
    "blödmann", "hurensohn", "missgeburt", "gaylord", "f4g", "f@g", "b1tch", "slvt", "wh0re",
    "phaggot", "niga", "ni99er", "ni99a", "biatch", "fukk", "fucc", "shiit",
];

/// Embedded server connection file (`GamePC.cpr`).
pub static GAMEPC_CPR: &[u8] = include_bytes!("../assets/GamePC.cpr");
pub static LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");
