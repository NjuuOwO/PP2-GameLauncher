//! Game file verification and repair (port of `Gameupdate/Filecheck.cs` + `GamefileLoader.cs`).
//!
//! Speed-ups compared to the C# version:
//! * local files are indexed in a hash map (the original compared every live file against every
//!   local file – O(n·m) – with `Thread.Sleep` calls inside the loops),
//! * MD5 is computed on several threads with large buffers,
//! * hashes are cached by (path, size, mtime) so a second check only re-hashes changed files,
//! * missing/outdated files are downloaded in parallel and streamed to disk.

use crate::constants::{CDN, DOCUMENTS_FOLDER};
use crate::jsonx::{any_str, nstr, str_vec};
use crate::lang::{fmt, t};
use crate::net::{format_bytes, format_elapsed};
use crate::state::{self, lock};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Message colours used by the console view (same codes as `UpdateView.PrintMessage`).
pub const NEUTRAL: u8 = 0;
pub const OK: u8 = 1;
pub const DARK_RED: u8 = 4;
pub const WHITE: u8 = 5;
pub const SKIPPED: u8 = 6;

pub struct UpdateUi {
    pub lines: Vec<(String, u8)>,
    pub status: String,
    pub status_visible: bool,
    pub total: f32,
    pub total_text: String,
    pub dl: f32,
    pub dl_text: String,
    pub running: bool,
    /// Missing/outdated files found by the last check (offered for exclusion in the UI).
    pub flagged: Vec<String>,
}

pub static UI: LazyLock<Mutex<UpdateUi>> = LazyLock::new(|| {
    Mutex::new(UpdateUi {
        lines: Vec::new(),
        status: String::new(),
        status_visible: true,
        total: 0.0,
        total_text: String::new(),
        dl: 0.0,
        dl_text: String::new(),
        running: false,
        flagged: Vec::new(),
    })
});

static RUNNING: AtomicBool = AtomicBool::new(false);

fn print(msg: impl Into<String>, kind: u8) {
    lock(&UI).lines.push((msg.into(), kind));
    state::repaint();
}

fn status(s: impl Into<String>) {
    lock(&UI).status = s.into();
    state::repaint();
}

fn progress(total_steps: usize, current: usize, msg: impl Into<String>) {
    let mut ui = lock(&UI);
    ui.total = if total_steps > 0 { (current as f32 / total_steps as f32).min(1.0) } else { 0.0 };
    ui.total_text = msg.into();
    drop(ui);
    state::repaint();
}

