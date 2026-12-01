//! Launcher settings database (port of `Database/*`).
//! The file format (`Documents/Project-Paradise 2/dbData.db`, JSON) is kept identical so the
//! Rust launcher can read the settings written by the C# launcher and vice versa.
#![allow(non_snake_case)]

use crate::constants::{DOCUMENTS_FOLDER, LAUNCHER_VERSION};
use crate::jsonx::nstr;
use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::{LazyLock, Mutex};

pub const BACKUP_ON_START: u8 = 0;
pub const BACKUP_ON_CLOSE: u8 = 1;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Usersettings {
    #[serde(deserialize_with = "nstr")]
    pub Launcherverion: String,
    #[serde(deserialize_with = "nstr")]
    pub Ingamename: String,
    pub Mutexlivetime: i32,
    pub Acountname: Option<String>,
    pub Accountpassword: Option<String>,
    pub IsLogged: bool,
    #[serde(deserialize_with = "nstr")]
    pub Gamedirectory: String,
    #[serde(deserialize_with = "nstr")]
    pub ExePath: String,
    #[serde(deserialize_with = "nstr")]
    pub FileVersion: String,
    #[serde(deserialize_with = "nstr")]
    pub ProductVersion: String,
    pub Onlinemode: bool,
    pub Packedgame: bool,
    pub DiscordRPC: bool,
    pub Autoupdatecheck: bool,
    pub UpnpWorker: bool,
    pub Launcherlogging: bool,
    #[serde(deserialize_with = "nstr")]
    pub Userlang: String,
    pub LangId: i32,
    pub IsSteambuild: bool,
    pub LocalBackup: bool,
    pub NumOfBackups: i32,
    pub BackupType: u8,
    pub SelectedProfile: i32,
}

impl Default for Usersettings {
    fn default() -> Self {
        Self {
            Launcherverion: LAUNCHER_VERSION.into(),
            Ingamename: String::new(),
            Mutexlivetime: 30,
            Acountname: None,
            Accountpassword: None,
            IsLogged: false,
            Gamedirectory: String::new(),
            ExePath: String::new(),
            FileVersion: String::new(),
            ProductVersion: String::new(),
            Onlinemode: true,
            Packedgame: true,
            DiscordRPC: true,
            Autoupdatecheck: true,
            UpnpWorker: true,
            Launcherlogging: true,
            Userlang: "en-EN".into(),
            LangId: 1,
            IsSteambuild: false,
            LocalBackup: false,
            NumOfBackups: 2,
            BackupType: BACKUP_ON_START,
            SelectedProfile: 0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct PP2Database {
    pub Usersettings: Usersettings,
    #[serde(deserialize_with = "nstr")]
    pub DatabaseVersion: String,
}

impl Default for PP2Database {
    fn default() -> Self {
        Self { Usersettings: Usersettings::default(), DatabaseVersion: "2.0.0".into() }
    }
}

static DB: LazyLock<Mutex<PP2Database>> = LazyLock::new(|| Mutex::new(PP2Database::default()));

/// Read a value from the settings.
pub fn get<R>(f: impl FnOnce(&PP2Database) -> R) -> R {
    f(&DB.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Mutate the settings (does not persist, call [`save`]).
pub fn set<R>(f: impl FnOnce(&mut PP2Database) -> R) -> R {
    f(&mut DB.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Mutate and persist.
pub fn update<R>(f: impl FnOnce(&mut PP2Database) -> R) -> R {
    let r = set(f);
    save();
    r
}

fn db_path() -> std::path::PathBuf {
    DOCUMENTS_FOLDER.join("dbData.db")
}

/// Set when this start created `dbData.db` (first launcher start on this PC).
pub static FIRST_RUN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn read() {
    let before = get(|d| d.DatabaseVersion.clone());
    if let Some(local) = dirs::data_local_dir() {
        let _ = fs::create_dir_all(local.join("PP2"));
    }
    let path = db_path();
    if path.exists() {
        match fs::read_to_string(&path).map(|s| serde_json::from_str::<PP2Database>(s.trim_start_matches('\u{feff}'))) {
            Ok(Ok(db)) => set(|d| *d = db),
            Ok(Err(e)) => crate::error!("Failed Deserialize Database: {e}"),
            Err(e) => crate::error!("Failed Open Database: {e}"),
        }
    } else {
        FIRST_RUN.store(true, std::sync::atomic::Ordering::Relaxed);
        save();
        first_install_page();
    }
    crate::info!(
        "Database Loadet Version: {} launcher used: {}",
        get(|d| d.DatabaseVersion.clone()),
        before
    );
    set(|d| d.Usersettings.Launcherverion = LAUNCHER_VERSION.into());
}

pub fn save() {
    let json = get(crate::jsonx::to_pretty);
    let _ = fs::create_dir_all(&*DOCUMENTS_FOLDER);
    if let Err(e) = fs::write(db_path(), json) {
        crate::error!("Failed Write Database: {e}");
    }
}

/// New user: write the localized install guide and open it in the browser.
fn first_install_page() {
    let locale = crate::winutil::user_locale();
    let lang = locale.split('-').next().unwrap_or("en").to_ascii_lowercase();
    crate::info!("Current Language: {lang} new user Install, Call Install File");
    let path = DOCUMENTS_FOLDER.join("install.html");
    // Debug builds with a test documents folder: write the page, but do not open a browser.
    if cfg!(debug_assertions) && std::env::var_os("PP2_DOCS_DIR").is_some() {
        let _ = fs::write(&path, install_guide(&lang));
        return;
    }
    if fs::write(&path, install_guide(&lang)).is_ok() {
        crate::winutil::shell_open(&path.to_string_lossy());
    }
}

/// The install guides share their screenshots (German has its own set), so the exe embeds
/// each PNG once and the page text with `{{IMG1}}`..`{{IMG5}}` placeholders; the page is put
/// together with the images inlined as data URIs (≈5 MB smaller exe than 7 complete pages).
pub(crate) fn install_guide(lang: &str) -> String {
    use base64::Engine;
    const COMMON: [&[u8]; 5] = [
        include_bytes!("../assets/guide/1.png"),
        include_bytes!("../assets/guide/2.png"),
        include_bytes!("../assets/guide/3.png"),
        include_bytes!("../assets/guide/4.png"),
        include_bytes!("../assets/guide/5.png"),
    ];
    const GERMAN: [&[u8]; 5] = [
        include_bytes!("../assets/guide/de-1.png"),
        include_bytes!("../assets/guide/de-2.png"),
        include_bytes!("../assets/guide/de-3.png"),
        include_bytes!("../assets/guide/de-4.png"),
        include_bytes!("../assets/guide/de-5.png"),
    ];
    let (template, images) = match lang {
        "de" => (include_str!("../assets/guide/de.htm"), &GERMAN),
        "ru" => (include_str!("../assets/guide/ru.htm"), &COMMON),
        "es" => (include_str!("../assets/guide/es.htm"), &COMMON),
        "fr" => (include_str!("../assets/guide/fr.htm"), &COMMON),
        "pl" => (include_str!("../assets/guide/pl.htm"), &COMMON),
        "pt" => (include_str!("../assets/guide/pg.htm"), &COMMON),
        _ => (include_str!("../assets/guide/en.htm"), &COMMON),
    };
    let mut html = template.to_string();
    for (i, png) in images.iter().enumerate() {
        let uri = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
        html = html.replace(&format!("{{{{IMG{}}}}}", i + 1), &uri);
    }
    html
}
