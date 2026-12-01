//! Background start-up work (port of `BackgroundWorker.ReadArgs`, `GetLauncherVersion`,
//! `Utils.UpdateConnection`, news / server state / About data loading).
//! Everything runs concurrently so the window is usable immediately.

use crate::constants::{CDN, LAUNCHER_VERSION, SERVER, SERVER_STATE_URL};
use crate::lang::t;
use crate::profile::GameProfile;
use crate::state::{self, lock, Fetch, NavRequest, NewsEntry, ServerState};
use crate::winutil::{self, Icon};
use serde::Deserialize;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

pub fn start() {
    reload_profiles();
    refresh_home();

    std::thread::Builder::new()
        .name("network-test".into())
        .spawn(|| {
            crate::nat::run_test();
            let nat = state::status().nat_type.clone();
            let steam = state::current_profile().map(|p| p.SteamBuild).unwrap_or(false);
            crate::registry::update_key("NetworkNatType", &nat, steam);
            state::status().can_run = true;
            state::repaint();
            if crate::args::get().auto_run {
                crate::game::run_game();
            }
        })
        .ok();

    std::thread::spawn(check_launcher_version);

    // Automatic cloud save sync on launcher start (if enabled).
    crate::cloud::auto_sync("launcher start");

    std::thread::spawn(|| {
        convert_legacy_settings();
        if crate::db::get(|d| d.Usersettings.DiscordRPC) {
            crate::discord::init();
            crate::discord::set(crate::discord::Presence::Start);
        }
        update_hosts();
    });

    // Discord party refresh (`OnRefresh`), every 5 s while an online TDU2 profile is selected.
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(5));
        let online = state::current_profile().is_some_and(|p| p.OnlineMode);
        if online && crate::discord::is_running() {
            let id = crate::registry::user_id();
            if id != -1 {
                crate::discord::update_party(id);
            }
        }
    });
}

pub fn reload_profiles() {
    let list = crate::profile::read_all();
    for p in &list {
        crate::info!("Found Profile: {} Path: {} Args: {}", p.Profilename, p.Gamepath, p.Arguments);
    }
    *state::profiles() = list;
    state::repaint();
}

/// Server player count + launcher news (Home page refresh).
pub fn refresh_home() {
    {
        let mut s = state::status();
        s.server = Fetch::Loading;
    }
    std::thread::spawn(|| {
        let res = crate::net::get_string(SERVER_STATE_URL, 6).ok().and_then(|s| serde_json::from_str::<ServerState>(&s).ok());
        state::status().server = match res {
            Some(v) => Fetch::Ready(v),
            None => Fetch::Failed,
        };
        state::repaint();
    });
    std::thread::spawn(|| {
        let res = crate::net::get_string(&format!("{CDN}/Requests/news.json"), 10)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str::<Vec<NewsEntry>>(&s).map_err(|e| e.to_string()));
        state::status().news = match res {
            Ok(v) => Fetch::Ready(v),
            Err(e) => {
                crate::error!("Error Reading Launchernews: {e}");
                Fetch::Ready(Vec::new())
            }
        };
        state::repaint();
    });
}

fn check_launcher_version() {
    match crate::net::get_string(&format!("{CDN}/Requests/Launcherversion.php"), 10) {
        Ok(news) => {
            state::status().launcher_news = news.clone();
            if crate::db::get(|d| d.Usersettings.Autoupdatecheck) {
                let web = news.split('|').next().unwrap_or("").trim().to_string();
                match crate::net::version_cmp(&web, LAUNCHER_VERSION) {
                    std::cmp::Ordering::Greater => {
                        crate::info!("Update available! Current version: {LAUNCHER_VERSION}, New version: {web}");
                        state::navigate(NavRequest::LauncherUpdate);
                    }
                    std::cmp::Ordering::Equal => crate::info!("Launcher is up to date"),
                    std::cmp::Ordering::Less => crate::info!("Local version is newer (dev build?)"),
                }
            }
        }
        Err(e) => {
            state::status().launcher_news = format!("Unable to Load Last News from Server|{LAUNCHER_VERSION}");
            crate::error!("Failed to get the launcher version {e}");
        }
    }
    state::repaint();
}

