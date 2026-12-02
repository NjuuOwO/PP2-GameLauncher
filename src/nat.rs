//! NAT detection, UPnP / NAT-PMP port forwarding and the server UDP reachability test
//! (port of `Core/NatCheck.cs`). Independent steps run concurrently instead of one after another.

use crate::constants::SERVER;
use crate::state::{self, lock};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

pub const TEST_PORT: u16 = 8889;
const LEASE_SECS: u32 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NatStatus {
    Open,
    Moderate,
    Strict,
    Blocked,
    Cgnat,
    DsLite,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forwarding {
    None,
    Upnp,
    Natpmp,
}

#[derive(Clone, Debug)]
pub struct NatResult {
    pub status: NatStatus,
    pub public_ip: Option<IpAddr>,
    pub port: u16,
    pub external_reachable: bool,
    pub internal_reachable: bool,
}

impl NatResult {
    /// `NatResult.ToString()`
    pub fn describe(&self) -> String {
        let reach = if self.external_reachable { "The server is reachable." } else { "The server is not reachable" };
        let ip = self.public_ip.map(|i| i.to_string()).unwrap_or_default();
        format!("{:?} ({}:{})\nServer -> {}", self.shown_status(), ip, self.port, reach)
    }

    /// `NatResult.InternToString()`
    pub fn describe_internal(&self) -> String {
        if self.internal_reachable {
            "Player -> The player is reachable".into()
        } else {
            "Player -> The player is not reachable".into()
        }
    }

    pub fn shown_status(&self) -> NatStatus {
        if self.internal_reachable {
            self.status
        } else {
            NatStatus::Blocked
        }
    }
}

#[derive(Clone, Debug)]
pub struct NatTestResult {
    pub after_upnp: NatResult,
    pub upnp_available: bool,
    pub upnp_port: u16,
    pub upnp_status: String,
    pub forwarding: Forwarding,
    pub internal_reachable: bool,
    pub done: bool,
}

pub static RESULT: LazyLock<Mutex<NatTestResult>> = LazyLock::new(|| {
    Mutex::new(NatTestResult {
        after_upnp: NatResult {
            status: NatStatus::Unknown,
            public_ip: None,
            port: TEST_PORT,
            external_reachable: false,
            internal_reachable: false,
        },
        upnp_available: false,
        upnp_port: 0,
        upnp_status: "Not checked".into(),
        forwarding: Forwarding::None,
        internal_reachable: false,
        done: false,
    })
});

/// Full network test. Sets the NAT type in the registry and enables the play button.
pub fn run_test() {
    // 1) port mapping and 2) public IP / STUN classification are independent → run in parallel.
    let upnp_enabled = crate::db::get(|d| d.Usersettings.UpnpWorker) && !crate::args::get().skip_upnp;
    let mapping = std::thread::spawn(move || {
        if upnp_enabled {
            map_port()
        } else {
            (Forwarding::None, false, 0, "UPnP/NAT-PMP skipped by user".to_string())
        }
    });
    let detect = std::thread::spawn(|| detect(TEST_PORT));
    let (fwd, ok, port, msg) = mapping.join().unwrap_or((Forwarding::None, false, 0, "error".into()));
    let mut nat = detect.join().unwrap_or(NatResult {
        status: NatStatus::Unknown,
        public_ip: None,
        port: TEST_PORT,
        external_reachable: false,
        internal_reachable: false,
    });
    {
        let mut r = lock(&RESULT);
        r.forwarding = fwd;
        r.upnp_available = ok;
        r.upnp_port = port;
        r.upnp_status = msg;
    }

    // 3) Listen for the server's UDP probe while asking the server to send it.
    let listener = UdpSocket::bind(("0.0.0.0", TEST_PORT));
    let ip_for_check = nat.public_ip;
    let checker = std::thread::spawn(move || check_external_reachability(ip_for_check, TEST_PORT));
    let mut internal = false;
    match listener {
        Ok(sock) => {
            crate::info!("Listening on {:?}", sock.local_addr());
            let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
            let mut buf = [0u8; 1500];
            let mut state_msg = "No response from the server. Your connection may be blocked.".to_string();
            match sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    let msg = String::from_utf8_lossy(&buf[..n]).to_string();
                    crate::info!("Received UDP message: {msg} from {from}");
                    let steam = crate::db::get(|d| d.Usersettings.IsSteambuild);
                    if msg == "NAT_TEST" {
                        state_msg = format!("NAT test packet received successfully: {msg}");
                        internal = true;
                        state::status().nat_type = "FullCone".into();
                        crate::registry::update_key("NetworkNatType", "FullCone", steam);
                    } else {
                        state_msg = format!("Unexpected response from server: {msg}");
                        nat.status = NatStatus::Blocked;
                        crate::registry::update_key("NetworkNatType", "Strict:Blocked", steam);
                    }
                    let _ = sock.send_to(format!("ECHO:{msg}").as_bytes(), from);
                    state_msg += &format!(", sent confirmation back to server (ECHO:{msg})");
                }
                Err(_) => crate::info!("NAT test listener timed out after 5 seconds."),
            }
            crate::info!("{state_msg}");
        }
        Err(e) => crate::error!("Error in NAT test listener: {e}"),
    }
    nat.external_reachable = checker.join().unwrap_or(false);
    nat.internal_reachable = internal;
    {
        let mut r = lock(&RESULT);
        r.internal_reachable = internal;
        r.after_upnp = nat;
        r.done = true;
    }
}

