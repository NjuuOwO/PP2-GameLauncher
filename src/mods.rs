//! Mod browser and mod installer (port of `ModViewModel.cs`, `Modloader.cs`, `FileLoader.cs`).
//! All mod manifests of a page are fetched in parallel (the original slept 50 ms between them).

use crate::constants::{CDN, MODLOADER};
use crate::jsonx::{any_i64, any_str, b64_bytes, nstr, nvec, str_vec};
use crate::lang::{fmt, t};
use crate::net::escape_data;
use crate::profile::ModFile;
use crate::state::{self, lock};
use eframe::egui::ColorImage;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

pub const PAGE_SIZE: i64 = 10;

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
#[allow(non_snake_case)]
pub struct ModInfo {
    #[serde(deserialize_with = "any_str")]
    pub ModId: String,
    #[serde(deserialize_with = "any_str")]
    pub Publisher: String,
    #[serde(deserialize_with = "any_str")]
    pub ModType: String,
    #[serde(deserialize_with = "any_str")]
    pub ModPath: String,
    #[serde(deserialize_with = "any_str")]
    pub Downloads: String,
    #[serde(deserialize_with = "any_str")]
    pub Uploads: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Root {
    data: Vec<ModInfo>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
#[allow(non_snake_case)]
pub struct GameMod {
    #[serde(deserialize_with = "b64_bytes")]
    pub Modimage: Vec<u8>,
    #[serde(deserialize_with = "str_vec")]
    pub Directorys: Vec<String>,
    #[serde(deserialize_with = "nvec")]
    pub File: Vec<ModFile>,
    #[serde(deserialize_with = "nstr")]
    pub ProjectName: String,
    #[serde(deserialize_with = "nstr")]
    pub ModCreator: String,
    #[serde(deserialize_with = "any_str")]
    pub Modversion: String,
    #[serde(deserialize_with = "nstr")]
    pub Modname: String,
    #[serde(deserialize_with = "nstr")]
    pub Moddescription: String,
    #[serde(deserialize_with = "any_i64")]
    pub Modtype: i64,
    #[serde(deserialize_with = "any_i64")]
    pub Downloadsize: i64,
    #[serde(deserialize_with = "any_i64")]
    pub Discsize: i64,
}

pub struct ModEntry {
    pub info: ModInfo,
    pub data: GameMod,
    /// Decoded picture until the UI turns it into a texture (then freed: ~1 MB per mod).
    pub image: Mutex<Option<ColorImage>>,
}

pub struct Browser {
    pub total: i64,
    pub entries: Vec<Option<Arc<ModEntry>>>,
    pub status: String,
    pub loading: bool,
    /// Incremented on every new page so stale results are ignored and textures are refreshed.
    pub generation: u64,
}

pub static BROWSER: LazyLock<Mutex<Browser>> = LazyLock::new(|| {
    Mutex::new(Browser { total: 0, entries: Vec::new(), status: String::new(), loading: false, generation: 0 })
});

static GENERATION: AtomicU64 = AtomicU64::new(0);

fn api() -> String {
    format!("{CDN}/Requests/ModlistAPI.php")
}

fn build_flag() -> i32 {
    if crate::db::get(|d| d.Usersettings.Packedgame) {
        1
    } else {
        0
    }
}

fn last_page(total: i64) -> i64 {
    (total / PAGE_SIZE).max(0)
}

/// The complete mod list of the server (all list pages fetched in parallel; small JSON).
/// `Err` when the server could not be reached at all.
fn fetch_all_infos() -> Result<Vec<ModInfo>, String> {
    let g = build_flag();
    let total = crate::net::get_string(&format!("{}?g={g}&c=1", api()), 10)?.trim().parse::<i64>().unwrap_or(0);
    let pages = last_page(total) + 1;
    let lists: Vec<Result<Vec<ModInfo>, String>> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..pages)
            .map(|p| {
                s.spawn(move || {
                    let text = crate::net::get_string(&format!("{}?p={p}&g={g}", api()), 10)?;
                    if text.trim() == "NoMods" {
                        return Ok(Vec::new());
                    }
                    serde_json::from_str::<Root>(&text).map(|r| r.data).map_err(|e| format!("Failed get Modlist: {e} Build: {g} Page: {p}"))
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("list thread panicked".into()))).collect()
    });
    let mut infos = Vec::new();
    for l in lists {
        infos.extend(l?);
    }
    // Pages can overlap when the list changes while loading.
    let mut seen = std::collections::HashSet::new();
    infos.retain(|i| seen.insert((i.Publisher.to_lowercase(), i.ModPath.clone())));
    Ok(infos)
}

fn manifest_url(info: &ModInfo) -> String {
    format!("{MODLOADER}/{}/{}/Modpack.json", escape_data(&info.Publisher), escape_data(&info.ModPath))
}

/// Loads every mod of the server into the browser (one scrolling list, no pages). Manifests and
/// pictures come from the disk cache when unchanged; 6 mods are loaded at a time and each card
/// appears as soon as its mod is ready.
pub fn load_all() {
    let gen = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    {
        let mut b = lock(&BROWSER);
        b.total = 0;
        b.entries.clear();
        b.loading = true;
        b.status = t(134);
        b.generation = gen;
    }
    state::status().working = true;
    state::repaint();
    std::thread::spawn(move || {
        let alive = || GENERATION.load(Ordering::SeqCst) == gen;
        let finish = |status: Option<String>| {
            if alive() {
                let mut b = lock(&BROWSER);
                b.loading = false;
                if let Some(st) = status {
                    b.status = st;
                }
                state::status().working = false;
                state::repaint();
            }
        };
        let infos = match fetch_all_infos() {
            Ok(i) => i,
            Err(e) => {
                crate::error!("[DISCOVERY] Error in RequestModData: {e}");
                return finish(Some(t(133)));
            }
        };
        if infos.is_empty() {
            return finish(Some(t(133)));
        }
        let urls: std::collections::HashSet<String> = infos.iter().map(manifest_url).collect();
        std::thread::spawn(move || crate::modcache::prune(&urls));
        let n = infos.len();
        {
            let mut b = lock(&BROWSER);
            b.total = n as i64;
            b.entries = vec![None; n];
        }
        state::repaint();
        let set = |i: usize, info: &ModInfo, data: GameMod, image: Option<ColorImage>| {
            if !alive() {
                return;
            }
            let entry = Arc::new(ModEntry { info: info.clone(), data, image: Mutex::new(image) });
            let mut b = lock(&BROWSER);
            if let Some(slot) = b.entries.get_mut(i) {
                *slot = Some(entry);
            }
            let loaded = b.entries.iter().filter(|e| e.is_some()).count();
            b.status = fmt(&t(132), &[&loaded, &n]);
        };
        // 1) Everything already on disk is shown at once, 2) then the server is asked which
        // mods changed; only those are downloaded and replaced (6 at a time).
        let run = |work: &(dyn Fn(usize) + Sync)| {
            let next = std::sync::atomic::AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..6.min(n) {
                    s.spawn(|| loop {
                        let i = next.fetch_add(1, Ordering::SeqCst);
                        if i >= n || !alive() {
                            break;
                        }
                        work(i);
                    });
                }
            });
            state::repaint();
        };
        run(&|i| {
            if let Some((data, image)) = crate::modcache::cached(&manifest_url(&infos[i]), true) {
                set(i, &infos[i], data, image);
            }
        });
        run(&|i| match crate::modcache::revalidate(&manifest_url(&infos[i]), true) {
            Ok(Some((data, image))) => {
                crate::info!("Deserialize Modinfo: {} v.: {}", data.Modname, data.Modversion);
                set(i, &infos[i], data, image);
                state::repaint();
            }
            Ok(None) => crate::info!("Mod unchanged (cache): {}", infos[i].ModPath),
            Err(e) => crate::error!("[DISCOVERY] Failed get mod from Remote=> {e}"),
        });
        // Slots of mods that failed to load stay empty (indices must not shift: an open
        // detail page refers to its slot); the browser hides them once loading is done.
        finish(None);
        if alive() {
            // The installed mods are checked against the manifests just loaded (no extra requests).
            let loaded: Vec<(ModInfo, GameMod)> = lock(&BROWSER).entries.iter().flatten().map(|e| (e.info.clone(), e.data.clone())).collect();
            start_check(Some(loaded));
        }
    });
}

