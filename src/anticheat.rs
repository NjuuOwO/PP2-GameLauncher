//! Process watchdog (port of `Core/AntiCheat.cs`).

use crate::lang::t;
use crate::state;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

const CHEAT_TOOLS: &[&str] = &[
    "cheatengine", "artmoney", "ollydbg", "x64dbg", "hackerbot", "gamehacker", "Trainer", "SpeedHack", "DLLInjector",
    "Aimbot", "WallHack", "AutoClicker", "MemoryScanner", "Extreme Injector", "NoClip", "LagSwitch", "FPSUnlocker",
    "AssemblyInjector", "KernelDebugger", "injector", "Fly", "Fly mod", "Fly Hack", "Custom Name", "TDU2 Nissan GT-R Drift",
    "cyborg", "Cyborg II", "cheat engine", "ce", "ce64", "speedhack", "table", "memory editor", "memory viewer", "trainer",
    "trainer64", "inject", "dll inject", "dll injector", "manual map", "mapper", "loader", "modloader", "ida", "ida64",
    "ida pro", "ghidra", "radare2", "r2", "dnspy", "dnspyex", "hook", "detour", "minhook", "easyhook", "trampoline",
    "inline hook", "macro", "macros", "autohotkey", "ahk", "auto input", "scripted input",
];

static CHEATS_LOWER: LazyLock<HashSet<String>> = LazyLock::new(|| CHEAT_TOOLS.iter().map(|s| s.to_lowercase()).collect());

const MESSAGES: &[&str] = &[
    "AntiCheat: Unauthorized software detected.",
    "Nice try. Really. But no.",
    "That was not skill. That was software.",
    "Cheat detected. Talent not found.",
    "Speedrun any%: Disconnected.",
    "Skill.exe was not found.",
    "Fair play is optional. AntiCheat is not.",
    "Session terminated by AntiCheat.",
];

static MONITORING: AtomicBool = AtomicBool::new(false);

fn is_cheat_tool(name: &str) -> bool {
    CHEATS_LOWER.contains(&name.to_lowercase())
}

/// `CanRungame` – no known tool may be running when the game starts.
pub fn can_run_game() -> bool {
    for (_, name) in crate::winutil::processes() {
        if is_cheat_tool(&name) {
            crate::warn!("sussy process detected on startup: {name}");
            return false;
        }
    }
    true
}

/// Watches for newly started processes every 10 s while the game runs.
pub fn start_monitoring() {
    if MONITORING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let mut known: HashSet<u32> = crate::winutil::processes().into_iter().map(|(pid, _)| pid).collect();
        while MONITORING.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(10));
            if !MONITORING.load(Ordering::SeqCst) {
                break;
            }
            let current = crate::winutil::processes();
            let mut detected = false;
            for (pid, name) in &current {
                if known.insert(*pid) && is_cheat_tool(name) {
                    crate::warn!("Cheat tool started while playing: {name}");
                    detected = true;
                }
            }
            let ids: HashSet<u32> = current.iter().map(|(p, _)| *p).collect();
            known.retain(|p| ids.contains(p));
            if detected {
                handle_detection();
                break;
            }
        }
        MONITORING.store(false, Ordering::SeqCst);
    });
}

pub fn stop_monitoring() {
    MONITORING.store(false, Ordering::SeqCst);
}

/// Marks the game window as a secured session.
pub fn decorate(pid: u32) -> bool {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let id: String = (0..8).map(|_| CHARS[fastrand::usize(..CHARS.len())] as char).collect();
    if crate::winutil::set_main_window_title(pid, &format!("Project Paradise 2 - Secured Session [{id}]")) {
        state::status().sec_session = id;
        return true;
    }
    false
}

fn handle_detection() {
    let msg = MESSAGES[fastrand::usize(..MESSAGES.len())];
    crate::info!("{msg}");
    crate::info!("game killed by Kuxii ;) SecId: {}", state::status().sec_session);
    crate::game::kill_game();
    crate::winutil::message(&t(110), &t(109), crate::winutil::Icon::Error);
}