fn current_download(value: f32, state_text: String, state2: &str, speed: &str) {
    let mut ui = lock(&UI);
    ui.dl = value.clamp(0.0, 1.0);
    ui.dl_text = state_text;
    ui.status = format!("Status: {state2} at ⬇ {speed}");
    ui.status_visible = true;
    drop(ui);
    state::repaint();
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
#[allow(non_snake_case)]
pub struct LiveFile {
    #[serde(deserialize_with = "nstr")]
    pub FileName: String,
    #[serde(deserialize_with = "nstr")]
    pub FilePath: String,
    #[serde(deserialize_with = "any_str")]
    pub FileSize: String,
    #[serde(deserialize_with = "nstr")]
    pub FileHash: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
#[allow(non_snake_case)]
struct UpdateInfos {
    File: Vec<LiveFile>,
    #[serde(deserialize_with = "str_vec")]
    Directorys: Vec<String>,
    #[serde(deserialize_with = "nstr")]
    #[allow(dead_code)]
    Version: String,
}

// ---------------------------------------------------------------- hashing + cache

#[derive(Serialize, Deserialize, Clone)]
struct CacheEntry {
    size: u64,
    mtime: u64,
    md5: String,
}

fn cache_path() -> PathBuf {
    DOCUMENTS_FOLDER.join("hashcache.json")
}

fn load_cache() -> HashMap<String, CacheEntry> {
    fs::read(cache_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_cache(c: &HashMap<String, CacheEntry>) {
    if let Ok(s) = serde_json::to_vec(c) {
        let _ = fs::write(cache_path(), s);
    }
}

fn mtime_of(m: &fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0)
}

/// Lower-case hex MD5 of a file, read with a 4 MiB buffer.
pub fn md5_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Md5::new();
    let mut buf = vec![0u8; 4 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Number of hashing threads: a few readers keep an SSD busy without thrashing an HDD.
fn hash_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 4)
}

/// Hashes `files` in parallel, using/refreshing the on-disk cache. `on_done(n)` after each file.
///
/// Scheduling is "largest file first" from a shared queue: TDU2 has four ~3.3 GB bigfiles, and
/// a static split would let one thread hash them back to back while the others idle.
pub fn hash_files(files: &[PathBuf], on_done: impl Fn(usize) + Sync) -> Vec<Option<String>> {
    let cache = Mutex::new(load_cache());
    let done = AtomicUsize::new(0);
    let metas: Vec<Option<(u64, u64)>> = files.iter().map(|p| fs::metadata(p).ok().map(|m| (m.len(), mtime_of(&m)))).collect();
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(metas[i].map(|m| m.0).unwrap_or(0)));
    let results: Vec<Mutex<Option<String>>> = files.iter().map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..hash_threads().min(files.len().max(1)) {
            s.spawn(|| loop {
                let Some(&i) = order.get(next.fetch_add(1, Ordering::SeqCst)) else { break };
                let path = &files[i];
                let hash = metas[i].and_then(|(size, mtime)| {
                    let key = path.to_string_lossy().to_lowercase();
                    let cached = lock(&cache).get(&key).filter(|e| e.size == size && e.mtime == mtime).map(|e| e.md5.clone());
                    cached.or_else(|| {
                        let h = md5_file(path).ok()?;
                        lock(&cache).insert(key, CacheEntry { size, mtime, md5: h.clone() });
                        Some(h)
                    })
                });
                *lock(&results[i]) = hash;
                on_done(done.fetch_add(1, Ordering::Relaxed) + 1);
            });
        }
    });
    save_cache(&cache.into_inner().unwrap_or_default());
    results.into_iter().map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).collect()
}

/// Recursive file listing: (relative path with '/', absolute path).
fn walk(root: &Path) -> (Vec<(String, PathBuf)>, usize) {
    let mut files = Vec::new();
    let mut dirs = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(ft) if ft.is_dir() => {
                    dirs += 1;
                    stack.push(p);
                }
                Ok(_) => {
                    if let Ok(rel) = p.strip_prefix(root) {
                        files.push((rel.to_string_lossy().replace('\\', "/"), p));
                    }
                }
                Err(_) => {}
            }
        }
    }
    (files, dirs)
}

fn url_path(p: &str) -> String {
    p.trim_start_matches(['/', '\\'])
        .replace('\\', "/")
        .split('/')
        .map(crate::net::escape_data)
        .collect::<Vec<_>>()
        .join("/")
}

pub struct Job {
    pub name: String,
    pub rel: String,
}

// ---------------------------------------------------------------- the check

/// Starts the check; with `download == false` it only reports what would be updated.
pub fn start(download: bool) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    {
        let mut ui = lock(&UI);
        ui.lines.clear();
        ui.total = 0.0;
        ui.dl = 0.0;
        ui.total_text.clear();
        ui.dl_text.clear();
        ui.status = "Starting game file check. This might take a while. Grab a coffee and relax while the launcher works.".into();
        ui.status_visible = true;
        ui.running = true;
        ui.flagged.clear();
    }
    std::thread::Builder::new()
        .name("game-update".into())
        .spawn(move || {
            run(download);
            RUNNING.store(false, Ordering::SeqCst);
            lock(&UI).running = false;
            state::repaint();
        })
        .ok();
}

