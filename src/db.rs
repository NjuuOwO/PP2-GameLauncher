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
    let html: &[u8] = match lang.as_str() {
        "de" => include_bytes!("../assets/pp2-de.htm"),
        "ru" => include_bytes!("../assets/pp2-ru.htm"),
        "es" => include_bytes!("../assets/pp2-es.htm"),
        "fr" => include_bytes!("../assets/pp2-fr.htm"),
        "pl" => include_bytes!("../assets/pp2-pl.htm"),
        "pt" => include_bytes!("../assets/pp2-pg.htm"),
        _ => include_bytes!("../assets/pp2-en.htm"),
    };
    let path = DOCUMENTS_FOLDER.join("install.html");
    if fs::write(&path, html).is_ok() {
        crate::winutil::shell_open(&path.to_string_lossy());
    }
}