// ---------------------------------------------------------------- installer

pub struct Install {
    pub running: bool,
    pub finished: bool,
    pub mod_name: String,
    pub title: String,
    pub status: String,
    pub progress: f32,
}

pub static INSTALL: LazyLock<Mutex<Install>> = LazyLock::new(|| {
    Mutex::new(Install { running: false, finished: false, mod_name: String::new(), title: String::new(), status: String::new(), progress: 0.0 })
});

fn send(msg: impl Into<String>) {
    lock(&INSTALL).status = msg.into();
    state::repaint();
}

/// Progress callback used by the shared downloader.
pub fn install_progress(msg: &str, pct: f32, speed: &str) {
    let mut i = lock(&INSTALL);
    i.status = if speed.is_empty() { msg.to_string() } else { fmt(&t(245), &[&msg, &format!("{speed}/s")]) };
    i.progress = pct;
    drop(i);
    state::repaint();
}

fn join_game(dir: &str, rel: &str) -> PathBuf {
    PathBuf::from(dir).join(rel.trim_start_matches(['/', '\\']))
}

fn begin_install(name: &str) -> bool {
    let mut i = lock(&INSTALL);
    if i.running {
        return false;
    }
    *i = Install { running: true, finished: false, mod_name: name.to_string(), title: t(128), status: String::new(), progress: 0.0 };
    drop(i);
    state::repaint();
    true
}