/// Old launcher versions stored the game path in the settings – offer to convert it to a profile.
fn convert_legacy_settings() {
    let (dir, exe) = crate::db::get(|d| (d.Usersettings.Gamedirectory.clone(), d.Usersettings.ExePath.clone()));
    if !state::profiles().is_empty() || dir.is_empty() || exe.is_empty() {
        return;
    }
    crate::info!("Launcher update dedected, Try Auto Create Profile from Old Settings.");
    const TITLE: &str = "Project Paradise 2 - Database Update";
    if winutil::ask(&t(139), TITLE) {
        match GameProfile::create("Converted Profile", &exe, "") {
            Ok(mut p) => {
                p.OnlineMode = true;
                p.save();
                reload_profiles();
                winutil::message(&t(141), TITLE, Icon::Info);
            }
            Err(e) => crate::error!("Profile conversion failed: {e}"),
        }
    } else {
        winutil::message(&t(140), TITLE, Icon::Warning);
    }
}

/// `Utils.UpdateConnection` – redirects the original TDU2 servers to the PP2 relay via hosts.
fn update_hosts() {
    const IP: &str = "194.164.199.240";
    let comment = "#Set Custom Connection to PP2-Server without Modify Gamefiles";
    let mut required: Vec<String> = vec![
        "#".into(),
        "# Custom Connection for PP2 Server".into(),
        "#".into(),
        format!("{IP} testdriveunlimited2.com #Server is Offline, Lets Relay it"),
        "#".into(),
        "# Server Proxys".into(),
        "#".into(),
    ];
    for i in 1..=8 {
        required.push(format!("{IP} pc-proxy{i}.testdriveunlimited2.com {comment}"));
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let path = std::path::Path::new(&root).join(r"System32\drivers\etc\hosts");
    let fail = |extra: &str| {
        winutil::message(
            &format!("The server connection patch was unsuccessful. \nYou should manually set the connection after the game update.{extra}"),
            "Project Paradise 2",
            Icon::Info,
        )
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        fail("");
        return;
    };
    let current: std::collections::HashSet<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    let missing: Vec<&String> = required.iter().filter(|e| !current.contains(e.as_str())).collect();
    if missing.is_empty() {
        return;
    }
    let mut append = String::new();
    for e in &missing {
        append += "\n";
        append += e;
        crate::info!("Add host entry: {e}");
    }
    let res = std::fs::OpenOptions::new().append(true).open(&path).and_then(|mut f| std::io::Write::write_all(&mut f, append.as_bytes()));
    if let Err(e) = res {
        fail(&format!("\n error:{e}"));
    }
}

// ---------------------------------------------------------------- About page data

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
#[allow(non_snake_case)]
pub struct Stuff {
    pub Team: Vec<String>,
    pub Patreons: Vec<String>,
    pub Booster: Vec<String>,
}

pub static ABOUT: LazyLock<Mutex<Fetch<Stuff>>> = LazyLock::new(|| Mutex::new(Fetch::Loading));

pub fn load_about() {
    std::thread::spawn(|| {
        let res = crate::net::get_string(&format!("http://{SERVER}:9024/Getstuff"), 10)
            .ok()
            .and_then(|s| serde_json::from_str::<Stuff>(&s).ok());
        *lock(&ABOUT) = match res {
            Some(mut s) => {
                for list in [&mut s.Team, &mut s.Patreons, &mut s.Booster] {
                    for name in list.iter_mut() {
                        *name = filter_badwords(name);
                    }
                }
                Fetch::Ready(s)
            }
            None => Fetch::Failed,
        };
        state::repaint();
    });
}

static BADWORD_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    let alts: Vec<String> = crate::constants::BADWORDS.iter().map(|w| regex::escape(w)).collect();
    regex::Regex::new(&format!(r"(?i)\b(?:{})\b", alts.join("|"))).expect("valid regex")
});

pub fn filter_badwords(input: &str) -> String {
    BADWORD_RE.replace_all(input, "***").to_string()
}
