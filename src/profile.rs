//! Game profiles (port of `Utils/GameProfile.cs` + `GameProfileReader.cs`).
//! Stored as `Documents/Project-Paradise 2/GameProfiles/<name>.profile` in the same JSON shape.
#![allow(non_snake_case)]

use crate::constants::{profiles_dir, LAUNCHER_VERSION};
use crate::jsonx::{any_i64, nstr, nvec};
use crate::lang::t;
use crate::registry;
use crate::winutil::{self, Icon};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const BUILD_PACKED: u8 = 0;
pub const BUILD_UNPACKED: u8 = 1;

pub const GT_NONE: u8 = 0;
pub const GT_TDU1: u8 = 1;
pub const GT_TDU2: u8 = 2;
pub const GT_TDU2DEV: u8 = 3;

/// Mutex names the game checks: online / offline (TDU2 only).
pub const RUNTYPE: [&str; 2] = ["44938b8f", "957e4cc3"];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ModFile {
    #[serde(deserialize_with = "nstr")]
    pub FileName: String,
    #[serde(deserialize_with = "nstr")]
    pub FilePath: String,
    #[serde(deserialize_with = "any_i64")]
    pub FileSize: i64,
    #[serde(deserialize_with = "nstr")]
    pub FileHash: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Gamemod {
    pub ModId: i32,
    #[serde(deserialize_with = "nstr")]
    pub Name: String,
    #[serde(deserialize_with = "nstr")]
    pub Version: String,
    #[serde(deserialize_with = "nstr")]
    pub Installed: String,
    pub Packed: bool,
    #[serde(deserialize_with = "nvec")]
    pub Files: Vec<ModFile>,
    /// Mod browser project (`<creator>/<project>`) – lets the launcher check for updates without
    /// scanning every mod. Not written by the C# launcher (empty for its installs).
    #[serde(deserialize_with = "nstr")]
    pub ProjectName: String,
    #[serde(deserialize_with = "nstr")]
    pub ModCreator: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct GameProfile {
    pub Usermods: Vec<Gamemod>,
    pub Build: u8,
    pub Gametype: u8,
    #[serde(deserialize_with = "nstr")]
    pub Profilename: String,
    #[serde(deserialize_with = "nstr")]
    pub Gamepath: String,
    #[serde(deserialize_with = "nstr")]
    pub Basedir: String,
    #[serde(deserialize_with = "nstr")]
    pub Executable: String,
    #[serde(deserialize_with = "nstr")]
    pub Arguments: String,
    #[serde(deserialize_with = "nstr")]
    pub ProductVersion: String,
    #[serde(deserialize_with = "nstr")]
    pub FileVersion: String,
    #[serde(deserialize_with = "nstr")]
    pub Version: String,
    #[serde(deserialize_with = "nstr")]
    pub InternalName: String,
    pub IsDebug: bool,
    pub SteamBuild: bool,
    pub ModBrowserAktive: bool,
    pub LAAEnabled: bool,
    pub HighPrio: bool,
    pub UseMoreCores: bool,
    pub VehicleDirt: bool,
    pub VehicleDamage: bool,
    pub OnlineMode: bool,
}

impl Default for GameProfile {
    fn default() -> Self {
        Self {
            Usermods: Vec::new(),
            Build: BUILD_PACKED,
            Gametype: GT_NONE,
            Profilename: String::new(),
            Gamepath: String::new(),
            Basedir: String::new(),
            Executable: String::new(),
            Arguments: String::new(),
            ProductVersion: String::new(),
            FileVersion: String::new(),
            Version: String::new(),
            InternalName: String::new(),
            IsDebug: false,
            SteamBuild: false,
            ModBrowserAktive: false,
            LAAEnabled: false,
            HighPrio: false,
            UseMoreCores: false,
            VehicleDirt: true,
            VehicleDamage: true,
            OnlineMode: true,
        }
    }
}

const SELECTOR_TITLE: &str = "Project Paradise 2 - Test Drive Unlimited 2 Game Selector";

pub fn gametype_name(g: u8) -> &'static str {
    match g {
        GT_TDU1 => "TDU1",
        GT_TDU2 => "TDU2",
        GT_TDU2DEV => "TDU2Dev",
        _ => "none",
    }
}

pub fn build_name(b: u8) -> &'static str {
    if b == BUILD_UNPACKED {
        "Unpacked"
    } else {
        "Packed"
    }
}