/// `ModDetail.InstallMod` + `Modloader.CheckDirs` + `FileLoader`.
pub fn install(entry: Arc<ModEntry>) {
    if !begin_install(&entry.data.Modname) {
        return;
    }
    std::thread::spawn(move || install_body(&entry));
}

/// The install itself (blocking); `begin_install` must have succeeded.
fn install_body(entry: &ModEntry) {
    {
        let m = &entry.data;
        let mod_id = entry.info.ModId.parse::<i32>().unwrap_or(0);
        let mut newly_added = false;
        state::update_current_profile(|p| {
            newly_added = p.add_mod(mod_id, &m.Modname, &m.Modversion, m.Modtype, m.File.clone(), &m.ProjectName, &m.ModCreator)
        });
        if newly_added {
            let url = format!("{}?m={}&c=2", api(), escape_data(&m.ProjectName));
            std::thread::spawn(move || {
                let _ = crate::net::get_string(&url, 10);
            });
        }

        let gamedir = crate::db::get(|d| d.Usersettings.Gamedirectory.clone());
        let _ = std::fs::create_dir_all(crate::constants::DOCUMENTS_FOLDER.join("Modloader"));
        crate::logger::mod_log(&m.Modname, "[MOD] Start Installing from Mod");
        for d in &m.Directorys {
            let p = join_game(&gamedir, d);
            if !p.is_dir() && std::fs::create_dir_all(&p).is_ok() {
                crate::logger::mod_log(&m.Modname, &format!("[MOD] Create Directory: {}", p.display()));
                send(fmt(&t(238), &[d]));
            }
        }

        let mut jobs = Vec::new();
        let mut present = Vec::new();
        for f in &m.File {
            let p = join_game(&gamedir, &f.FilePath);
            if p.is_file() {
                present.push((f, p));
            } else {
                crate::logger::mod_log(&m.Modname, &format!("[MOD] Add File to Download: {}", f.FileName));
                send(fmt(&t(239), &[&f.FileName]));
                jobs.push(crate::update::Job { name: f.FileName.clone(), rel: f.FilePath.clone() });
            }
        }
        let paths: Vec<PathBuf> = present.iter().map(|(_, p)| p.clone()).collect();
        let hashes = crate::update::hash_files(&paths, |_| {});
        for ((f, p), h) in present.iter().zip(hashes) {
            let size = std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(-1);
            if !h.unwrap_or_default().eq_ignore_ascii_case(&f.FileHash) {
                send(fmt(&t(240), &[&f.FileName]));
                crate::logger::mod_log(&m.Modname, &format!("[MOD] File is Changed, Add to Redownload: {}", f.FileName));
                jobs.push(crate::update::Job { name: f.FileName.clone(), rel: f.FilePath.clone() });
            } else if size != f.FileSize {
                send(fmt(&t(241), &[&f.FileName]));
                crate::logger::mod_log(&m.Modname, &format!("[MOD] File has Different Size: {}", f.FileName));
                jobs.push(crate::update::Job { name: f.FileName.clone(), rel: f.FilePath.clone() });
            } else {
                send(fmt(&t(242), &[&f.FileName]));
                crate::logger::mod_log(&m.Modname, &format!("[MOD] File is not Changed: {}", f.FileName));
            }
        }

        if !jobs.is_empty() {
            lock(&INSTALL).title = fmt(&t(130), &[&m.Modname, &1, &jobs.len()]);
            let base = format!("{MODLOADER}/{}/{}", escape_data(&m.ModCreator), escape_data(&m.ProjectName));
            crate::update::download_jobs(&jobs, std::path::Path::new(&gamedir), &base, false);
        }
        let mut i = lock(&INSTALL);
        i.running = false;
        i.finished = true;
        i.progress = 1.0;
        i.title = fmt(&t(129), &[&m.Modname]);
        i.status = t(243);
        drop(i);
        state::repaint();
    }
}

