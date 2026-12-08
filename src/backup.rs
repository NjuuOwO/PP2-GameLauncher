//! Savegame backups (port of `Core/Savebackup.cs`) + shared zip helpers.

use crate::constants::{backups_dir, SAVE_FOLDER};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

/// Zips a whole directory tree (`ZipFile.CreateFromDirectory`).
pub fn zip_dir(src: &Path, dest: &Path) -> Result<(), String> {
    let file = File::create(dest).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(BufWriter::new(file));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut stack = vec![src.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = fs::read_dir(&dir).map_err(|e| e.to_string())?;
        for entry in rd.flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(src).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                zip.add_directory(format!("{rel}/"), opts).map_err(|e| e.to_string())?;
                stack.push(path);
            } else {
                // Keep the real modification time (without it every entry is dated 1980, which
                // would break the cloud/local DATA comparison).
                let mut fopts = opts;
                if let Some(lt) = entry.metadata().ok().and_then(|m| m.modified().ok()).and_then(crate::winutil::to_local) {
                    if let Ok(dt) = zip::DateTime::from_date_and_time(lt.year, lt.month as u8, lt.day as u8, lt.hour as u8, lt.minute as u8, lt.second as u8) {
                        fopts = fopts.last_modified_time(dt);
                    }
                }
                zip.start_file(rel, fopts).map_err(|e| e.to_string())?;
                let mut f = File::open(&path).map_err(|e| e.to_string())?;
                std::io::copy(&mut f, &mut zip).map_err(|e| e.to_string())?;
            }
        }
    }
    zip.finish().map_err(|e| e.to_string())?.flush().map_err(|e| e.to_string())
}

/// Extracts every entry of `zip_path` into the single file `target` (game/mod updates ship
/// one file per zip; the original extracted each entry to the same path).
pub fn extract_single(zip_path: &Path, target: &Path) -> Result<(), String> {
    let f = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| e.to_string())?;
    if let Some(parent) = target.parent() {
        let _ = fs::create_dir_all(parent);
    }
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let mut out = BufWriter::with_capacity(1 << 20, File::create(target).map_err(|e| format!("{}: {e}", target.display()))?);
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn create_backup_in(source: &Path, target: &Path, max_backups: i32) {
    if !source.is_dir() {
        crate::info!("The local savegame backup folder does not exist.");
        return;
    }
    let _ = fs::create_dir_all(target);
    let re = regex::Regex::new(r"^Backup_(\d+)\.zip$").expect("valid regex");
    let mut existing: Vec<(std::time::SystemTime, std::path::PathBuf, u32)> = fs::read_dir(target)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    let n = re.captures(&name)?.get(1)?.as_str().parse().ok()?;
                    let created = e.metadata().and_then(|m| m.created()).unwrap_or(std::time::UNIX_EPOCH);
                    Some((created, e.path(), n))
                })
                .collect()
        })
        .unwrap_or_default();
    existing.sort_by_key(|(c, _, _)| *c);
    let max_number = existing.iter().map(|(_, _, n)| *n).max().unwrap_or(0);
    if existing.len() as i32 >= max_backups.max(1) {
        if let Some((_, oldest, _)) = existing.first() {
            let _ = fs::remove_file(oldest);
            crate::warn!("Backup limit reached, deleting the oldest backup: {}", oldest.display());
        }
    }
    let name = target.join(format!("Backup_{:02}.zip", max_number + 1));
    match zip_dir(source, &name) {
        Ok(()) => crate::info!("Backup created: {}", name.display()),
        Err(e) => crate::error!("Backup failed: {e}"),
    }
}

/// Creates a savegame backup in the background when local backups are enabled.
pub fn create_backup_async() {
    let (enabled, max) = crate::db::get(|d| (d.Usersettings.LocalBackup, d.Usersettings.NumOfBackups));
    if !enabled {
        return;
    }
    std::thread::spawn(move || {
        crate::info!("Start Create Backup");
        create_backup_in(&SAVE_FOLDER, &backups_dir(), max);
    });
}

// ---------------------------------------------------------------- restore

#[derive(Clone)]
pub struct BackupEntry {
    pub path: std::path::PathBuf,
    pub name: String,
    pub modified: String,
    pub size: u64,
    pub kind: BackupKind,
}

/// Prefix of backups made with the "Create backup now" button (never rotated away).
pub const MANUAL_PREFIX: &str = "Manual";

