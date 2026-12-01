//! Launcher self-update from GitHub Releases (`NjuuOwO/PP2-GameLauncher`).
//!
//! The newest published (non-draft, non-prerelease) release is compared with the running
//! version by its tag (`v1.1` / `v1.1.0` / `1.1.0`). Updating downloads the release's `.exe` asset next to
//! the running launcher, renames the running exe to `*.old.exe` (Windows allows renaming a
//! running exe, not overwriting it), moves the new one into place and restarts. The old file is
//! removed on the next start.

use crate::constants::LAUNCHER_VERSION;
use crate::state::{self, lock};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

pub const REPO: &str = "NjuuOwO/PP2-GameLauncher";

#[derive(Deserialize, Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

impl Release {
    pub fn version(&self) -> String {
        version_from_tag(&self.tag_name)
    }

    /// The launcher executable of the release (`Uplauncher*.exe` preferred, else any `.exe`).
    pub fn exe_asset(&self) -> Option<&Asset> {
        let exes: Vec<&Asset> = self.assets.iter().filter(|a| a.name.to_lowercase().ends_with(".exe")).collect();
        exes.iter().find(|a| a.name.to_lowercase().starts_with("uplauncher")).copied().or(exes.first().copied())
    }
}

/// "v1.1.0" / "V1.1.0" / "1.1.0" / "release-1.1.0" → "1.1.0"
pub fn version_from_tag(tag: &str) -> String {
    let start = tag.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
    tag[start..].trim().to_string()
}

pub fn is_newer(tag: &str) -> bool {
    crate::net::version_cmp(&version_from_tag(tag), LAUNCHER_VERSION) == std::cmp::Ordering::Greater
}

#[derive(Clone)]
pub enum Check {
    NotChecked,
    Checking,
    UpToDate,
    Available(Release),
    Failed(String),
}

pub struct UpdateState {
    pub check: Check,
    /// download progress 0..1 while installing
    pub progress: Option<f32>,
    pub error: Option<String>,
}

pub static STATE: LazyLock<Mutex<UpdateState>> =
    LazyLock::new(|| Mutex::new(UpdateState { check: Check::NotChecked, progress: None, error: None }));

/// Queries the latest release. `Ok(None)` = no newer release (or no release published yet).
pub fn fetch_latest() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let resp = crate::net::get_string_with(&url, 10, &[("Accept", "application/vnd.github+json")]);
    match resp {
        Ok(text) => {
            let r: Release = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            Ok(is_newer(&r.tag_name).then_some(r))
        }
        // 404 = the repository has no published release yet
        Err(e) if e.contains("HTTP 404") => Ok(None),
        Err(e) => Err(e),
    }
}

/// Background check. `navigate` opens the update page when an update exists.
pub fn check(navigate: bool, report_up_to_date: bool) {
    lock(&STATE).check = Check::Checking;
    state::repaint();
    std::thread::spawn(move || {
        let result = fetch_latest();
        let mut s = lock(&STATE);
        s.check = match result {
            Ok(Some(r)) => {
                crate::info!("Launcher update available: {} -> {}", LAUNCHER_VERSION, r.version());
                if navigate {
                    state::navigate(state::NavRequest::LauncherUpdate);
                }
                Check::Available(r)
            }
            Ok(None) => {
                crate::info!("Launcher is up to date ({LAUNCHER_VERSION})");
                if report_up_to_date {
                    state::toast(crate::lang::fmt(&crate::lang::t(250), &[&LAUNCHER_VERSION]), true);
                }
                Check::UpToDate
            }
            Err(e) => {
                crate::error!("Launcher update check failed: {e}");
                if report_up_to_date {
                    state::toast(crate::lang::fmt(&crate::lang::t(251), &[&e]), false);
                }
                Check::Failed(e)
            }
        };
        drop(s);
        state::repaint();
    });
}

fn exe_paths() -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("no launcher folder")?.to_path_buf();
    let stem = exe.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Uplauncher".into());
    Ok((exe.clone(), dir.join(format!("{stem}.update.exe")), dir.join(format!("{stem}.old.exe"))))
}

/// Removes the `*.old.exe` left by a previous self-update (called on start).
pub fn cleanup_old() {
    if let Ok((_, update, old)) = exe_paths() {
        for p in [old, update] {
            for _ in 0..10 {
                if !p.exists() || std::fs::remove_file(&p).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
    }
}

/// Downloads the release exe, swaps it in and restarts the launcher (does not return on success).
pub fn install(release: Release) {
    {
        let mut s = lock(&STATE);
        if s.progress.is_some() {
            return;
        }
        s.progress = Some(0.0);
        s.error = None;
    }
    std::thread::spawn(move || {
        let res = (|| -> Result<(), String> {
            let asset = release.exe_asset().ok_or_else(|| crate::lang::t(252))?.clone();
            let (exe, update, old) = exe_paths()?;
            let _ = std::fs::remove_file(&update);
            crate::net::download_to(&asset.browser_download_url, &update, |got, total| {
                let total = if total > 0 { total } else { asset.size.max(1) };
                lock(&STATE).progress = Some((got as f32 / total as f32).min(1.0));
                state::repaint();
            })?;
            // Sanity check: a Windows executable ("MZ" header) and not an error page.
            let head = std::fs::read(&update).map_err(|e| e.to_string())?;
            if head.len() < 1024 * 100 || &head[..2] != b"MZ" {
                let _ = std::fs::remove_file(&update);
                return Err("the downloaded file is not a valid launcher executable".into());
            }
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&exe, &old).map_err(|e| format!("{}: {e}", exe.display()))?;
            if let Err(e) = std::fs::rename(&update, &exe) {
                let _ = std::fs::rename(&old, &exe); // roll back
                return Err(format!("{}: {e}", exe.display()));
            }
            crate::info!("Launcher updated to {}, restarting", release.version());
            let args: Vec<String> = std::env::args().skip(1).collect();
            // The new process may need elevation (manifest), so start it through the shell.
            let params = args.join(" ");
            if !crate::winutil::shell_open_with_args(&exe.to_string_lossy(), &params) {
                return Err("could not start the updated launcher".into());
            }
            crate::game::close_launcher();
        })();
        if let Err(e) = res {
            crate::error!("Launcher update failed: {e}");
            let mut s = lock(&STATE);
            s.progress = None;
            s.error = Some(e);
            drop(s);
            state::repaint();
        }
    });
}