/// Where the current mapping lives, so it can be removed without searching again.
enum Mapped {
    None,
    Upnp(igd_next::Gateway),
    Natpmp(Ipv4Addr),
}

static MAPPED: Mutex<Mapped> = Mutex::new(Mapped::None);

/// Removes the port mapping again (on exit / when UPnP is switched off).
pub fn remove_mapping() {
    let m = std::mem::replace(&mut *lock(&MAPPED), Mapped::None);
    match m {
        Mapped::Upnp(gw) => match gw.remove_port(igd_next::PortMappingProtocol::UDP, TEST_PORT) {
            Ok(_) => crate::info!("Port {TEST_PORT} unmapped successfully."),
            Err(e) => crate::error!("Error while cleaning up port mapping: {e}"),
        },
        Mapped::Natpmp(gw) => match natpmp_map(gw, 0) {
            Ok(()) => crate::info!("Port {TEST_PORT} unmapped successfully (NAT-PMP)."),
            Err(e) => crate::error!("Error while cleaning up NAT-PMP mapping: {e}"),
        },
        Mapped::None => {}
    }
    lock(&RESULT).forwarding = Forwarding::None;
}

fn local_ipv4_towards(target: IpAddr) -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect(SocketAddr::new(target, 9)).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v4) => Some(v4),
        _ => None,
    }
}

/// UPnP discovery through one gateway: unicast M-SEARCH to the gateway, then multicast from
/// the adapter that reaches it (a VPN adapter may own the system-wide default route).
fn upnp_via(gw: Ipv4Addr) -> Result<(igd_next::Gateway, Ipv4Addr), String> {
    let local = local_ipv4_towards(IpAddr::V4(gw)).ok_or("no local address")?;
    let bind = SocketAddr::new(IpAddr::V4(local), 0);
    let targets = [SocketAddr::new(IpAddr::V4(gw), 1900), "239.255.255.250:1900".parse().expect("addr")];
    let mut last = String::from("not found");
    for t in targets {
        let opts = igd_next::SearchOptions { bind_addr: bind, broadcast_address: t, timeout: Some(Duration::from_secs(3)) };
        match igd_next::search_gateway(opts) {
            Ok(g) => return Ok((g, local)),
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

fn map_port() -> (Forwarding, bool, u16, String) {
    let gateways = crate::winutil::default_gateways();
    crate::info!("Default gateways: {gateways:?}");
    // Try all gateways at once, first success wins.
    let (tx, rx) = std::sync::mpsc::channel();
    for gw in gateways.iter().copied() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let res = upnp_via(gw).and_then(|(g, local)| {
                g.add_port(igd_next::PortMappingProtocol::UDP, TEST_PORT, SocketAddr::new(IpAddr::V4(local), TEST_PORT), LEASE_SECS, "TDU2")
                    .map(|_| g)
                    .map_err(|e| e.to_string())
            });
            let _ = tx.send((gw, res));
        });
    }
    drop(tx);
    let mut errors = Vec::new();
    for (gw, res) in rx {
        match res {
            Ok(g) => {
                *lock(&MAPPED) = Mapped::Upnp(g);
                let msg = format!("Port {TEST_PORT} successfully mapped via UPnP");
                crate::info!("{msg} (gateway {gw})");
                return (Forwarding::Upnp, true, TEST_PORT, msg);
            }
            Err(e) => errors.push(format!("{gw}: {e}")),
        }
    }
    for gw in &gateways {
        match natpmp_map(*gw, LEASE_SECS) {
            Ok(()) => {
                *lock(&MAPPED) = Mapped::Natpmp(*gw);
                let msg = format!("Port {TEST_PORT} successfully mapped via NAT-PMP");
                crate::info!("{msg} (gateway {gw})");
                return (Forwarding::Natpmp, true, TEST_PORT, msg);
            }
            Err(e) => errors.push(format!("NAT-PMP {gw}: {e}")),
        }
    }
    let msg = "Port mapping failed (UPnP + NAT-PMP)
Device does not support it or access was denied".to_string();
    crate::error!("{msg} : {}", errors.join(" / "));
    (Forwarding::None, false, 0, msg)
}