/// Where a backup came from, told by its file name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackupKind {
    /// `Backup_NN.zip`: made when the game closes, oldest deleted over the limit.
    Auto,
    /// `Manual_<date>.zip`: made by the user.
    Manual,
    /// `SaveBeforeRestore_<date>.zip`: the save just before a backup was restored.
    BeforeRestore,
    /// `SaveBeforeCloudDownload_<date>.zip`: the save just before the cloud save replaced it.
    BeforeCloud,
    Other,
}

pub fn backup_kind(name: &str) -> BackupKind {
    let n = name.to_ascii_lowercase();
    if n.starts_with("backup_") {
        BackupKind::Auto
    } else if n.starts_with(&format!("{}_", MANUAL_PREFIX.to_ascii_lowercase())) {
        BackupKind::Manual
    } else if n.starts_with("savebeforerestore") {
        BackupKind::BeforeRestore
    } else if n.starts_with("savebeforeclouddownload") {
        BackupKind::BeforeCloud
    } else {
        BackupKind::Other
    }
}

/// "Create backup now": zips the current save (None when the save folder is empty).
pub fn create_manual() -> Result<Option<std::path::PathBuf>, String> {
    archive_save(MANUAL_PREFIX)
}

/// All `*.zip` in `Local_Backups`, newest first.
pub fn list_backups() -> Vec<BackupEntry> {
    let mut v: Vec<(std::time::SystemTime, BackupEntry)> = fs::read_dir(backups_dir())
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")))
                .filter_map(|e| {
                    let m = e.metadata().ok()?;
                    let t = m.modified().ok()?;
                    Some((
                        t,
                        BackupEntry {
                            path: e.path(),
                            name: e.file_name().to_string_lossy().to_string(),
                            kind: backup_kind(&e.file_name().to_string_lossy()),
                            modified: crate::winutil::to_local(t).map(|l| l.display()).unwrap_or_default(),
                            size: m.len(),
                        },
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|(_, e)| e).collect()
}

/// Zips the current savegame folder to `Local_Backups/<prefix>_<date>.zip` (None if empty).
pub fn archive_save(prefix: &str) -> Result<Option<std::path::PathBuf>, String> {
    let has_files = fs::read_dir(&*SAVE_FOLDER).map(|mut d| d.next().is_some()).unwrap_or(false);
    if !has_files {
        return Ok(None);
    }
    let dir = backups_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let n = crate::winutil::local_time();
    let path = dir.join(format!("{prefix}_{:04}-{:02}-{:02}_{:02}-{:02}-{:02}.zip", n.year, n.month, n.day, n.hour, n.minute, n.second));
    zip_dir(&SAVE_FOLDER, &path)?;
    crate::info!("Savegame archived: {}", path.display());
    Ok(Some(path))
}

/// Extracts a savegame archive into `dest`, overwriting existing files.
pub fn extract_all(zip_path: &Path, dest: &Path) -> Result<(), String> {
    let f = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = entry.enclosed_name() else { continue };
        let out = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut w = File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        std::io::copy(&mut entry, &mut w).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Replaces the savegame folder with the content of `zip`. The current save is archived first
/// (`SaveBeforeRestore_<date>.zip`); nothing is touched if the archive is unreadable.
/// Returns the path of that safety archive.
pub fn restore(zip: &Path) -> Result<Option<std::path::PathBuf>, String> {
    if crate::state::status().game_running {
        return Err(crate::lang::t(175));
    }
    // Validate first.
    {
        let f = File::open(zip).map_err(|e| e.to_string())?;
        let mut a = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| e.to_string())?;
        let files = (0..a.len()).filter(|&i| a.by_index(i).map(|e| !e.is_dir() && e.enclosed_name().is_some()).unwrap_or(false)).count();
        if files == 0 {
            return Err("the backup is empty".into());
        }
    }
    let archived = archive_save("SaveBeforeRestore")?;
    // Clear the current save (it is archived) so files that are not in the backup do not stay.
    if SAVE_FOLDER.components().count() < 3 {
        return Err(format!("refusing to clear {}", SAVE_FOLDER.display()));
    }
    if let Ok(rd) = fs::read_dir(&*SAVE_FOLDER) {
        for e in rd.flatten() {
            let p = e.path();
            let r = if p.is_dir() { fs::remove_dir_all(&p) } else { fs::remove_file(&p) };
            r.map_err(|err| format!("{}: {err}", p.display()))?;
        }
    }
    fs::create_dir_all(&*SAVE_FOLDER).map_err(|e| e.to_string())?;
    extract_all(zip, &SAVE_FOLDER)?;
    crate::info!("Savegame restored from {}", zip.display());
    Ok(archived)
}
