//! Cloud savegame service (port of the network part of `Views/ServiceView.xaml.cs`).
//!
//! Additions over the C# launcher:
//! * **Which save is newer.** Dates alone cannot answer it (after uploading an *older* save the
//!   upload time is still later than the DATA file). So every sync done by this launcher
//!   remembers, locally, the cloud's "last upload" time and the MD5 of the local
//!   `PLAYERSAVE/DATA` at that moment (`cloud_sync.json`). Later: did the cloud time change?
//!   did the local DATA content change? → same / local newer / cloud newer / conflict.
//!   Nothing is downloaded for this and DATA is only read.
//! * Before a cloud download the current save is archived as one zip
//!   (`Local_Backups/SaveBeforeCloudDownload_<date>.zip`) instead of `*.backup` copies.
//! * Optional automatic sync on launcher start and after the game closes.

use crate::constants::{CDN, DOCUMENTS_FOLDER, SAVE_FOLDER};
use crate::lang::{fmt, t};
use crate::net::{format_file_size, query_escape};
use crate::state::{self, lock};
use crate::winutil::{self, Icon};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

const TITLE: &str = "Project Paradise 2 - Cloud Login";

#[derive(Clone)]
pub struct CloudInfo {
    pub exists: bool,
    pub size: i64,
    pub last_upload: String,
    pub name: String,
    /// When the info was fetched (for "x minutes ago") and the same as wall-clock text.
    pub checked: Instant,
    pub checked_at: String,
}

/// Result of the save comparison. `local` / `cloud` are display times.
#[derive(Clone, Debug, PartialEq)]
pub enum Compare {
    Unknown,
    Same { local: String, cloud: String },
    CloudNewer { local: String, cloud: String },
    LocalNewer { local: String, cloud: String },
    /// Both sides changed since the last sync.
    Conflict { local: String, cloud: String },
    /// This PC never synced this account with this launcher – no reliable answer yet.
    NoHistory { local: String, cloud: String },
    NoLocal,
}

pub struct Cloud {
    pub logged_in: bool,
    pub busy: bool,
    pub info: Option<CloudInfo>,
    pub compare: Compare,
    /// Upload/download progress line; empty = hidden.
    pub progress: String,
    /// Last automatic sync result shown in the account panel.
    pub last_auto: String,
    /// The local save could not be uploaded (since this display time): cloud out of date.
    pub pending: Option<String>,
    /// Dialog the UI should show (taken by the UI).
    pub prompt: Option<SyncPrompt>,
    /// Last cloud server check: reachable or not (None = not checked yet).
    pub reachable: Option<bool>,
}

/// Out-of-sync situations the UI explains in a dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum SyncPrompt {
    /// The save of `since` was not uploaded (no connection then); the cloud is reachable now.
    Pending { since: String },
    /// As `Pending`, but the cloud save changed meanwhile too (played on another PC).
    PendingConflict { since: String },
}

pub static CLOUD: LazyLock<Mutex<Cloud>> = LazyLock::new(|| {
    Mutex::new(Cloud {
        logged_in: false,
        busy: false,
        info: None,
        compare: Compare::Unknown,
        progress: String::new(),
        last_auto: String::new(),
        pending: None,
        prompt: None,
        reachable: None,
    })
});