/// RFC 6886 NAT-PMP UDP mapping request (lifetime 0 = delete).
fn natpmp_map(gw: Ipv4Addr, lifetime: u32) -> Result<(), String> {
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_millis(500))).ok();
    let mut req = [0u8; 12];
    req[1] = 1; // op: map UDP
    req[4..6].copy_from_slice(&TEST_PORT.to_be_bytes());
    req[6..8].copy_from_slice(&(if lifetime == 0 { 0 } else { TEST_PORT }).to_be_bytes());
    req[8..12].copy_from_slice(&lifetime.to_be_bytes());
    for _ in 0..2 {
        sock.send_to(&req, (gw, 5351)).map_err(|e| e.to_string())?;
        let mut buf = [0u8; 16];
        if let Ok((n, _)) = sock.recv_from(&mut buf) {
            if n >= 16 && buf[1] == 129 {
                let code = u16::from_be_bytes([buf[2], buf[3]]);
                return if code == 0 { Ok(()) } else { Err(format!("NAT-PMP result code {code}")) };
            }
        }
    }
    Err("no response".into())
}

// ---------------------------------------------------------------- STUN (RFC 5389 binding)

const MAGIC: u32 = 0x2112_A442;

fn stun_request(sock: &UdpSocket, server: SocketAddr, change_ip_port: bool) -> Option<SocketAddr> {
    let txid: [u8; 12] = std::array::from_fn(|_| fastrand::u8(..));
    let mut msg = Vec::with_capacity(28);
    msg.extend_from_slice(&0x0001u16.to_be_bytes());
    msg.extend_from_slice(&(if change_ip_port { 8u16 } else { 0 }).to_be_bytes());
    msg.extend_from_slice(&MAGIC.to_be_bytes());
    msg.extend_from_slice(&txid);
    if change_ip_port {
        msg.extend_from_slice(&0x0003u16.to_be_bytes());
        msg.extend_from_slice(&4u16.to_be_bytes());
        msg.extend_from_slice(&6u32.to_be_bytes());
    }
    let mut buf = [0u8; 1024];
    for _ in 0..2 {
        if sock.send_to(&msg, server).is_err() {
            return None;
        }
        while let Ok((n, from)) = sock.recv_from(&mut buf) {
            if n < 20 || buf[8..20] != txid || u16::from_be_bytes([buf[0], buf[1]]) != 0x0101 {
                continue;
            }
            // A CHANGE-REQUEST only proves anything if the answer really came from another address
            // (most public servers, e.g. Google, ignore the attribute and answer from the same one).
            if change_ip_port && from == server {
                return None;
            }
            return parse_mapped(&buf[20..n]);
        }
    }
    None
}

fn parse_mapped(mut attrs: &[u8]) -> Option<SocketAddr> {
    let mut plain = None;
    while attrs.len() >= 4 {
        let ty = u16::from_be_bytes([attrs[0], attrs[1]]);
        let len = u16::from_be_bytes([attrs[2], attrs[3]]) as usize;
        if attrs.len() < 4 + len {
            break;
        }
        let v = &attrs[4..4 + len];
        if (ty == 0x0020 || ty == 0x0001) && len >= 8 && v[1] == 0x01 {
            let mut port = u16::from_be_bytes([v[2], v[3]]);
            let mut ip = [v[4], v[5], v[6], v[7]];
            if ty == 0x0020 {
                port ^= (MAGIC >> 16) as u16;
                for (b, m) in ip.iter_mut().zip(MAGIC.to_be_bytes()) {
                    *b ^= m;
                }
                return Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port));
            }
            plain = Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port));
        }
        attrs = &attrs[4 + ((len + 3) & !3)..];
    }
    plain
}