/// Removes an installed mod from the current profile (`InstalledMods.RemoveInstalledMod`).
pub fn uninstall(index: usize) -> Result<String, String> {
    let packed = crate::db::get(|d| d.Usersettings.Packedgame);
    let gamedir = crate::db::get(|d| d.Usersettings.Gamedirectory.clone());
    let mut removed = None;
    let ok = state::update_current_profile(|p| {
        if index < p.Usermods.len() {
            removed = Some(p.Usermods.remove(index));
        }
    });
    let Some(m) = removed else { return Err(t(137)) };
    if !ok {
        crate::warn!("Could not persist profile after removing mod {}", m.Name);
    }
    if !packed {
        crate::warn!("Unpacked game mods cannot be uninstalled from the launcher.");
        return Ok(t(136));
    }
    for f in &m.Files {
        let rel = if f.FilePath.is_empty() { &f.FileName } else { &f.FilePath };
        let path = join_game(&gamedir, rel);
        if path.is_file() && std::fs::remove_file(&path).is_ok() {
            crate::logger::mod_log(&m.Name, &format!("[MOD] Removed Mod File: {}", f.FileName));
        } else {
            crate::logger::mod_log(&m.Name, &format!("[MOD] File not found for deletion: {}", f.FileName));
        }
    }
    Ok(fmt(&t(135), &[&m.Name]))
}

// ---------------------------------------------------------------- updates of installed mods

#[derive(Clone)]
pub enum ModStatus {
    UpToDate,
    /// The server has a new version number.
    Update { remote: String, entry: Arc<ModEntry> },
    /// Same version, but the server changed files since the install (a hotfix). `files`: every
    /// file that will be downloaded again.
    Hotfix { files: Vec<String>, entry: Arc<ModEntry> },
    /// Same files on the server, but some are missing or changed in the game folder.
    Repair { files: Vec<String>, entry: Arc<ModEntry> },
    NotFound,
}

