//! Starting / monitoring / stopping the game (port of `Core/GameRunner.cs` and the
//! game-related parts of `Core/BackgroundWorker.cs`).

use crate::discord::{self, Presence};
use crate::profile::{self, GT_TDU2};
use crate::state::{self, lock};
use crate::winutil::{self, Icon};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::Mutex;
use std::time::Duration;

static CHILD: Mutex<Option<Child>> = Mutex::new(None);

const TITLE: &str = "Project Paradise 2 - Gamestart";

/// Fetches a serial from the generator when `key.txt` is missing.
fn get_key() -> String {
    crate::warn!("Missing key, connect to the generator");
    crate::net::get_string(&format!("{}/Requests/serial.php", crate::constants::CDN), 5).unwrap_or_default()
}

/// `BackgroundWorker.RunGame` – non-blocking, the UI stays responsive while the game runs.
pub fn run_game() {
    if state::status().game_running {
        return;
    }
    state::status().game_running = true;
    state::repaint();
    std::thread::Builder::new()
        .name("game".into())
        .spawn(|| {
            let ok = run_game_blocking();
            state::status().game_running = false;
            if !ok {
                crate::info!("Game start aborted");
            }
            state::repaint();
        })
        .ok();
}

fn run_game_blocking() -> bool {
    // Never start the game while a cloud upload/download is replacing the save (max 2 min).
    for _ in 0..240 {
        if !lock(&crate::cloud::CLOUD).busy {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let Some(profile) = state::current_profile() else {
        crate::error!("Failed run Game -> no Profile Selected!");
        return false;
    };
    profile.update_registry();

    if crate::db::get(|d| d.Usersettings.BackupType) == crate::db::BACKUP_ON_START {
        crate::backup::create_backup_async();
    }
    discord::reset_time();

    if !Path::new(&profile.Gamepath).is_file() {
        return false;
    }
    if !crate::anticheat::can_run_game() {
        crate::warn!("Cheat Tool detected, aborting game start.");
        winutil::message("Failed run Game: 0x14", TITLE, Icon::Error);
        return false;
    }
    if profile.Gametype == GT_TDU2 {
        let key = Path::new(&profile.Basedir).join("key.txt");
        if !key.exists() {
            let k = get_key();
            crate::warn!("Missing Key dedect Generate it: {k} ");
            let _ = std::fs::write(&key, k);
        }
    }
    profile::set_large_address_aware(&profile.Gamepath, profile.LAAEnabled);

    let mut _mutex = None;
    if profile.is_tdu2() {
        discord::set(if profile.OnlineMode { Presence::Online } else { Presence::Offline });
        match winutil::create_mutex(profile.mutex_name()) {
            Some(m) => _mutex = Some(m),
            None => return false, // already running
        }
    } else {
        discord::set(Presence::Tdu1);
    }

    let workdir = Path::new(&profile.Gamepath).parent().map(Path::to_path_buf).unwrap_or_default();
    let child = Command::new(&profile.Gamepath).raw_arg(profile.launch_arguments()).current_dir(&workdir).spawn();
    let child = match child {
        Ok(c) => c,
        Err(e) => {
            crate::error!("An error occurred while starting the game: {e}");
            winutil::message("Failed run Game: 0x7F", TITLE, Icon::Error);
            return false;
        }
    };
    let pid = child.id();
    *lock(&CHILD) = Some(child);
    crate::anticheat::start_monitoring();
    crate::info!("Game ({}) started, -> {} args: {}", profile.Profilename, profile.Gamepath, profile.Arguments);

    if crate::args::get().hide_on_start {
        state::set_minimized(true);
    } else {
        crate::warn!("Stop hiding launcher, flag is active");
    }

    // Monitor: decorate once after 4 s, poll for exit. The game mutex is held until the game exits.
    let mut decorated = false;
    let mut waited = Duration::ZERO;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        waited += Duration::from_millis(500);
        let exited = match lock(&CHILD).as_mut() {
            Some(c) => !matches!(c.try_wait(), Ok(None)),
            None => true,
        };
        if exited {
            break;
        }
        // The game window appears some seconds after the process; retry until it exists.
        if !decorated && waited >= Duration::from_secs(4) && waited <= Duration::from_secs(120) {
            decorated = crate::anticheat::decorate(pid);
        }
    }
    lock(&CHILD).take();
    crate::info!("Game exited after {} s", waited.as_secs());
    drop(_mutex);
    crate::anticheat::stop_monitoring();

    // RestoreApplication
    discord::set(Presence::Closed);
    if crate::db::get(|d| d.Usersettings.BackupType) == crate::db::BACKUP_ON_CLOSE {
        crate::backup::create_backup_async();
    }
    if crate::args::get().hide_on_start {
        state::set_minimized(false);
    }
    // Automatic cloud save sync after the game closed (if enabled).
    crate::cloud::auto_sync("game closed");
    true
}

/// Kills the game if it is running.
pub fn kill_game() {
    if let Some(mut c) = lock(&CHILD).take() {
        if matches!(c.try_wait(), Ok(None)) {
            if let Err(e) = c.kill() {
                crate::error!("An error occurred while killing the game process: {e}");
                winutil::message("Failed run Game: 0x9D", TITLE, Icon::Error);
            }
            let _ = c.wait();
        }
    }
}

/// `BackgroundWorker.CloseLauncher`
pub fn close_launcher() -> ! {
    discord::stop();
    crate::db::save();
    crate::nat::remove_mapping();
    kill_game();
    std::process::exit(0);
}