fn run(download: bool) {
    print(t(76), OK);
    let gamedir = crate::db::get(|d| d.Usersettings.Gamedirectory.clone());
    if gamedir.is_empty() {
        return;
    }
    let root = PathBuf::from(&gamedir);
    let unpacked1 = root.join("Euro/Bnk/database/db_data.cpr").exists();
    let unpacked2 = root.join("Unknown_bin").is_dir();
    if unpacked1 && unpacked2 {
        status(t(77));
        crate::error!("Unpacked game files detected.");
        return;
    }
    if unpacked1 || unpacked2 {
        status(format!("{} mixed game?", t(77)));
        crate::error!("Both unpacked and packed game files detected.");
        return;
    }
    if !(1..=4).all(|i| root.join(format!("bigfile_EU_{i}.big")).exists()) {
        status(t(78));
        crate::error!("Missing bigfiles in game directory (Default Files each Version).");
        return;
    }

    let started = Instant::now();
    // Scan the disk and download the live list at the same time.
    let live_thread = std::thread::spawn(|| -> Result<UpdateInfos, String> {
        let text = crate::net::get_string(&format!("{CDN}/update/Update.json"), 30)?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    });
    let (files, dir_count) = walk(&root);
    print(fmt(&t(79), &[&files.len(), &dir_count]), WHITE);
    status(t(80));
    let live = match live_thread.join().unwrap_or_else(|_| Err("thread".into())) {
        Ok(l) => {
            status(t(95));
            l
        }
        Err(e) => {
            print(format!("Failed to connect to server: {e}\n"), WHITE);
            crate::error!("Failed to connect to server: {e}");
            status(t(94));
            status(t(82));
            return;
        }
    };
    if live.File.is_empty() {
        print(t(92), NEUTRAL);
        return;
    }
    status(t(81));
    status(t(83));

    // Phase 1: missing files (case-insensitive lookup, Windows paths are case-insensitive).
    let local: HashMap<String, PathBuf> = files.into_iter().map(|(rel, abs)| (rel.to_lowercase(), abs)).collect();
    let key = |p: &str| p.trim_start_matches(['/', '\\']).replace('\\', "/").to_lowercase();
    let mut queue: Vec<Job> = Vec::new();
    // User exclusions: never checked, never replaced.
    let patterns = crate::exclusions::list(&gamedir);
    let excluded = |f: &LiveFile| crate::exclusions::is_excluded(&patterns, &f.FilePath);
    for f in live.File.iter().filter(|f| excluded(f)) {
        print(fmt(&t(152), &[&f.FilePath]), SKIPPED);
        crate::info!("Excluded from update: {}", f.FilePath);
    }
    let missing: Vec<&LiveFile> = live.File.iter().filter(|f| !excluded(f) && !local.contains_key(&key(&f.FilePath))).collect();
    progress(live.File.len(), 0, t(84));
    print(fmt(&t(85), &[&missing.len()]), NEUTRAL);
    for f in &missing {
        print(fmt(&t(86), &[&f.FileName, &f.FileSize]), NEUTRAL);
        crate::info!("Missing file detected: {} Size: {}", f.FileName, f.FileSize);
        queue.push(Job { name: f.FileName.clone(), rel: f.FilePath.clone() });
    }

    // Phase 2: hash check of the present files.
    print("", NEUTRAL);
    print(t(87), WHITE);
    print("", NEUTRAL);
    status(t(88));
    let present: Vec<(&LiveFile, PathBuf)> = live
        .File
        .iter()
        .filter(|f| !excluded(f))
        .filter_map(|f| local.get(&key(&f.FilePath)).map(|p| (f, p.clone())))
        .collect();
    let paths: Vec<PathBuf> = present.iter().map(|(_, p)| p.clone()).collect();
    let total = present.len();
    let last_ui = Mutex::new(Instant::now());
    let hashes = hash_files(&paths, |done| {
        let mut l = lock(&last_ui);
        if l.elapsed() >= Duration::from_millis(100) || done == total {
            *l = Instant::now();
            progress(total, done, format!("{}{done}/{total}", t(89)));
        }
    });
    for ((lf, _), hash) in present.iter().zip(hashes) {
        let hash = hash.unwrap_or_default();
        if !hash.eq_ignore_ascii_case(&lf.FileHash) {
            print(fmt(&t(90), &[&lf.FilePath, &hash, &lf.FileHash]), NEUTRAL);
            crate::warn!("Outdated file detected: {} Size: {}", lf.FileName, lf.FileSize);
            queue.push(Job { name: lf.FileName.clone(), rel: lf.FilePath.clone() });
        } else {
            print(fmt(&t(91), &[&lf.FilePath]), OK);
        }
    }
    print("", NEUTRAL);
    print(fmt(&t(93), &[&format_elapsed(started.elapsed())]), WHITE);
    print("", NEUTRAL);

    lock(&UI).flagged = queue.iter().map(|j| crate::exclusions::normalize(&j.rel)).collect();
    if !download {
        print(fmt(&t(160), &[&queue.len()]), WHITE);
        status(fmt(&t(160), &[&queue.len()]));
        progress(1, 1, t(108));
        return;
    }

    // Phase 3: create directories + download.
    if queue.len() > 70 {
        print(t(96), DARK_RED);
        status(t(97));
        crate::error!("Stop Gameupdate, To many Missing File. Looks to an not Correct installed Game..");
        return;
    }
    let started_dl = Instant::now();
    for d in &live.Directorys {
        let p = root.join(d.trim_start_matches(['/', '\\']));
        if !p.is_dir() && fs::create_dir_all(&p).is_ok() {
            print(format!("{}{d}", t(98)), OK);
        }
    }
    status(t(99));
    progress(queue.len().max(1), 0, t(100));
    if queue.is_empty() {
        current_download(1.0, t(108), "", "");
        lock(&UI).status_visible = false;
        state::repaint();
        return;
    }
    current_download(0.0, String::new(), "", "");
    progress(1, 0, t(101));
    let ok = download_jobs(&queue, &root, &format!("{CDN}/update"), true);

    print(fmt(&t(103), &[&format_elapsed(started_dl.elapsed())]), WHITE);
    progress(100, 100, t(104));
    current_download(1.0, t(108), "", "");
    lock(&UI).status_visible = false;
    state::repaint();
    let exe = crate::db::get(|d| d.Usersettings.ExePath.clone());
    if !exe.is_empty() {
        if let Some(v) = crate::winutil::file_version(&exe) {
            crate::db::update(|d| {
                d.Usersettings.ProductVersion = v.product_version.clone();
                d.Usersettings.FileVersion = v.file_version.clone();
            });
            crate::info!("Update Complete to Version: {}", v.product_version);
        }
    }
    if !ok {
        crate::warn!("Game update finished with errors");
    }
}