impl ModStatus {
    /// The mod to install again, if anything needs to be downloaded.
    pub fn entry(&self) -> Option<&Arc<ModEntry>> {
        match self {
            ModStatus::Update { entry, .. } | ModStatus::Hotfix { entry, .. } | ModStatus::Repair { entry, .. } => Some(entry),
            _ => None,
        }
    }
}

/// Files of a mod that need to be downloaded again, split by cause.
#[derive(Debug, Default, PartialEq)]
pub struct FileDiff {
    /// Changed or added on the server since the install.
    pub hotfix: Vec<String>,
    /// Unchanged on the server, but missing or different in the game folder.
    pub damaged: Vec<String>,
}

fn norm_path(f: &ModFile) -> String {
    let p = if f.FilePath.is_empty() { &f.FileName } else { &f.FilePath };
    p.trim_start_matches(['/', '\\']).replace('\\', "/").to_lowercase()
}

/// Same content: equal size and (when the server gives one) equal MD5.
fn same_file(a: &ModFile, b: &ModFile) -> bool {
    a.FileSize == b.FileSize && a.FileHash.trim().eq_ignore_ascii_case(b.FileHash.trim())
}

/// Compares the server's files of a mod with the files recorded at install time. `local_ok[i]`
/// says whether `remote[i]` is present and correct in the game folder.
pub fn diff_files(remote: &[ModFile], recorded: &[ModFile], local_ok: &[bool]) -> FileDiff {
    let mut d = FileDiff::default();
    for (f, ok) in remote.iter().zip(local_ok) {
        if *ok {
            continue;
        }
        let key = norm_path(f);
        let unchanged = recorded.iter().any(|r| norm_path(r) == key && same_file(r, f));
        if unchanged { &mut d.damaged } else { &mut d.hotfix }.push(f.FileName.clone());
    }
    d
}

/// For every file: present in `gamedir` with the server's size and MD5. Only files of the right
/// size are hashed, and hashes are cached by size + modification time, so later checks are quick.
fn local_files_ok(gamedir: &str, files: &[&ModFile]) -> Vec<bool> {
    let mut ok = vec![false; files.len()];
    let mut to_hash = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let rel = if f.FilePath.is_empty() { &f.FileName } else { &f.FilePath };
        let path = join_game(gamedir, rel);
        let size = std::fs::metadata(&path).ok().filter(|m| m.is_file()).map(|m| m.len() as i64);
        if size != Some(f.FileSize) {
            continue;
        }
        if f.FileHash.trim().is_empty() {
            ok[i] = true;
        } else {
            to_hash.push((i, path));
        }
    }
    let paths: Vec<PathBuf> = to_hash.iter().map(|(_, p)| p.clone()).collect();
    for ((i, _), h) in to_hash.iter().zip(crate::update::hash_files(&paths, |_| {})) {
        ok[*i] = h.is_some_and(|h| h.eq_ignore_ascii_case(files[*i].FileHash.trim()));
    }
    ok
}

pub struct UpdateCheck {
    pub running: bool,
    pub updating_all: bool,
    /// key: installed mod name
    pub results: std::collections::HashMap<String, ModStatus>,
}

pub static MOD_UPDATES: LazyLock<Mutex<UpdateCheck>> =
    LazyLock::new(|| Mutex::new(UpdateCheck { running: false, updating_all: false, results: Default::default() }));

fn fetch_manifest(info: &ModInfo) -> Option<GameMod> {
    crate::modcache::fetch(&manifest_url(info), false).ok().map(|(m, _)| m)
}

/// Checks the installed mods of the current profile against the mod browser (background).
/// Mods installed by this launcher know their project; older installs are matched by name
/// once and then remembered in the profile.
pub fn check_updates() {
    start_check(None);
}

