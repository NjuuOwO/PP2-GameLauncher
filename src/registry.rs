//! TDU2 registry keys (port of `Utils/Regestry.cs`).
//! All access goes to the 32-bit registry view (`WOW6432Node`), exactly like the x86 C# build.

use winreg::enums::*;
use winreg::RegKey;

const NON_STEAM: &str = r"SOFTWARE\Atari\TDU2";
const STEAM: &str = r"SOFTWARE\Atari\TDU2\Steam";

fn subkey(is_steam: bool) -> &'static str {
    if is_steam {
        STEAM
    } else {
        NON_STEAM
    }
}

fn hklm() -> RegKey {
    RegKey::predef(HKEY_LOCAL_MACHINE)
}

fn open_read(path: &str) -> Option<RegKey> {
    hklm().open_subkey_with_flags(path, KEY_READ | KEY_WOW64_32KEY).ok()
}

fn open_write(path: &str) -> std::io::Result<RegKey> {
    hklm()
        .open_subkey_with_flags(path, KEY_ALL_ACCESS | KEY_WOW64_32KEY)
        .or_else(|_| hklm().create_subkey_with_flags(path, KEY_ALL_ACCESS | KEY_WOW64_32KEY).map(|(k, _)| k))
}

fn read_value_string(key: &RegKey, name: &str) -> Option<String> {
    if let Ok(s) = key.get_value::<String, _>(name) {
        return Some(s);
    }
    key.get_value::<u32, _>(name).ok().map(|v| v.to_string())
}

/// Install dir from the registry, falls back to `Common Files (x86)` like the original.
pub fn get_path() -> String {
    for p in [STEAM, NON_STEAM] {
        if let Some(k) = open_read(p) {
            if let Some(v) = read_value_string(&k, "installdir") {
                if !v.is_empty() {
                    return v;
                }
            }
        }
    }
    std::env::var("CommonProgramFiles(x86)").unwrap_or_default()
}