fn ends_with_ci(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len() && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// Directory of the game executable.
pub fn base_dir_of(gamepath: &str) -> String {
    Path::new(gamepath).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
}

pub fn detect_gametype(gamepath: &str) -> u8 {
    if ends_with_ci(gamepath, "TestDriveUnlimited.exe") {
        GT_TDU1
    } else if ends_with_ci(gamepath, "TestDrive2Dev.exe") {
        GT_TDU2DEV
    } else if ends_with_ci(gamepath, "TestDrive2.exe") {
        GT_TDU2
    } else {
        GT_NONE
    }
}

impl GameProfile {
    /// Creates a profile and inspects the selected executable. Asks the same Steam / unpacked
    /// questions as the C# launcher (blocking message boxes).
    pub fn create(name: &str, gamepath: &str, arguments: &str) -> Result<Self, String> {
        if name.trim().is_empty() || gamepath.trim().is_empty() {
            return Err("Profilename and Executable cannot be null or empty.".into());
        }
        let mut p = GameProfile {
            Profilename: name.to_string(),
            Gamepath: gamepath.to_string(),
            Arguments: arguments.to_string(),
            ..Default::default()
        };
        if Path::new(gamepath).is_file() {
            if let Some(v) = winutil::file_version(gamepath) {
                p.ProductVersion = v.product_version.clone();
                p.FileVersion = v.file_version;
                p.Version = v.product_version;
                p.InternalName = v.internal_name;
                p.IsDebug = v.is_debug;
            }
            p.Gametype = detect_gametype(gamepath);
            p.Basedir = base_dir_of(gamepath);
            p.Executable = match p.Gametype {
                GT_TDU1 => "TestDrive.exe".into(),
                GT_TDU2 => "TestDrive2.exe".into(),
                GT_TDU2DEV => "TestDrive2Dev.exe".into(),
                _ => Path::new(gamepath).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(),
            };
            if p.Gametype == GT_TDU2 {
                let base = PathBuf::from(&p.Basedir);
                if base.join("steam_api.dll").exists() {
                    p.SteamBuild = true;
                    if !winutil::ask(&t(111), "Project Paradise 2 - Test Drive Unlimited Game Selector") {
                        p.SteamBuild = false;
                        let _ = fs::rename(base.join("steam_api.dll"), base.join("steam_api.dll.backup"));
                    }
                }
                let unpacked = base.join("Euro").join("Bnk").join("database").join("db_data.cpr").exists()
                    || base.join("Unknown_bin").is_dir()
                    || base.join("TDU2_Unpacked_Uninstall.exe").exists();
                if unpacked {
                    if winutil::ask(&t(112), SELECTOR_TITLE) {
                        crate::db::set(|d| d.Usersettings.Packedgame = false);
                        p.ModBrowserAktive = false;
                        p.Build = BUILD_UNPACKED;
                        winutil::message(&t(113), SELECTOR_TITLE, Icon::Warning);
                    } else {
                        crate::db::set(|d| d.Usersettings.Packedgame = true);
                        p.ModBrowserAktive = true;
                        winutil::message(&t(114), SELECTOR_TITLE, Icon::Error);
                    }
                }
            }
        }
        crate::info!(
            "Launcher Gameprofile Created ({}) Game: {}-{} Gamepath: {} Version: {} Debug: {}",
            p.Profilename,
            gametype_name(p.Gametype),
            build_name(p.Build),
            p.Basedir,
            p.ProductVersion,
            p.IsDebug
        );
        Ok(p)
    }

    pub fn is_tdu2(&self) -> bool {
        self.Gametype == GT_TDU2 || self.Gametype == GT_TDU2DEV
    }

    pub fn mutex_name(&self) -> &'static str {
        if self.is_tdu2() {
            if self.OnlineMode {
                RUNTYPE[0]
            } else {
                RUNTYPE[1]
            }
        } else {
            ""
        }
    }

    pub fn launch_arguments(&self) -> String {
        let mut s = format!(" {}", self.Arguments);
        if self.HighPrio {
            s += " -high";
        }
        if self.UseMoreCores {
            s += " -USEALLAVAILABLECORES";
        }
        s
    }

    pub fn file_path(&self) -> PathBuf {
        profile_file(&self.Profilename)
    }

    /// `GameProfile.Update()` – persists the profile.
    pub fn save(&self) -> bool {
        let _ = fs::create_dir_all(profiles_dir());
        match fs::write(self.file_path(), crate::jsonx::to_pretty(self)) {
            Ok(_) => true,
            Err(e) => {
                crate::error!("Failed to save profile {}: {e}", self.Profilename);
                false
            }
        }
    }

    pub fn update_registry(&self) {
        if self.Gametype == GT_TDU1 {
            return;
        }
        let steam = self.SteamBuild;
        registry::ensure_keys(steam);
        let exe_dir = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "Uplauncher.exe".into());
        registry::update_path(&format!(r"{}\TestDrive2.exe", self.Basedir), &self.Basedir, &exe_dir, steam);
        let locale = winutil::user_locale();
        let mut parts = locale.split('-');
        let lang = parts.next().unwrap_or("en").to_string();
        let region = parts.last().unwrap_or("US").to_string();
        registry::update_key("AudioLib", "DirectSound", steam);
        registry::update_key("GameProductVersion", &self.ProductVersion, steam);
        registry::update_key("languagePack", region_from_country(&region), steam);
        registry::update_key("language", &lang, steam);
        registry::update_key("Project-Paradise2", LAUNCHER_VERSION, steam);
        if let Ok(serial) = fs::read_to_string(Path::new(&self.Basedir).join("key.txt")) {
            registry::update_key("Serial", &serial, steam);
        }
        let nat = crate::state::status().nat_type.clone();
        registry::update_key("NetworkNatType", &nat, steam);
    }

    pub fn is_mod_installed(&self, name: &str) -> bool {
        self.Usermods.iter().any(|m| m.Name == name)
    }

    pub fn installed_version_matches(&self, name: &str, version: &str) -> bool {
        self.Usermods.iter().find(|m| m.Name == name).is_some_and(|m| m.Version == version)
    }

    /// Returns true when the mod was newly added (the original then counts a download).
    #[allow(clippy::too_many_arguments)]
    pub fn add_mod(&mut self, mod_id: i32, name: &str, version: &str, mod_type: i64, files: Vec<ModFile>, project: &str, creator: &str) -> bool {
        if let Some(m) = self.Usermods.iter_mut().find(|m| m.Name == name) {
            m.Version = version.into();
            m.Files = files;
            m.ProjectName = project.into();
            m.ModCreator = creator.into();
            return false;
        }
        self.Usermods.push(Gamemod {
            ModId: mod_id,
            Name: name.into(),
            Version: version.into(),
            Installed: winutil::now_string(),
            Packed: mod_type == 1,
            Files: files,
            ProjectName: project.into(),
            ModCreator: creator.into(),
        });
        true
    }
}