/// Installed mods with a file problem (hotfix on the server or damaged files) after the last check.
pub fn file_problems() -> Vec<String> {
    let u = lock(&MOD_UPDATES);
    let mut v: Vec<String> =
        u.results.iter().filter(|(_, s)| matches!(s, ModStatus::Hotfix { .. } | ModStatus::Repair { .. })).map(|(n, _)| n.clone()).collect();
    v.sort();
    v
}

/// The manifests the installed mods are compared with: fetched from the server.
fn fetch_for(installed: &[crate::profile::Gamemod]) -> Vec<(ModInfo, GameMod)> {
    let infos: Vec<ModInfo> = fetch_all_infos().unwrap_or_else(|e| {
        crate::error!("Mod update check: {e}");
        Vec::new()
    });
    // Known projects first; scan all manifests only if some install has no project info.
    let known: Vec<&ModInfo> = infos
        .iter()
        .filter(|i| installed.iter().any(|m| !m.ProjectName.is_empty() && m.ProjectName == i.ModPath && m.ModCreator.eq_ignore_ascii_case(&i.Publisher)))
        .collect();
    let need_scan = installed.iter().any(|m| m.ProjectName.is_empty());
    let to_fetch: Vec<&ModInfo> = if need_scan { infos.iter().collect() } else { known };
    std::thread::scope(|s| {
        let hs: Vec<_> = to_fetch.iter().map(|i| s.spawn(move || fetch_manifest(i).map(|m| ((*i).clone(), m)))).collect();
        hs.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    })
}

/// `known`: manifests the mod browser has just loaded (no extra requests); `None` fetches them.
fn start_check(known: Option<Vec<(ModInfo, GameMod)>>) {
    {
        let mut u = lock(&MOD_UPDATES);
        if u.running || u.updating_all {
            return;
        }
        u.running = true;
        u.results.clear();
    }
    state::repaint();
    std::thread::spawn(move || {
        let installed = state::current_profile().map(|p| p.Usermods).unwrap_or_default();
        let mut results = std::collections::HashMap::new();
        if !installed.is_empty() {
            let manifests = known.unwrap_or_else(|| fetch_for(&installed));
            let mut backfill = Vec::new();
            // Files of the mods whose version is current are checked in one go (parallel hashing).
            let gamedir = crate::db::get(|d| d.Usersettings.Gamedirectory.clone());
            let check_local = !gamedir.is_empty() && std::path::Path::new(&gamedir).is_dir();
            let same_version: Vec<(&crate::profile::Gamemod, &GameMod)> = installed
                .iter()
                .filter_map(|m| {
                    manifests
                        .iter()
                        .find(|(i, d)| if m.ProjectName.is_empty() { d.Modname == m.Name } else { i.ModPath == m.ProjectName && i.Publisher.eq_ignore_ascii_case(&m.ModCreator) })
                        .filter(|(_, d)| d.Modversion.trim() == m.Version.trim())
                        .map(|(_, d)| (m, d))
                })
                .collect();
            let all: Vec<&ModFile> = same_version.iter().flat_map(|(_, d)| d.File.iter()).collect();
            let all_ok = if check_local { local_files_ok(&gamedir, &all) } else { vec![true; all.len()] };
            let mut diffs = std::collections::HashMap::new();
            let mut at = 0;
            for (m, d) in &same_version {
                let n = d.File.len();
                diffs.insert(m.Name.clone(), diff_files(&d.File, &m.Files, &all_ok[at..at + n]));
                at += n;
            }
            for m in &installed {
                let found = manifests.iter().find(|(i, d)| {
                    if m.ProjectName.is_empty() {
                        d.Modname == m.Name
                    } else {
                        i.ModPath == m.ProjectName && i.Publisher.eq_ignore_ascii_case(&m.ModCreator)
                    }
                });
                let status = match found {
                    None => ModStatus::NotFound,
                    Some((info, data)) => {
                        if m.ProjectName.is_empty() {
                            backfill.push((m.Name.clone(), data.ProjectName.clone(), data.ModCreator.clone()));
                        }
                        let entry = || Arc::new(ModEntry { info: info.clone(), data: data.clone(), image: Mutex::new(None) });
                        match diffs.remove(&m.Name) {
                            None => ModStatus::Update { remote: data.Modversion.clone(), entry: entry() },
                            Some(d) if d.hotfix.is_empty() && d.damaged.is_empty() => ModStatus::UpToDate,
                            Some(d) => {
                                for f in &d.hotfix {
                                    crate::logger::mod_log(&m.Name, &format!("[MOD] Changed on the server (same version): {f}"));
                                }
                                for f in &d.damaged {
                                    crate::logger::mod_log(&m.Name, &format!("[MOD] Missing or changed in the game folder: {f}"));
                                }
                                if d.hotfix.is_empty() {
                                    ModStatus::Repair { files: d.damaged, entry: entry() }
                                } else {
                                    ModStatus::Hotfix { files: d.hotfix.into_iter().chain(d.damaged).collect(), entry: entry() }
                                }
                            }
                        }
                    }
                };
                results.insert(m.Name.clone(), status);
            }
            if !backfill.is_empty() {
                state::update_current_profile(|p| {
                    for (name, project, creator) in &backfill {
                        if let Some(m) = p.Usermods.iter_mut().find(|m| &m.Name == name) {
                            m.ProjectName = project.clone();
                            m.ModCreator = creator.clone();
                        }
                    }
                });
            }
        }
        let count = |f: fn(&ModStatus) -> bool| results.values().filter(|s| f(s)).count();
        crate::info!(
            "Mod update check: {} installed, {} updates, {} hotfixes, {} to repair",
            installed.len(),
            count(|s| matches!(s, ModStatus::Update { .. })),
            count(|s| matches!(s, ModStatus::Hotfix { .. })),
            count(|s| matches!(s, ModStatus::Repair { .. }))
        );
        let mut u = lock(&MOD_UPDATES);
        u.results = results;
        u.running = false;
        drop(u);
        state::repaint();
    });
}