// ---------------------------------------------------------------- sync history

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SyncRecord {
    /// Cloud "last upload" value right after the sync.
    pub cloud_time: String,
    /// `<profile>/PLAYERSAVE/DATA` relative to the savegame folder.
    pub data_rel: String,
    /// MD5 of that DATA file right after the sync.
    pub data_md5: String,
    /// Informational.
    pub synced_at: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct SyncFile {
    auto_sync: bool,
    /// key: account name (lower case)
    records: BTreeMap<String, SyncRecord>,
    /// Account name (lower case) -> when an upload could not be done (display time).
    pending_upload: BTreeMap<String, String>,
    /// "Cloud not reachable" warning before starting the game turned off.
    no_offline_warning: bool,
}

static SYNC_LOCK: Mutex<()> = Mutex::new(());

fn sync_path() -> PathBuf {
    DOCUMENTS_FOLDER.join("cloud_sync.json")
}

fn load_sync() -> SyncFile {
    let Ok(b) = fs::read(sync_path()) else { return SyncFile::default() };
    serde_json::from_slice(&b).unwrap_or_else(|e| {
        crate::error!("cloud_sync.json is not valid JSON ({e}), ignoring it");
        SyncFile::default()
    })
}

fn update_sync(f: impl FnOnce(&mut SyncFile)) {
    let _g = lock(&SYNC_LOCK);
    let mut s = load_sync();
    f(&mut s);
    let _ = fs::create_dir_all(&*DOCUMENTS_FOLDER);
    if let Err(e) = fs::write(sync_path(), crate::jsonx::to_pretty(&s)) {
        crate::error!("Failed to write cloud_sync.json: {e}");
    }
}

pub fn auto_sync_enabled() -> bool {
    load_sync().auto_sync
}

pub fn set_auto_sync(on: bool) {
    update_sync(|s| s.auto_sync = on);
}

fn record_for(user: &str) -> Option<SyncRecord> {
    load_sync().records.remove(&user.to_lowercase())
}

pub(crate) fn store_record(user: &str, rec: SyncRecord) {
    crate::info!("Cloud sync recorded: cloud {} / DATA {} {}", rec.cloud_time, rec.data_rel, rec.data_md5);
    update_sync(|s| {
        s.records.insert(user.to_lowercase(), rec);
        // In sync again.
        s.pending_upload.remove(&user.to_lowercase());
    });
    let mut c = lock(&CLOUD);
    c.pending = None;
    c.prompt = None;
}

// ---------------------------------------------------------------- out of sync

/// Remembers that the save of now could not be uploaded (kept until the next sync).
pub(crate) fn mark_pending(user: &str, why: &str) {
    let since = winutil::now_string();
    crate::warn!("Cloud save not uploaded ({why}); marked as out of sync since {since}");
    update_sync(|s| {
        s.pending_upload.entry(user.to_lowercase()).or_insert_with(|| since.clone());
    });
    lock(&CLOUD).pending = pending_for(user);
    state::repaint();
}

pub fn pending_for(user: &str) -> Option<String> {
    load_sync().pending_upload.get(&user.to_lowercase()).cloned()
}

pub fn offline_warning_enabled() -> bool {
    !load_sync().no_offline_warning
}

pub fn set_offline_warning(on: bool) {
    update_sync(|s| s.no_offline_warning = !on);
}

/// What to tell the user about a pending upload once the cloud answers (pure, unit tested).
pub fn pending_prompt(since: &str, compare: &Compare) -> Option<SyncPrompt> {
    match compare {
        Compare::Same { .. } => None,
        Compare::CloudNewer { .. } | Compare::Conflict { .. } => Some(SyncPrompt::PendingConflict { since: since.to_string() }),
        _ => Some(SyncPrompt::Pending { since: since.to_string() }),
    }
}

/// After the game closed: automatic sync when enabled; otherwise only checks that the cloud
/// is reachable, so a save played offline is remembered as "not uploaded".
pub fn after_game_closed() {
    if auto_sync_enabled() {
        auto_sync("game closed");
        return;
    }
    let Some((user, pass)) = creds() else { return };
    std::thread::spawn(move || match fetch_info(&user, &pass) {
        Ok(info) => {
            lock(&CLOUD).reachable = Some(true);
            // Played online: if the save changed, the Service page shows "local newer" as before.
            let _ = info;
        }
        Err(e) => {
            lock(&CLOUD).reachable = Some(false);
            mark_pending(&user, &e);
            watch_pending();
        }
    });
}

static WATCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// While an upload is pending, checks every minute whether the cloud is reachable again and
/// then asks the UI to show the out-of-sync dialog (once per launcher start).
pub fn watch_pending() {
    let Some((user, pass)) = creds() else { return };
    let Some(since) = pending_for(&user) else { return };
    lock(&CLOUD).pending = Some(since);
    if WATCHING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        loop {
            // Let an automatic sync (which may upload and clear the flag) go first.
            while lock(&CLOUD).busy {
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            let Some(since) = pending_for(&user) else { break };
            match fetch_info(&user, &pass) {
                Ok(info) => {
                    lock(&CLOUD).reachable = Some(true);
                    let compare = if info.exists { compare_saves(&user, &info.last_upload) } else { Compare::LocalNewer { local: String::new(), cloud: String::new() } };
                    crate::info!("Pending cloud upload since {since}, cloud reachable again: {compare:?}");
                    match pending_prompt(&since, &compare) {
                        Some(p) => lock(&CLOUD).prompt = Some(p),
                        // Nothing changed locally after all.
                        None => update_sync(|s| {
                            s.pending_upload.remove(&user.to_lowercase());
                        }),
                    }
                    state::repaint();
                    break;
                }
                Err(_) => lock(&CLOUD).reachable = Some(false),
            }
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        WATCHING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

/// Quick reachability check before the game starts (account saved only). `None` = no account.
pub fn check_reachable_blocking() -> Option<bool> {
    let (user, pass) = creds()?;
    let ok = fetch_info(&user, &pass).is_ok();
    lock(&CLOUD).reachable = Some(ok);
    Some(ok)
}

/// An account is saved in the launcher.
pub fn has_account() -> bool {
    creds().is_some()
}

/// Newest `<profile>/PLAYERSAVE/DATA`: (relative path, absolute path, modification time).
/// With several game profiles the most recently written one is the save played last.
fn newest_local_data() -> Option<(String, PathBuf, std::time::SystemTime)> {
    let rd = fs::read_dir(&*SAVE_FOLDER).ok()?;
    rd.flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let p = e.path().join("PLAYERSAVE").join("DATA");
            let m = fs::metadata(&p).ok()?.modified().ok()?;
            Some((format!("{}/PLAYERSAVE/DATA", e.file_name().to_string_lossy()), p, m))
        })
        .max_by_key(|(_, _, m)| *m)
}

fn md5_file(p: &Path) -> Option<String> {
    crate::update::md5_file(p).ok()
}

/// Current local DATA state: (relative path, md5, display time).
fn local_state() -> Option<(String, String, String)> {
    let (rel, path, mtime) = newest_local_data()?;
    let md5 = md5_file(&path)?;
    let shown = winutil::to_local(mtime).map(|t| t.display()).unwrap_or_default();
    Some((rel, md5, shown))
}

/// "2026-11-30 22:34:35" → "30.11.2026 22:34:35"
fn show_cloud_time(s: &str) -> String {
    parse_server_time(s).map(|t| t.display()).unwrap_or_else(|| s.to_string())
}

/// The decision itself (pure, unit tested).
/// `local` = (relative DATA path, md5) now; `cloud_time` = "last upload" now.
pub fn decide(record: Option<&SyncRecord>, local: Option<(&str, &str)>, cloud_time: &str, shown_local: String, shown_cloud: String) -> Compare {
    let Some((rel, md5)) = local else { return Compare::NoLocal };
    let Some(r) = record else {
        return Compare::NoHistory { local: shown_local, cloud: shown_cloud };
    };
    let local_changed = !r.data_rel.eq_ignore_ascii_case(rel) || !r.data_md5.eq_ignore_ascii_case(md5);
    let cloud_changed = r.cloud_time.trim() != cloud_time.trim();
    let (local, cloud) = (shown_local, shown_cloud);
    match (local_changed, cloud_changed) {
        (false, false) => Compare::Same { local, cloud },
        (true, false) => Compare::LocalNewer { local, cloud },
        (false, true) => Compare::CloudNewer { local, cloud },
        (true, true) => Compare::Conflict { local, cloud },
    }
}

/// Compares the current state with the recorded one. Local only: reads DATA, no download.
pub fn compare_saves(user: &str, cloud_time: &str) -> Compare {
    let local = local_state();
    let shown_local = local.as_ref().map(|l| l.2.clone()).unwrap_or_default();
    decide(
        record_for(user).as_ref(),
        local.as_ref().map(|(r, m, _)| (r.as_str(), m.as_str())),
        cloud_time,
        shown_local,
        show_cloud_time(cloud_time),
    )
}

/// "2026-11-30 22:34:35" (server wall clock)
pub fn parse_server_time(s: &str) -> Option<winutil::LocalTime> {
    let s = s.trim().replace('T', " ");
    let (date, time) = s.split_once(' ')?;
    let d: Vec<u16> = date.split('-').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let t: Vec<u16> = time.split(':').map(|x| x.get(..2).unwrap_or(x).parse().ok()).collect::<Option<_>>()?;
    (d.len() == 3 && t.len() >= 2).then(|| winutil::LocalTime {
        year: d[0],
        month: d[1],
        day: d[2],
        hour: t[0],
        minute: t[1],
        second: *t.get(2).unwrap_or(&0),
    })
}

// ---------------------------------------------------------------- server

fn creds() -> Option<(String, String)> {
    crate::db::get(|d| {
        let u = d.Usersettings.Acountname.clone().unwrap_or_default();
        let p = d.Usersettings.Accountpassword.clone().unwrap_or_default();
        (!u.is_empty() && !p.is_empty()).then_some((u, p))
    })
}

fn cloud_url(r: u8, user: &str, pass: &str) -> String {
    let p64 = base64::engine::general_purpose::STANDARD.encode(pass.as_bytes());
    format!("{CDN}/Requests/cloud.php?r={r}&u={}&p={}", query_escape(user), query_escape(&p64))
}

fn save_zip_url(user: &str) -> String {
    format!("{CDN}/Requests/savegames/{}-Upload.zip", crate::net::escape_data(user))
}

fn set_progress(s: impl Into<String>) {
    lock(&CLOUD).progress = s.into();
    state::repaint();
}

/// `cloud.php?r=1` – true on valid credentials.
fn login_blocking(user: &str, pass: &str) -> Result<bool, String> {
    let s = crate::net::get_string(&cloud_url(1, user, pass), 15)?;
    let v: Value = serde_json::from_str(&s).map_err(|e| e.to_string())?;
    match v["status"].as_str() {
        Some("success") => Ok(true),
        Some("fail") => Ok(false),
        _ => Err("unexpected response".into()),
    }
}

/// `cloud.php?r=2`
fn fetch_info(user: &str, pass: &str) -> Result<CloudInfo, String> {
    let s = crate::net::get_string(&cloud_url(2, user, pass), 15)?;
    let v: Value = serde_json::from_str(&s).map_err(|e| e.to_string())?;
    let now = winutil::local_time();
    Ok(CloudInfo {
        exists: v["exists"].as_bool() == Some(true),
        size: v["filesize"].as_i64().or_else(|| v["filesize"].as_str().and_then(|s| s.parse().ok())).unwrap_or(0),
        last_upload: v["lastModified"].as_str().unwrap_or("").to_string(),
        name: v["name"].as_str().unwrap_or("").to_string(),
        checked: Instant::now(),
        checked_at: format!("{:02}:{:02}:{:02}", now.hour, now.minute, now.second),
    })
}

/// Login with the given credentials (stores them on success, like the original).
pub fn login(user: String, pass: String) {
    if user.is_empty() || pass.is_empty() {
        let id = match (user.is_empty(), pass.is_empty()) {
            (true, true) => 47,
            (true, false) => 48,
            _ => 49,
        };
        winutil::message_async(t(id), TITLE, Icon::Warning);
        return;
    }
    lock(&CLOUD).busy = true;
    state::repaint();
    std::thread::spawn(move || {
        let res = login_blocking(&user, &pass);
        lock(&CLOUD).busy = false;
        match res {
            Ok(true) => {
                crate::db::update(|d| {
                    d.Usersettings.Acountname = Some(user.clone());
                    d.Usersettings.Accountpassword = Some(pass.clone());
                });
                lock(&CLOUD).logged_in = true;
                refresh_info_blocking();
            }
            Ok(false) => winutil::message(&t(50), TITLE, Icon::Error),
            Err(e) => winutil::message(&fmt(&t(51), &[&e]), TITLE, Icon::Error),
        }
        state::repaint();
    });
}

pub fn logout() {
    crate::db::update(|d| {
        d.Usersettings.Acountname = Some(String::new());
        d.Usersettings.Accountpassword = Some(String::new());
    });
    let mut c = lock(&CLOUD);
    c.logged_in = false;
    c.info = None;
    c.compare = Compare::Unknown;
}

pub fn refresh_info() {
    std::thread::spawn(refresh_info_blocking);
}

/// Fetches the account info and recomputes the comparison. Returns the info on success.
fn refresh_info_blocking() -> Option<CloudInfo> {
    if !lock(&CLOUD).logged_in {
        return None;
    }
    let (u, p) = creds()?;
    match fetch_info(&u, &p) {
        Ok(info) => {
            let compare = if info.exists { compare_saves(&u, &info.last_upload) } else { Compare::Unknown };
            crate::info!("Cloud check: last upload {} -> {:?}", info.last_upload, compare);
            let mut c = lock(&CLOUD);
            c.info = Some(info.clone());
            c.compare = compare;
            drop(c);
            state::repaint();
            Some(info)
        }
        Err(e) => {
            crate::error!("Cloud info failed: {e}");
            winutil::message_async(fmt(&t(55), &[&e]), TITLE, Icon::Error);
            None
        }
    }
}

// ---------------------------------------------------------------- upload / download

/// Zips and uploads the save; records the sync on success.
fn upload_blocking() -> Result<(), String> {
    let (user, pass) = creds().ok_or("not logged in")?;
    let before = fetch_info(&user, &pass).ok().map(|i| i.last_upload);
    // The state that is being uploaded (DATA is only read).
    let local = local_state();
    let folder = DOCUMENTS_FOLDER.join("Backups");
    let zip = folder.join("Upload.zip");
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    if zip.exists() {
        set_progress(t(231));
        let _ = fs::remove_file(&zip);
    }
    set_progress(t(232));
    crate::backup::zip_dir(&SAVE_FOLDER, &zip)?;
    crate::info!("Start Upload");
    let url = format!("{CDN}/Requests/Fileupload.php?u={}", query_escape(&user));
    let res = crate::net::upload_file(&url, "file", &zip, |sent, total| {
        let pct = if total > 0 { sent * 100 / total } else { 0 };
        set_progress(fmt(&t(57), &[&pct, &format_file_size(sent as i64)]));
    });
    let _ = fs::remove_file(&zip);
    let _ = fs::remove_dir(&folder);
    res?;
    // Only record when the server really shows a new upload.
    let after = fetch_info(&user, &pass)?;
    if !after.exists || Some(&after.last_upload) == before.as_ref() {
        return Err("the server did not confirm the upload (last upload time unchanged)".into());
    }
    if let Some((rel, md5, _)) = local {
        store_record(&user, SyncRecord { cloud_time: after.last_upload, data_rel: rel, data_md5: md5, synced_at: winutil::now_string() });
    }
    crate::info!("Upload erfolgreich abgeschlossen");
    Ok(())
}

/// Downloads the cloud save (archiving the current one first); records the sync on success.
/// Returns the archive path.
fn download_blocking() -> Result<Option<PathBuf>, String> {
    let (user, pass) = creds().ok_or("not logged in")?;
    let info = fetch_info(&user, &pass)?;
    if !info.exists {
        return Err(t(54));
    }
    fs::create_dir_all(&*SAVE_FOLDER).map_err(|e| e.to_string())?;
    let local = std::env::temp_dir().join(format!("pp2-{}-Upload.zip", std::process::id()));
    set_progress(t(60));
    crate::net::download_to(&save_zip_url(&user), &local, |got, total| {
        let pct = if total > 0 { got * 100 / total } else { 0 };
        set_progress(fmt(&t(58), &[&pct, &format_file_size(got as i64)]));
    })?;
    // The cloud must still be the version we asked about, otherwise the record would lie.
    let check = fetch_info(&user, &pass)?;
    if check.last_upload != info.last_upload {
        let _ = fs::remove_file(&local);
        return Err("the cloud save changed during the download, try again".into());
    }
    // Only touch the current save once the new one is safely on disk.
    let archived = match crate::backup::archive_save("SaveBeforeCloudDownload") {
        Ok(a) => a,
        Err(e) => {
            let _ = fs::remove_file(&local);
            return Err(format!("could not archive the current save, nothing was changed: {e}"));
        }
    };
    set_progress(t(62));
    let r = crate::backup::extract_all(&local, &SAVE_FOLDER);
    let _ = fs::remove_file(&local);
    r?;
    if let Some((rel, md5, _)) = local_state() {
        store_record(&user, SyncRecord { cloud_time: info.last_upload, data_rel: rel, data_md5: md5, synced_at: winutil::now_string() });
    }
    set_progress(t(61));
    Ok(archived)
}

fn finish_transfer() {
    let mut c = lock(&CLOUD);
    c.busy = false;
    c.progress.clear();
    drop(c);
    refresh_info_blocking();
}

fn begin_transfer() -> bool {
    let mut c = lock(&CLOUD);
    if c.busy || !c.logged_in {
        return false;
    }
    c.busy = true;
    true
}

pub fn upload() {
    if !begin_transfer() {
        return;
    }
    set_progress(t(56));
    std::thread::spawn(|| {
        if let Err(e) = upload_blocking() {
            crate::error!("Upload failed: {e}");
            winutil::message(&format!("Error: {e}"), TITLE, Icon::Error);
        }
        finish_transfer();
    });
}

pub fn download() {
    if !begin_transfer() {
        return;
    }
    std::thread::spawn(|| {
        match download_blocking() {
            Ok(Some(path)) => winutil::message_async(fmt(&t(147), &[&path.display()]), TITLE, Icon::Info),
            Ok(None) => {}
            Err(e) => {
                crate::error!("Cloud Savegame Download Failed {e}");
                winutil::message(&format!("Error: {e}"), TITLE, Icon::Error);
            }
        }
        finish_transfer();
    });
}

/// Auto-login with stored credentials (done when the Service page is opened the first time).
pub fn auto_login() {
    if let Some((u, p)) = creds() {
        if !lock(&CLOUD).logged_in && !lock(&CLOUD).busy {
            login(u, p);
        }
    }
}

// ---------------------------------------------------------------- automatic sync

/// Automatic sync (launcher start / game closed). Uploads when only the local save changed,
/// downloads when only the cloud changed; never decides a conflict or an unknown state.
pub fn auto_sync(trigger: &'static str) {
    if !auto_sync_enabled() {
        return;
    }
    let Some((user, pass)) = creds() else { return };
    std::thread::spawn(move || {
        // Wait for a running manual transfer.
        for _ in 0..600 {
            if !lock(&CLOUD).busy {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        lock(&CLOUD).busy = true;
        state::repaint();
        let outcome = (|| -> Result<Option<(String, bool)>, String> {
            ensure_login(&user, &pass)?;
            let info = fetch_info(&user, &pass)?;
            let compare = if info.exists { compare_saves(&user, &info.last_upload) } else { Compare::LocalNewer { local: String::new(), cloud: String::new() } };
            crate::info!("Auto sync ({trigger}): {compare:?}");
            match compare {
                Compare::LocalNewer { .. } => {
                    set_progress(t(56));
                    upload_blocking()?;
                    Ok(Some((t(166), true)))
                }
                Compare::CloudNewer { .. } | Compare::NoLocal => {
                    let archived = download_blocking()?;
                    let mut msg = t(167);
                    if let Some(p) = archived {
                        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        msg += &format!("\n{}", fmt(&t(147), &[&format!("Local_Backups\\{name}")]));
                    }
                    Ok(Some((msg, true)))
                }
                Compare::Same { .. } | Compare::Unknown => Ok(None),
                Compare::Conflict { .. } => Ok(Some((fmt(&t(169), &[&t(163)]), false))),
                Compare::NoHistory { .. } => Ok(Some((fmt(&t(169), &[&t(164)]), false))),
            }
        })();
        let (msg, ok) = match outcome {
            Ok(Some((m, ok))) => (Some(m), ok),
            Ok(None) => (None, true),
            Err(e) => {
                if trigger == "game closed" {
                    mark_pending(&user, &e);
                }
                (Some(fmt(&t(170), &[&e])), false)
            }
        };
        if let Some(m) = &msg {
            crate::info!("Auto sync ({trigger}): {m}");
            let n = winutil::local_time();
            lock(&CLOUD).last_auto = format!("{:02}:{:02} – {}", n.hour, n.minute, m.lines().next().unwrap_or(""));
            state::toast(m.clone(), ok);
        }
        finish_transfer();
        watch_pending();
    });
}

fn ensure_login(user: &str, pass: &str) -> Result<(), String> {
    if !lock(&CLOUD).logged_in {
        if !login_blocking(user, pass)? {
            return Err(t(50));
        }
        lock(&CLOUD).logged_in = true;
    }
    Ok(())
}

/// Upload / download started from the tray menu: logs in if needed, reports with a toast
/// and a message box (the window may be hidden).
pub fn tray_transfer(upload: bool) {
    let Some((user, pass)) = creds() else {
        winutil::message_async(t(47), TITLE, Icon::Warning);
        return;
    };
    std::thread::spawn(move || {
        for _ in 0..600 {
            if !lock(&CLOUD).busy {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        if state::status().game_running && !upload {
            winutil::message_async(t(175), TITLE, Icon::Warning);
            return;
        }
        lock(&CLOUD).busy = true;
        let res = ensure_login(&user, &pass).and_then(|_| {
            if upload {
                upload_blocking().map(|_| t(59))
            } else {
                download_blocking().map(|a| match a {
                    Some(p) => format!("{}
{}", t(61), fmt(&t(147), &[&p.display()])),
                    None => t(61),
                })
            }
        });
        finish_transfer();
        match res {
            Ok(msg) => {
                state::toast(msg.clone(), true);
                winutil::message_async(msg, TITLE, Icon::Info);
            }
            Err(e) => {
                state::toast(format!("Error: {e}"), false);
                winutil::message_async(format!("Error: {e}"), TITLE, Icon::Error);
            }
        }
    });
}