fn resolve(host: &str) -> Option<SocketAddr> {
    host.to_socket_addrs().ok()?.find(|a| a.is_ipv4())
}

fn has_global_ipv6() -> bool {
    let Ok(s) = UdpSocket::bind("[::]:0") else { return false };
    if s.connect(SocketAddr::new(IpAddr::V6(Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888)), 53)).is_err() {
        return false;
    }
    match s.local_addr().map(|a| a.ip()) {
        Ok(IpAddr::V6(v6)) => !v6.is_loopback() && (v6.segments()[0] & 0xffc0) != 0xfe80,
        _ => false,
    }
}

pub fn is_cgnat(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v) if v.octets()[0] == 100 && (64..=127).contains(&v.octets()[1]))
}

pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let b = v.octets();
            b[0] == 10 || (b[0] == 172 && (16..=31).contains(&b[1])) || (b[0] == 192 && b[1] == 168)
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80 || v.is_loopback()
        }
    }
}

fn detect(port: u16) -> NatResult {
    let mut result = NatResult {
        status: NatStatus::Unknown,
        public_ip: None,
        port,
        external_reachable: false,
        internal_reachable: false,
    };
    let ipify = std::thread::spawn(|| crate::net::get_string("https://api.ipify.org", 8).ok().and_then(|s| s.trim().parse::<IpAddr>().ok()));
    let ipv6 = std::thread::spawn(has_global_ipv6);

    let sock = match UdpSocket::bind("0.0.0.0:0") {
        Ok(s) => s,
        Err(_) => return result,
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(900)));
    let primary = resolve("stun1.l.google.com:3478").or_else(|| resolve("stun1.l.google.com:19302"));
    let secondary = resolve("stun2.l.google.com:19302");
    let mapped = primary.and_then(|s| stun_request(&sock, s, false));
    let public_ip = ipify.join().ok().flatten();
    let has_v6 = ipv6.join().unwrap_or(false);

    result.public_ip = mapped.map(|m| m.ip()).or(public_ip);
    let Some(mapped) = mapped else {
        result.status = NatStatus::Blocked;
        return result;
    };
    if let Some(pub_ip) = public_ip {
        if is_cgnat(pub_ip) {
            result.status = if has_v6 { NatStatus::DsLite } else { NatStatus::Cgnat };
            return result;
        }
        if is_private(pub_ip) {
            result.status = if has_v6 { NatStatus::DsLite } else { NatStatus::Strict };
            return result;
        }
    }
    // Classic RFC 3489 style classification with the information public STUN servers give us.
    let local_ip = primary.and_then(|p| local_ipv4_towards(p.ip()));
    let changed_reply = primary.and_then(|s| stun_request(&sock, s, true)).is_some();
    let nat_type = if local_ip.map(IpAddr::V4) == Some(mapped.ip()) {
        if changed_reply { "OpenInternet" } else { "SymmetricUDPFirewall" }
    } else if changed_reply {
        "FullCone"
    } else {
        let second = secondary.and_then(|s| stun_request(&sock, s, false));
        match second {
            Some(m2) if m2 != mapped => "Symmetric",
            _ => "Restricted",
        }
    };
    crate::info!(
        "Public IP from STUN: {}, Public IP from ipify: {:?}, NAT Type: {nat_type}, Has IPv6: {has_v6}",
        mapped.ip(),
        public_ip
    );
    result.status = match nat_type {
        "OpenInternet" | "FullCone" => NatStatus::Open,
        "SymmetricUDPFirewall" => NatStatus::Strict,
        "PortRestricted" => NatStatus::Blocked,
        _ => NatStatus::Moderate,
    };
    result
}

fn check_external_reachability(ip: Option<IpAddr>, port: u16) -> bool {
    let Some(ip) = ip else { return false };
    let url = format!("http://{SERVER}:9024/conncheck/check?ip={ip}&port={port}");
    crate::net::get_string(&url, 10).map(|r| r.contains("OK")).unwrap_or(false)
}