/// Installs the given updates one after another, then checks again.
pub fn update_all(entries: Vec<Arc<ModEntry>>) {
    install_list(entries, 187);
}

// ---------------------------------------------------------------- download queue

/// Mods selected in the browser for a batch download (kept across pages).
pub static QUEUE: LazyLock<Mutex<Vec<Arc<ModEntry>>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub fn queued(name: &str) -> bool {
    lock(&QUEUE).iter().any(|e| e.data.Modname == name)
}

pub fn queue_toggle(entry: &Arc<ModEntry>) {
    let mut q = lock(&QUEUE);
    if let Some(i) = q.iter().position(|e| e.data.Modname == entry.data.Modname) {
        q.remove(i);
    } else {
        q.push(entry.clone());
    }
}

pub fn queue_clear() {
    lock(&QUEUE).clear();
}

/// Installs every queued mod one after another and empties the queue.
pub fn install_queue() {
    let list = std::mem::take(&mut *lock(&QUEUE));
    install_list(list, 199);
}

/// Sequential install of several mods; `label` = text id with "{0} of {1}".
fn install_list(entries: Vec<Arc<ModEntry>>, label: usize) {
    {
        let mut u = lock(&MOD_UPDATES);
        if u.updating_all || u.running || entries.is_empty() {
            return;
        }
        u.updating_all = true;
    }
    std::thread::spawn(move || {
        let n = entries.len();
        for (i, e) in entries.iter().enumerate() {
            while !begin_install(&e.data.Modname) {
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            lock(&INSTALL).status = fmt(&t(label), &[&(i + 1), &n]);
            install_body(e);
        }
        lock(&MOD_UPDATES).updating_all = false;
        check_updates();
    });
}
