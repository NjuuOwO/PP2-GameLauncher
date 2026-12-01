//! Discord Rich Presence over the local IPC pipe (replaces the DiscordRichPresence NuGet package,
//! port of `Core/DiscordIntegration.cs`). One thread owns the pipe; everything else sends commands.

use crate::state::{self, lock};
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const APP_ID: &str = "964267884383711254";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Presence {
    Start,
    Online,
    Offline,
    Tdu1,
    Closed,
}

enum Cmd {
    Set(Presence),
    Party { id: String, size: i64, max: i64, secret: String },
    ResetTime,
    Stop,
}

static TX: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn send(cmd: Cmd) {
    if let Some(tx) = lock(&TX).as_ref() {
        let _ = tx.send(cmd);
    }
}

pub fn set(p: Presence) {
    send(Cmd::Set(p));
}

/// `SetRpcTime` – restart the elapsed timer.
pub fn reset_time() {
    send(Cmd::ResetTime);
}

pub fn stop() {
    if let Some(tx) = lock(&TX).take() {
        let _ = tx.send(Cmd::Stop);
    }
}

pub fn is_running() -> bool {
    lock(&TX).is_some()
}

pub fn init() {
    let mut guard = lock(&TX);
    if guard.is_some() {
        return;
    }
    if crate::registry::user_id() == -1 {
        crate::warn!("UserId is -1, Regestry issue?");
    }
    if let Ok(exe) = std::env::current_exe() {
        crate::registry::register_discord_scheme(APP_ID, &exe.to_string_lossy());
    }
    let (tx, rx) = channel::<Cmd>();
    *guard = Some(tx);
    drop(guard);
    std::thread::Builder::new()
        .name("discord-rpc".into())
        .spawn(move || {
            let mut st = RpcState {
                presence: Presence::Start,
                launcher_start: now(),
                start: now(),
                party: None,
            };
            loop {
                let Some(mut pipe) = connect() else {
                    // Discord not running: keep consuming commands, retry every 10 s.
                    let deadline = std::time::Instant::now() + Duration::from_secs(10);
                    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
                        match rx.recv_timeout(left) {
                            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                            Ok(c) => st.apply(c),
                            Err(RecvTimeoutError::Timeout) => break,
                        }
                    }
                    continue;
                };
                if write_frame(&mut pipe, 0, &json!({"v": 1, "client_id": APP_ID})).is_err() {
                    continue;
                }
                crate::info!("Discord RPC connected");
                'conn: loop {
                    match rx.recv_timeout(Duration::from_millis(250)) {
                        Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => {
                            let _ = write_frame(&mut pipe, 1, &activity_cmd(None));
                            crate::info!("Discord RPC client deinitialized successfully.");
                            return;
                        }
                        Ok(c) => {
                            st.apply(c);
                            if write_frame(&mut pipe, 1, &activity_cmd(Some(st.activity()))).is_err() {
                                break 'conn;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    loop {
                        match available(&pipe) {
                            Some(n) if n >= 8 => {}
                            Some(_) => break,
                            None => break 'conn,
                        }
                        let Ok((op, payload)) = read_frame(&mut pipe) else { break 'conn };
                        match op {
                            1 => {
                                let evt = payload.get("evt").and_then(Value::as_str).unwrap_or("");
                                match evt {
                                    "READY" => {
                                        on_ready(&payload);
                                        let sub = json!({"cmd": "SUBSCRIBE", "evt": "ACTIVITY_JOIN", "args": {}, "nonce": nonce()});
                                        let _ = write_frame(&mut pipe, 1, &sub);
                                        if write_frame(&mut pipe, 1, &activity_cmd(Some(st.activity()))).is_err() {
                                            break 'conn;
                                        }
                                    }
                                    "ACTIVITY_JOIN" => {
                                        let secret = payload["data"]["secret"].as_str().unwrap_or("").to_string();
                                        std::thread::spawn(move || on_join(&secret));
                                    }
                                    "ERROR" => crate::warn!("Discord RPC error: {}", payload["data"]),
                                    _ => {}
                                }
                            }
                            2 => break 'conn,
                            3 => {
                                let _ = write_frame(&mut pipe, 4, &payload);
                            }
                            _ => {}
                        }
                    }
                }
                crate::warn!("Discord RPC connection lost, reconnecting");
            }
        })
        .ok();
}

struct RpcState {
    presence: Presence,
    launcher_start: i64,
    start: i64,
    /// (party id, size, max, join secret)
    party: Option<(String, i64, i64, String)>,
}

impl RpcState {
    fn apply(&mut self, c: Cmd) {
        match c {
            Cmd::Set(p) => {
                if p == Presence::Start {
                    self.launcher_start = now();
                }
                if p != Presence::Closed && p != self.presence {
                    self.party = None;
                }
                self.presence = p;
            }
            Cmd::Party { id, size, max, secret } => self.party = Some((id, size, max, secret)),
            Cmd::ResetTime => self.start = now(),
            Cmd::Stop => {}
        }
    }

    fn activity(&self) -> Value {
        let find_us = json!({"label": "Find Us", "url": "https://pfcard.link/ProjectParadise2"});
        let uid = crate::registry::user_id();
        let t = crate::winutil::local_time();
        let default_party = format!("{uid}{:02}-{:02}-{:04}-{:02}-{:02}-{:02}", t.day, t.month, t.year, t.hour, t.minute, t.second);
        let mut a = match self.presence {
            Presence::Start => json!({
                "details": "Launcher Started",
                "timestamps": {"start": self.launcher_start},
                "assets": {"large_image": "paradise2", "large_text": "Welcome to Project Paradise 2!", "small_image": "moderate"},
                "buttons": [find_us, {"label": "Website", "url": "https://project-paradise2.de"}],
            }),
            Presence::Online => json!({
                "details": "Test Drive Unlimited 2",
                "state": "Playing TDU2 Online",
                "timestamps": {"start": self.start},
                "assets": {"large_image": "tdu2", "large_text": "Enjoying the game online", "small_image": "open"},
                "buttons": [find_us],
                "party": {"id": default_party, "size": [1, 1], "privacy": 1},
            }),
            Presence::Offline => json!({
                "details": "Test Drive Unlimited 2",
                "state": "Playing TDU2 Offline",
                "timestamps": {"start": self.start},
                "assets": {"large_image": "tdu2", "large_text": "Enjoying the game offline", "small_image": "blocked"},
                "buttons": [find_us],
                "party": {"id": default_party, "size": [1, 1], "privacy": 0},
            }),
            Presence::Tdu1 => json!({
                "details": "Test Drive Unlimited",
                "state": "Playing TDU1",
                "timestamps": {"start": self.start},
                "assets": {"large_image": "tdu", "large_text": "Enjoying the game online", "small_image": "open"},
                "buttons": [find_us],
            }),
            Presence::Closed => json!({
                "details": "Back to Launcher",
                "timestamps": {"start": self.launcher_start, "end": now()},
                "assets": {"large_image": "paradise2", "large_text": "Stopped Playing", "small_image": "blocked"},
                "buttons": [find_us],
            }),
        };
        if let (Some((id, size, max, secret)), Some(obj)) = (&self.party, a.as_object_mut()) {
            if obj.contains_key("party") {
                // Discord does not allow buttons together with join secrets.
                obj.remove("buttons");
                obj.insert("party".into(), json!({"id": id, "size": [size, max], "privacy": 1}));
                obj.insert("secrets".into(), json!({"join": secret}));
            }
        }
        a
    }
}

fn nonce() -> String {
    format!("{:x}", fastrand::u64(..))
}

fn activity_cmd(activity: Option<Value>) -> Value {
    json!({
        "cmd": "SET_ACTIVITY",
        "args": {"pid": std::process::id(), "activity": activity},
        "nonce": nonce(),
    })
}

fn connect() -> Option<File> {
    (0..10).find_map(|i| OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok())
}

fn write_frame(f: &mut File, op: u32, payload: &Value) -> std::io::Result<()> {
    let data = payload.to_string();
    let mut buf = Vec::with_capacity(8 + data.len());
    buf.extend_from_slice(&op.to_le_bytes());
    buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
    buf.extend_from_slice(data.as_bytes());
    f.write_all(&buf)?;
    f.flush()
}

fn read_frame(f: &mut File) -> std::io::Result<(u32, Value)> {
    let mut head = [0u8; 8];
    f.read_exact(&mut head)?;
    let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    let mut body = vec![0u8; len.min(1 << 20)];
    f.read_exact(&mut body)?;
    Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// Bytes waiting in the pipe (None = pipe broken).
fn available(f: &File) -> Option<u32> {
    let mut avail = 0u32;
    let ok = unsafe {
        windows_sys::Win32::System::Pipes::PeekNamedPipe(
            f.as_raw_handle() as _,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut avail,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(avail)
}

fn on_ready(payload: &Value) {
    let user = &payload["data"]["user"];
    let name = user["username"].as_str().unwrap_or("").to_string();
    let id = user["id"].as_str().unwrap_or("").to_string();
    let url = match user["avatar"].as_str() {
        Some(hash) if !hash.is_empty() => format!("https://cdn.discordapp.com/avatars/{id}/{hash}.png?size=64"),
        _ => {
            let idx = id.parse::<u64>().map(|v| (v >> 22) % 6).unwrap_or(0);
            format!("https://cdn.discordapp.com/embed/avatars/{idx}.png")
        }
    };
    state::status().discord_name = name;
    std::thread::spawn(move || {
        if let Ok(bytes) = crate::net::get_bytes(&url, 10) {
            if let Some(img) = state::decode_image(&bytes, 64) {
                let mut s = state::status();
                s.discord_avatar = Some(img);
                s.discord_avatar_rev += 1;
            }
        }
        state::repaint();
    });
    state::repaint();
}

/// Another player clicked "Join" on our presence.
fn on_join(secret: &str) {
    let d: Vec<&str> = secret.split('|').collect();
    if d.len() < 5 {
        return;
    }
    let (Ok(lobby), Ok(cur), Ok(max), Ok(user)) = (d[0].parse::<i64>(), d[1].parse::<i64>(), d[2].parse::<i64>(), d[3].parse::<i64>()) else {
        return;
    };
    let me = crate::registry::user_id();
    if cur + 1 < max {
        let data = format!("{me}|{lobby}");
        let url = format!("{}/Requests/playerjoinrequest.php?data={}", crate::constants::CDN, crate::net::escape_data(&data));
        let _ = crate::net::get_string(&url, 10);
        send(Cmd::Party { id: d[4].to_string(), size: cur, max, secret: secret.to_string() });
        crate::info!("Try Join player: {user} via Discordrpc: {me} to LobbyId: {lobby} Playercount: {cur}/{max}");
    }
}

/// `UpdateParty` – fetch our lobby from the server and expose it as a joinable party.
pub fn update_party(player_id: i64) {
    let url = format!("{}/Requests/getmyLobby.php?user={player_id}", crate::constants::CDN);
    let Ok(lobby) = crate::net::get_string(&url, 10) else { return };
    let d: Vec<&str> = lobby.split('|').collect();
    if d.len() >= 3 && !d[0].is_empty() && !d[1].is_empty() && !d[2].is_empty() {
        let (Ok(size), Ok(max)) = (d[1].trim().parse::<i64>(), d[2].trim().parse::<i64>()) else { return };
        let secret = format!("{lobby}|{}|{}", crate::registry::user_id(), d[0]);
        send(Cmd::Party { id: d[0].to_string(), size, max, secret });
    }
}