pub fn profile_file(name: &str) -> PathBuf {
    profiles_dir().join(format!("{name}.profile"))
}

/// Reads all `*.profile` files (sorted by file name, like NTFS enumeration order).
pub fn read_all() -> Vec<GameProfile> {
    let dir = profiles_dir();
    if !dir.is_dir() {
        if let Err(e) = fs::create_dir_all(&dir) {
            crate::error!("Failed to create directory: {} {e}", dir.display());
        }
        return Vec::new();
    }
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("profile")))
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|p| p.file_name().map(|f| f.to_string_lossy().to_lowercase()));
    files
        .into_iter()
        .filter_map(|f| {
            let text = fs::read_to_string(&f).ok()?;
            match serde_json::from_str::<GameProfile>(text.trim_start_matches('\u{feff}')) {
                Ok(p) => Some(p),
                Err(e) => {
                    crate::error!("JSON deserialization failed for file: {} {e}", f.display());
                    None
                }
            }
        })
        .collect()
}

/// Toggles the Large-Address-Aware flag in the PE header.
pub fn set_large_address_aware(exe: &str, enable: bool) -> bool {
    let res = (|| -> std::io::Result<bool> {
        let mut f = fs::OpenOptions::new().read(true).write(true).open(exe)?;
        let mut b4 = [0u8; 4];
        f.seek(SeekFrom::Start(0x3C))?;
        f.read_exact(&mut b4)?;
        let pe = u32::from_le_bytes(b4) as u64;
        let mut b2 = [0u8; 2];
        f.seek(SeekFrom::Start(pe + 0x18))?;
        f.read_exact(&mut b2)?;
        let magic = u16::from_le_bytes(b2);
        if magic != 0x10B && magic != 0x20B {
            crate::error!("Error: Not a valid PE file.");
            return Ok(false);
        }
        f.seek(SeekFrom::Start(pe + 0x16))?;
        f.read_exact(&mut b2)?;
        let mut ch = u16::from_le_bytes(b2);
        let new = if enable { ch | 0x0020 } else { ch & !0x0020 };
        if new != ch {
            ch = new;
            f.seek(SeekFrom::Start(pe + 0x16))?;
            f.write_all(&ch.to_le_bytes())?;
        }
        Ok(true)
    })();
    match res {
        Ok(ok) => {
            if ok {
                crate::info!("LAA flag has been successfully {}!", if enable { "enabled" } else { "disabled" });
            }
            ok
        }
        Err(e) => {
            crate::error!("Error modifying EXE: {e}");
            false
        }
    }
}

