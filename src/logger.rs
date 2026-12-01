//! File logger (port of `Core/Log/Log.cs`). Writes to `Documents/Project-Paradise 2/Log/last.log`.

use crate::constants::DOCUMENTS_FOLDER;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::Mutex;

static LOCK: Mutex<()> = Mutex::new(());

pub fn init() {
    let dir = DOCUMENTS_FOLDER.join("Log");
    let _ = fs::create_dir_all(&dir);
    let _ = fs::remove_file(dir.join("last.log"));
    let _ = fs::remove_file(dir.join("nat.log"));
    write(
        "INFO",
        "pp2",
        &format!("[PP2]Project-Paradise 2 v: {} started.", crate::constants::LAUNCHER_VERSION),
    );
}

pub fn write(level: &str, caller: &str, msg: &str) {
    let t = crate::winutil::local_time();
    let line = format!(
        "[{:02}:{:02}:{:02}] [{}] {}({})\r\n",
        t.hour, t.minute, t.second, level, caller, msg
    );
    let _g = LOCK.lock();
    if cfg!(debug_assertions) {
        eprint!("{line}");
    }
    let path = DOCUMENTS_FOLDER.join("Log").join("last.log");
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// Per-mod install log (`Log.PrintMod`), only when launcher logging is enabled.
pub fn mod_log(modname: &str, msg: &str) {
    if !crate::db::get(|d| d.Usersettings.Launcherlogging) {
        return;
    }
    let dir = DOCUMENTS_FOLDER.join("Modloader");
    let _ = fs::create_dir_all(&dir);
    let t = crate::winutil::local_time();
    let safe: String = modname
        .chars()
        .map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("{safe}.log")))
    {
        let _ = write!(f, "{:02}:{:02}:{:02} {} \n", t.hour, t.minute, t.second, msg);
    }
}

#[macro_export]
macro_rules! info { ($($a:tt)*) => { $crate::logger::write("INFO", module_path!(), &format!($($a)*)) } }
#[macro_export]
macro_rules! warn { ($($a:tt)*) => { $crate::logger::write("WARNING", module_path!(), &format!($($a)*)) } }
#[macro_export]
macro_rules! error { ($($a:tt)*) => { $crate::logger::write("ERROR", module_path!(), &format!($($a)*)) } }

/// The current log prepared for a bug report: IPv4 addresses, the PP2 account name and the
/// Windows user name are masked. Returns (text, number of log lines).
pub fn report_text() -> (String, usize) {
    let path = DOCUMENTS_FOLDER.join("Log").join("last.log");
    let raw = fs::read(&path).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    let mut text = regex::Regex::new(r"\b(\d{1,3})\.(\d{1,3})\.\d{1,3}\.\d{1,3}\b")
        .expect("regex")
        .replace_all(&raw, "$1.$2.XXX.XXX")
        .to_string();
    let account = crate::db::get(|d| d.Usersettings.Acountname.clone().unwrap_or_default());
    if account.len() >= 2 {
        let re = regex::Regex::new(&format!(r"(?i){}", regex::escape(&account))).expect("regex");
        text = re.replace_all(&text, "<account>").to_string();
    }
    if let Ok(user) = std::env::var("USERNAME") {
        if user.len() >= 2 {
            let re = regex::Regex::new(&format!(r"(?i)([\\/]Users[\\/]){}\b", regex::escape(&user))).expect("regex");
            text = re.replace_all(&text, "${1}<user>").to_string();
        }
    }
    let lines = text.lines().count();
    let t = crate::winutil::local_time();
    let report = format!(
        "```\nProject Paradise 2 Launcher {} (Rust) – log {:02}.{:02}.{:04} {:02}:{:02}\n{}\n```\n",
        crate::constants::LAUNCHER_VERSION,
        t.day,
        t.month,
        t.year,
        t.hour,
        t.minute,
        text.trim_end()
    );
    (report, lines)
}