/// Downloads `<base>/<rel>.zip` for every job into `<root>/<rel>.zip`, extracts it to
/// `<root>/<rel>` and removes the zip. Runs up to 4 downloads at once. Returns false on any error.
pub fn download_jobs(jobs: &[Job], root: &Path, base_url: &str, game_ui: bool) -> bool {
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let need = jobs.len();
    let start = Instant::now();
    // One aggregated view of all parallel downloads, rendered by at most one thread every
    // 200 ms. (Each worker used to push its own percentage, so the bar jumped between files.)
    struct Agg {
        /// (received, total, active) per job
        per: Vec<(u64, u64, bool)>,
        done: usize,
        last_ui: Instant,
        speed_at: Instant,
        speed_bytes: u64,
        speed: String,
    }
    let agg = Mutex::new(Agg {
        per: vec![(0, 0, false); need],
        done: 0,
        last_ui: Instant::now() - Duration::from_secs(1),
        speed_at: Instant::now(),
        speed_bytes: 0,
        speed: "0 B".into(),
    });
    let render = |a: &mut Agg, force: bool| {
        if !force && a.last_ui.elapsed() < Duration::from_millis(200) {
            return;
        }
        a.last_ui = Instant::now();
        let all: u64 = a.per.iter().map(|p| p.0).sum();
        if a.speed_at.elapsed() >= Duration::from_secs(1) {
            let per_sec = (all.saturating_sub(a.speed_bytes) as f64 / a.speed_at.elapsed().as_secs_f64()) as i64;
            a.speed = format_bytes(per_sec);
            a.speed_at = Instant::now();
            a.speed_bytes = all;
        }
        // Overall: finished files + fractions of running ones (never moves backwards).
        let partial: f32 = a.per.iter().filter(|p| p.2 && p.1 > 0).map(|p| p.0 as f32 / p.1 as f32).sum();
        let overall = ((a.done as f32 + partial) / need.max(1) as f32).min(1.0);
        let active: Vec<usize> = (0..need).filter(|&i| a.per[i].2).collect();
        let (got, total) = active.iter().fold((0u64, 0u64), |(g, t), &i| (g + a.per[i].0, t + a.per[i].1));
        let names = match active.len() {
            0 => String::new(),
            1 => jobs[active[0]].name.clone(),
            n => format!("{} (+{})", jobs[active[0]].name, n - 1),
        };
        let pct = (overall * 100.0) as i32;
        if game_ui {
            let file_frac = if total > 0 { got as f32 / total as f32 } else { 0.0 };
            let sizes = format!("{} / {}", format_bytes(got as i64), format_bytes(total as i64));
            let mut ui = lock(&UI);
            ui.total = overall;
            ui.total_text = format!("{} / {need} – {pct}%", a.done);
            ui.dl = file_frac.clamp(0.0, 1.0);
            ui.dl_text = fmt(&t(102), &[&names, &((file_frac * 100.0) as i32)]);
            ui.status = format!("Status: {sizes} at ⬇ {}/s", a.speed);
            ui.status_visible = true;
            drop(ui);
            state::repaint();
        } else {
            crate::mods::install_progress(
                &format!("Downloading: {names} {} / {} ({}/{need})", format_bytes(got as i64), format_bytes(total as i64), a.done),
                overall,
                &a.speed,
            );
        }
    };
    std::thread::scope(|s| {
        for _ in 0..need.min(4) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(job) = jobs.get(i) else { break };
                lock(&agg).per[i].2 = true;
                let rel = job.rel.trim_start_matches(['/', '\\']);
                // Same URLs as the C# launcher: game files are served as `/update/<path>` (a zip
                // without extension), mod files as `<mod>/<path>.zip`.
                let url = if game_ui { format!("{base_url}/{}", url_path(rel)) } else { format!("{base_url}/{}.zip", url_path(rel)) };
                let target = root.join(rel);
                let zip = PathBuf::from(format!("{}.zip", target.display()));
                let res = crate::net::download_to(&url, &zip, |got, total| {
                    let mut a = lock(&agg);
                    a.per[i].0 = got;
                    a.per[i].1 = total;
                    render(&mut a, false);
                });
                let res = res.and_then(|_| {
                    if game_ui {
                        print(fmt(&t(107), &[&job.name, &job.rel]), OK);
                    }
                    let r = crate::backup::extract_single(&zip, &target);
                    let _ = fs::remove_file(&zip);
                    r
                });
                match res {
                    Ok(()) => {
                        if game_ui {
                            print(format!("{}{}", t(105), job.rel), OK);
                        }
                    }
                    Err(e) => {
                        failed.store(true, Ordering::SeqCst);
                        crate::error!("Failed to get File: {} : {e}", job.rel);
                        if game_ui {
                            print(fmt(&t(106), &[&job.rel, &e]), NEUTRAL);
                        }
                    }
                }
                let mut a = lock(&agg);
                a.per[i].2 = false;
                a.done += 1;
                render(&mut a, true);
            });
        }
    });
    let bytes: u64 = lock(&agg).per.iter().map(|p| p.0).sum();
    crate::info!("Downloaded {} files ({}) in {}", need, format_bytes(bytes as i64), format_elapsed(start.elapsed()));
    !failed.load(Ordering::SeqCst)
}