/// Patches a single byte (vehicle dirt / damage switches): 0x44 = on, 0x42 = off.
pub fn edit_exe(offset: u64, value: bool, exe: &str) -> bool {
    let res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new().write(true).open(exe)?;
        f.seek(SeekFrom::Start(offset))?;
        f.write_all(&[if value { 0x44 } else { 0x42 }])
    })();
    if let Err(e) = &res {
        crate::error!("Failed set: 0x{offset:X} reason: {e}");
    }
    res.is_ok()
}

/// `Utils.GetRegionFromCountryCode`
pub fn region_from_country(code: &str) -> &'static str {
    match code.to_ascii_uppercase().as_str() {
        "RU" | "DE" | "FR" | "IT" | "GB" | "ES" | "PL" | "SE" | "NL" | "BE" | "FI" | "AT" | "CH" | "NO" | "DK" | "PT" | "GR"
        | "HU" | "CZ" | "RO" | "BG" | "SK" | "HR" | "SI" | "EE" | "LT" | "LV" | "CY" | "IS" | "EU" => "EU",
        "US" | "CA" | "MX" | "NA" => "NA",
        "BR" | "AR" | "CL" | "CO" | "PE" | "VE" | "EC" | "UY" | "PY" | "BO" | "SR" | "GY" => "SA",
        "IN" | "CN" | "JP" | "KR" | "ID" | "PH" | "SG" | "TH" | "MY" | "VN" | "PK" | "BD" | "MM" | "LK" | "KH" | "NP" | "LA"
        | "MN" | "APAC" => "APAC",
        "ZA" | "NG" | "EG" | "KE" | "MA" | "DZ" | "ET" | "GH" | "UG" | "CI" | "CM" | "SN" | "TN" | "ZW" | "MZ" | "AO" => "AF",
        "AU" | "NZ" => "OCE",
        "SA" | "AE" | "IQ" | "JO" | "LB" | "SY" | "KW" | "OM" | "YE" | "BH" | "QA" => "ME",
        "LATAM" => "LATAM",
        _ => "Unknown",
    }
}

/// Size of a directory tree in bytes.
pub fn dir_size(path: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&dir) {
            for e in rd.flatten() {
                match e.file_type() {
                    Ok(ft) if ft.is_dir() => stack.push(e.path()),
                    Ok(_) => total += e.metadata().map(|m| m.len()).unwrap_or(0),
                    Err(_) => {}
                }
            }
        }
    }
    total
}