/// Ensures all expected values exist (empty string when missing).
pub fn ensure_keys(is_steam: bool) -> bool {
    const KEYS: [&str; 12] = [
        "AudioLib", "ExePath", "GameProductVersion", "GUID", "installdir", "language", "languagePack",
        "LauncherPath", "NetworkNatType", "GameLastPlayerId", "Serial", "Project-Paradise2",
    ];
    match open_write(subkey(is_steam)) {
        Ok(k) => {
            for name in KEYS {
                if k.get_raw_value(name).is_err() {
                    let _ = k.set_value(name, &"");
                }
            }
            true
        }
        Err(e) => {
            crate::error!("Could not open or create registry key: {} ({e})", subkey(is_steam));
            false
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AudioMode {
    DirectSound,
    XAudio2,
}

impl AudioMode {
    pub fn as_str(self) -> &'static str {
        match self {
            AudioMode::DirectSound => "DirectSound",
            AudioMode::XAudio2 => "XAudio2",
        }
    }
}

pub fn audio_mode() -> AudioMode {
    // Same precedence as the original: any key set to XAudio2 wins.
    let mut mode = AudioMode::DirectSound;
    for p in [NON_STEAM, STEAM] {
        if let Some(k) = open_read(p) {
            if read_value_string(&k, "AudioLib").is_some_and(|v| v.eq_ignore_ascii_case("XAudio2")) {
                mode = AudioMode::XAudio2;
            }
        }
    }
    mode
}

pub fn set_audio_mode(mode: AudioMode) -> bool {
    let mut ok = true;
    for p in [NON_STEAM, STEAM] {
        match open_write(p) {
            Ok(k) => ok &= k.set_value("AudioLib", &mode.as_str()).is_ok(),
            Err(e) => {
                crate::error!("Could not open or create registry key: {p} ({e})");
                ok = false;
            }
        }
    }
    ok
}

pub fn update_path(game_exe: &str, installdir: &str, launcher_path: &str, is_steam: bool) -> bool {
    match open_write(subkey(is_steam)) {
        Ok(k) => {
            let a = k.set_value("ExePath", &game_exe).is_ok();
            let b = k.set_value("installdir", &installdir).is_ok();
            let c = k.set_value("LauncherPath", &launcher_path).is_ok();
            a && b && c
        }
        Err(e) => {
            crate::error!("Access denied: {e}");
            false
        }
    }
}

pub fn update_key(name: &str, value: &str, is_steam: bool) -> bool {
    match open_write(subkey(is_steam)) {
        Ok(k) => k.set_value(name, &value).is_ok(),
        Err(e) => {
            crate::error!("Access denied writing {name}: {e}");
            false
        }
    }
}

/// `GameLastPlayerId`, -1 when not available.
pub fn user_id() -> i64 {
    for p in [NON_STEAM, STEAM] {
        if let Some(k) = open_read(p) {
            if let Some(v) = read_value_string(&k, "GameLastPlayerId") {
                if let Ok(id) = v.trim().parse::<i64>() {
                    return id;
                }
            }
        }
    }
    -1
}

// ---------------------------------------------------------------- VC++ redistributables

#[derive(Clone, Copy)]
pub enum Redist {
    Vc2005x86,
    Vc2005x64,
    Vc2008x86,
    Vc2008x64,
    Vc2010x86,
    Vc2010x64,
    Vc2012x86,
    Vc2012x64,
    Vc2013x86,
    Vc2013x64,
}

/// Port of `RedistributablePackage.IsInstalled` (32-bit view, as the original ran as x86).
pub fn redist_installed(r: Redist) -> bool {
    let (path, prefix): (&str, Option<&str>) = match r {
        Redist::Vc2013x86 => (r"SOFTWARE\Classes\Installer\Dependencies\{f65db027-aff3-4070-886a-0d87064aabb1}", Some("12")),
        Redist::Vc2013x64 => (r"SOFTWARE\Classes\Installer\Dependencies\{050d4fc8-5d48-4b8f-8972-47c82c46020f}", Some("12")),
        Redist::Vc2012x86 => (r"SOFTWARE\Classes\Installer\Dependencies\{33d1fd90-4274-48a1-9bc1-97e33d9c2d6f}", Some("11")),
        Redist::Vc2012x64 => (r"SOFTWARE\Classes\Installer\Dependencies\{ca67548a-5ebe-413a-b50c-4b9ceb6d66c6}", Some("11")),
        Redist::Vc2010x86 => (r"SOFTWARE\Classes\Installer\Products\1D5E3C0FEDA1E123187686FED06E995A", None),
        Redist::Vc2010x64 => (r"SOFTWARE\Classes\Installer\Products\1926E8D15D0BCE53481466615F760A7F", None),
        Redist::Vc2008x86 => (r"SOFTWARE\Classes\Installer\Products\6E815EB96CCE9A53884E7857C57002F0", None),
        Redist::Vc2008x64 => (r"SOFTWARE\Classes\Installer\Products\67D6ECF5CD5FBA732B8B22BAC8DE1B4D", None),
        Redist::Vc2005x86 => (r"SOFTWARE\Classes\Installer\Products\c1c4f01781cc94c4c8fb1542c0981a2a", None),
        Redist::Vc2005x64 => (r"SOFTWARE\Classes\Installer\Products\1af2a8da7e60d0b429d7e6453b3d0182", None),
    };
    let Some(k) = open_read(path) else { return false };
    match prefix {
        Some(p) => k.get_value::<String, _>("Version").is_ok_and(|v| v.starts_with(p)),
        None => k.get_value::<u32, _>("Version").is_ok_and(|v| v > 1),
    }
}

/// Registers `discord-<appid>://` so Discord "Join" can start the launcher (DiscordRPC.RegisterUriScheme).
pub fn register_discord_scheme(app_id: &str, exe: &str) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let base = format!(r"Software\Classes\discord-{app_id}");
    if let Ok((k, _)) = hkcu.create_subkey(&base) {
        let _ = k.set_value("", &format!("URL:Run game {app_id} protocol"));
        let _ = k.set_value("URL Protocol", &"");
        if let Ok((icon, _)) = k.create_subkey("DefaultIcon") {
            let _ = icon.set_value("", &exe);
        }
        if let Ok((cmd, _)) = k.create_subkey(r"shell\open\command") {
            let _ = cmd.set_value("", &format!("\"{exe}\""));
        }
    }
}
