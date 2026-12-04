//! File logger (port of `Core/Log/Log.cs`). Every start writes its own file,
//! `Documents/Project-Paradise 2/Log/launcher_YYYY-MM-DD_HH-MM-SS.log`; the newest
//! [`KEEP_LOGS`] are kept.

use crate::constants::DOCUMENTS_FOLDER;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static LOCK: Mutex<()> = Mutex::new(());
/// This session's log file (set by [`init`]).
static CURRENT: OnceLock<PathBuf> = OnceLock::new();

/// How many launcher logs are kept.
pub const KEEP_LOGS: usize = 20;
const PREFIX: &str = "launcher_";

fn log_dir() -> PathBuf {
    DOCUMENTS_FOLDER.join("Log")
}

/// The log file of this session (`last.log` before [`init`], e.g. in tests).
pub fn current_log() -> PathBuf {
    CURRENT.get().cloned().unwrap_or_else(|| log_dir().join("last.log"))
}

/// `launcher_2026-12-04_14-05-33.log` – sorts by name in time order.
pub fn log_name(t: &crate::winutil::LocalTime) -> String {
    format!("{PREFIX}{:04}-{:02}-{:02}_{:02}-{:02}-{:02}.log", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

/// Deletes the oldest launcher logs in `dir` so that at most `keep` remain. Other files stay.
pub fn prune_logs(dir: &Path, keep: usize) -> usize {
    let mut logs: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(".log")))
                .collect()
        })
        .unwrap_or_default();
    logs.sort();
    let excess = logs.len().saturating_sub(keep);
    for p in &logs[..excess] {
        let _ = fs::remove_file(p);
    }
    excess
}

pub fn init() {
    let dir = log_dir();
    let _ = fs::create_dir_all(&dir);
    let _ = fs::remove_file(dir.join("nat.log"));
    // The single `last.log` of older launcher versions is kept under its own date.
    let old = dir.join("last.log");
    if let Some(t) = fs::metadata(&old).and_then(|m| m.modified()).ok().and_then(|m| crate::winutil::to_local(m)) {
        let target = dir.join(log_name(&t));
        if !target.exists() {
            let _ = fs::rename(&old, &target);
        }
    }
    let now = crate::winutil::local_time();
    let mut path = dir.join(log_name(&now));
    // Two starts in the same second: number the second one.
    let mut n = 2;
    while path.exists() {
        path = dir.join(log_name(&now).replace(".log", &format!("_{n}.log")));
        n += 1;
    }
    let _ = CURRENT.set(path);
    let removed = prune_logs(&dir, KEEP_LOGS.saturating_sub(1));
    write(
        "INFO",
        "pp2",
        &format!("[PP2]Project-Paradise 2 v: {} started.", crate::constants::LAUNCHER_VERSION),
    );
    if removed > 0 {
        write("INFO", "pp2", &format!("Removed {removed} old log file(s), keeping the newest {KEEP_LOGS}"));
    }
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
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(current_log()) {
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
    let path = current_log();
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
