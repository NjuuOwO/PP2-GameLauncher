//! System information for the Info page (replaces the HardwareInformation NuGet package,
//! port of `Views/InfoView.xaml.cs`). Gathered once, in the background, via WMI.

use crate::net::format_bytes;
use crate::registry::{redist_installed, Redist};
use crate::state::{self, lock};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use wmi::{COMLibrary, Variant, WMIConnection};

#[derive(Clone, Default)]
pub struct HwInfo {
    pub os: String,
    pub cpu: String,
    pub ram: String,
    pub ram_sticks: Vec<String>,
    pub gpu: String,
    pub gpu_lines: Vec<String>,
    pub displays: String,
    pub display_count: usize,
    pub vc: String,
    pub vc_short: String,
    // Structured values for the Information page cards.
    pub cpu_name: String,
    pub cpu_cores: String,
    pub cpu_threads: String,
    pub cpu_mhz: String,
    pub ram_total: String,
    pub ram_count: usize,
    /// (name, VRAM, driver version)
    pub gpus: Vec<(String, String, String)>,
    pub monitors: Vec<String>,
    /// (year, x64, installed)
    pub vc_list: Vec<(&'static str, bool, bool)>,
    /// DirectX 9.0c End-User Runtime (32-bit D3DX9 libraries) installed.
    pub directx9: bool,
}

/// The newest 32-bit D3DX9 library of the DirectX 9.0c End-User Runtime (June 2010). Windows
/// itself ships only `d3d9.dll`; the D3DX9 helper libraries TDU2 uses come with the runtime.
pub const D3DX9_FILE: &str = "d3dx9_43.dll";

/// Whether the 32-bit DirectX 9.0c runtime is installed: `SysWOW64` on 64-bit Windows,
/// `System32` on 32-bit Windows.
pub fn directx9_installed() -> bool {
    let win = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
    let wow = win.join("SysWOW64");
    let dir = if wow.is_dir() { wow } else { win.join("System32") };
    dir.join(D3DX9_FILE).is_file()
}

pub static INFO: LazyLock<Mutex<Option<HwInfo>>> = LazyLock::new(|| Mutex::new(None));
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn ensure_loaded() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let mut info = gather();
        if demo() {
            info.os = "Microsoft Windows 11 Pro 10.0.26100 (64-bit)".into();
            info.cpu = "AMD Ryzen 7 5800X 8-Core Processor".into();
            info.ram = "32 GB".into();
            info.gpu = "NVIDIA GeForce RTX 3070 (8 GB)".into();
            info.displays = "1 x 2560 x 1440 @ 144 Hz".into();
            info.cpu_name = "AMD Ryzen 7 5800X 8-Core Processor".into();
            (info.cpu_cores, info.cpu_threads, info.cpu_mhz) = ("8".into(), "16".into(), "3801".into());
            (info.ram_total, info.ram_count) = ("32 GB".into(), 2);
            info.gpus = vec![("NVIDIA GeForce RTX 3070".into(), "8 GB".into(), "32.0.15.6094".into())];
            info.monitors = vec!["Generic PnP Monitor".into()];
        }
        *lock(&INFO) = Some(info);
        state::repaint();
    });
}

fn vs(v: Option<&Variant>) -> String {
    match v {
        Some(Variant::String(s)) => s.trim().to_string(),
        Some(Variant::UI1(n)) => n.to_string(),
        Some(Variant::UI2(n)) => n.to_string(),
        Some(Variant::UI4(n)) => n.to_string(),
        Some(Variant::UI8(n)) => n.to_string(),
        Some(Variant::I1(n)) => n.to_string(),
        Some(Variant::I2(n)) => n.to_string(),
        Some(Variant::I4(n)) => n.to_string(),
        Some(Variant::I8(n)) => n.to_string(),
        Some(Variant::Bool(b)) => b.to_string(),
        Some(Variant::R4(n)) => n.to_string(),
        Some(Variant::R8(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn vu64(v: Option<&Variant>) -> u64 {
    vs(v).parse().unwrap_or(0)
}

type Row = HashMap<String, Variant>;

fn query(wmi: &WMIConnection, q: &str) -> Vec<Row> {
    wmi.raw_query::<Row>(q).unwrap_or_default()
}

/// "20240115000000.000000-000" -> "15.01.2024"
fn wmi_date(s: &str) -> String {
    if s.len() >= 8 {
        format!("{}.{}.{}", &s[6..8], &s[4..6], &s[0..4])
    } else {
        s.to_string()
    }
}

/// Real VRAM from the display class registry (AdapterRAM is a 32-bit value and caps at 4 GB).
fn vram_from_registry(name: &str) -> Option<u64> {
    use winreg::enums::*;
    let class = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}")
        .ok()?;
    for sub in class.enum_keys().flatten() {
        let Ok(k) = class.open_subkey(&sub) else { continue };
        let desc: String = k.get_value("DriverDesc").unwrap_or_default();
        if desc.trim() == name.trim() {
            if let Ok(raw) = k.get_raw_value("HardwareInformation.qwMemorySize") {
                if raw.bytes.len() >= 8 {
                    return Some(u64::from_le_bytes(raw.bytes[..8].try_into().ok()?));
                }
            }
            if let Ok(v) = k.get_value::<u32, _>("HardwareInformation.MemorySize") {
                return Some(v as u64);
            }
        }
    }
    None
}

fn yes(b: bool) -> &'static str {
    if b {
        "Installed"
    } else {
        "Not-Installed"
    }
}

fn gather() -> HwInfo {
    let mut info = HwInfo::default();
    let vc = [
        ("VC2005* (x86)", Redist::Vc2005x86),
        ("VC2008  (x86)", Redist::Vc2008x86),
        ("VC2010  (x86)", Redist::Vc2010x86),
        ("VC2012  (x86)", Redist::Vc2012x86),
        ("VC2013  (x86)", Redist::Vc2013x86),
        ("VC2005  (x64)", Redist::Vc2005x64),
        ("VC2008  (x64)", Redist::Vc2008x64),
        ("VC2010  (x64)", Redist::Vc2010x64),
        ("VC2012  (x64)", Redist::Vc2012x64),
        ("VC2013  (x64)", Redist::Vc2013x64),
    ];
    let mut states: Vec<bool> = vc.iter().map(|(_, r)| redist_installed(*r)).collect();
    info.directx9 = directx9_installed();
    // Debug builds only: pretend DirectX and the x86 2005 runtime are missing (UI screenshots).
    if cfg!(debug_assertions) && std::env::var_os("PP2_MISSING").is_some() {
        info.directx9 = false;
        states[0] = false;
    }
    for (i, ok) in states.iter().enumerate() {
        info.vc_list.push((["2005", "2008", "2010", "2012", "2013"][i % 5], i >= 5, *ok));
    }
    info.vc = vc.iter().zip(&states).map(|((n, _), s)| format!("{n}: {}\n", yes(*s))).collect();
    info.vc_short = format!(
        "\nSoftware:\n -VC2005x86:{}, VC2005x64:{}\n -VC2008x86:{}, VC2008x64:{}\n -DirectX 9.0c ({D3DX9_FILE}):{}\n",
        states[0], states[5], states[1], states[6], info.directx9
    );

    let Ok(com) = COMLibrary::new() else { return info };
    let Ok(wmi) = WMIConnection::new(com) else { return info };

    if let Some(os) = query(&wmi, "SELECT Caption, Version, OSArchitecture FROM Win32_OperatingSystem").first() {
        info.os = format!("{} {} ({})", vs(os.get("Caption")), vs(os.get("Version")), vs(os.get("OSArchitecture")));
    }
    if let Some(cpu) = query(
        &wmi,
        "SELECT Name, SocketDesignation, NumberOfCores, NumberOfLogicalProcessors, MaxClockSpeed FROM Win32_Processor",
    )
    .first()
    {
        info.cpu_name = vs(cpu.get("Name"));
        info.cpu_cores = vs(cpu.get("NumberOfCores"));
        info.cpu_threads = vs(cpu.get("NumberOfLogicalProcessors"));
        info.cpu_mhz = vs(cpu.get("MaxClockSpeed"));
        info.cpu = format!(
            "{} {}\n- Logical Cores: {}\n- Physical Cores: {}\n- Speed: {} MHz",
            vs(cpu.get("Name")),
            vs(cpu.get("SocketDesignation")),
            vs(cpu.get("NumberOfLogicalProcessors")),
            vs(cpu.get("NumberOfCores")),
            vs(cpu.get("MaxClockSpeed"))
        );
    }
    let sticks = query(&wmi, "SELECT Capacity, Manufacturer, PartNumber, Speed, DeviceLocator FROM Win32_PhysicalMemory");
    let mut total = 0u64;
    for s in &sticks {
        let cap = vu64(s.get("Capacity"));
        total += cap;
        info.ram_sticks.push(format!(
            "- {} | {} | {} | {} MHz | {}",
            vs(s.get("Manufacturer")),
            vs(s.get("PartNumber")),
            format_bytes(cap as i64),
            vs(s.get("Speed")),
            vs(s.get("DeviceLocator"))
        ));
    }
    info.ram = format!("{} in {} Sticks", format_bytes(total as i64), sticks.len());
    info.ram_total = format_bytes(total as i64);
    info.ram_count = sticks.len();

    let gpus = query(&wmi, "SELECT Name, AdapterRAM, DriverVersion, DriverDate, VideoProcessor FROM Win32_VideoController");
    let mut gpu_text = Vec::new();
    for g in &gpus {
        let name = vs(g.get("Name"));
        let vram = vram_from_registry(&name).unwrap_or_else(|| vu64(g.get("AdapterRAM")));
        let vram = format_bytes(vram as i64);
        let kind = vs(g.get("VideoProcessor"));
        let (drv, date) = (vs(g.get("DriverVersion")), wmi_date(&vs(g.get("DriverDate"))));
        gpu_text.push(format!("{name} VRAM: {vram} - {kind}\n - DriverVersion: {drv}, DriverDate: {date}"));
        info.gpus.push((name.clone(), vram.clone(), drv.clone()));
        info.gpu_lines.push(format!("- Name: {name} Device: {kind}"));
        info.gpu_lines.push(format!("  - VRAM: {vram}"));
        info.gpu_lines.push(format!("  - Driverversion: {drv}"));
        info.gpu_lines.push(format!("  - Driverdate: {date}"));
    }
    info.gpu = gpu_text.join("\n\n");

    let mons = query(&wmi, "SELECT MonitorManufacturer, Name FROM Win32_DesktopMonitor");
    info.display_count = mons.len();
    info.monitors = mons.iter().map(|m| vs(m.get("Name"))).filter(|n| !n.is_empty()).collect();
    info.displays = mons
        .iter()
        .map(|m| format!("- {} | {}", vs(m.get("MonitorManufacturer")), vs(m.get("Name"))))
        .collect::<Vec<_>>()
        .join("\n");
    info
}

fn nat_text(mask_ip: bool) -> String {
    let r = lock(&crate::nat::RESULT).clone();
    let used = |b: bool| if b { "Used" } else { "Not-Used" };
    let mut first = r.after_upnp.describe();
    if mask_ip {
        let re = regex::Regex::new(r"(\d+)\.(\d+)\.(\d+)\.(\d+)").expect("regex");
        first = re.replace_all(&first, "$1.$2.XXX.XXX").to_string();
    }
    format!(
        "{first}\n{}\nForwarding: {} \nType: {:?}\n{} Port: {}",
        r.after_upnp.describe_internal(),
        used(r.upnp_available),
        r.forwarding,
        r.upnp_status,
        r.upnp_port
    )
}

/// Debug builds only: neutral sample hardware and network data for public screenshots.
fn demo() -> bool {
    cfg!(debug_assertions) && std::env::var_os("PP2_DEMO").is_some()
}

/// Discord-ready support report (`CopytoClipboard`).
pub fn clipboard_report() -> String {
    let info = lock(&INFO).clone().unwrap_or_default();
    let mut s = String::from("```\n");
    s += &format!("OS: {}\nPlatform: Windows\n\n", info.os);
    s += &format!("CPU: {}\n\nGPUs:\n", info.cpu);
    for l in &info.gpu_lines {
        s += &format!("{l}\n");
    }
    s += "\nSystem Memory:\n";
    for l in &info.ram_sticks {
        s += &format!("{l}\n");
    }
    s += &format!("\nTotal: {}\n\nDisplays: {}\n", info.ram, info.display_count);
    s += &format!("{}\n\nNetwork:\n{}\n{}\n", info.displays, nat_text(true), info.vc_short);
    s += "Launcher Gameprofile:\n";
    let used = |b: bool| if b { "Used" } else { "Not-Used" };
    let profiles = state::profiles().clone();
    let n = profiles.len();
    for (i, p) in profiles.iter().enumerate() {
        s += &format!("\nGame Profile ({}|{n}) TDU-Build: {}\n", i + 1, crate::profile::gametype_name(p.Gametype));
        s += &format!("Profile: {} type: {} isSteam: {}\n", p.Profilename, crate::profile::build_name(p.Build), p.SteamBuild);
        s += &format!("GamePath: {}\n", p.Gamepath);
        s += &format!("Version: {} | FileVersion: {}\n", p.Version, p.FileVersion);
        s += &format!("Exe: {} | Debug: {}\n", p.Executable, p.IsDebug);
        s += &format!("Prio+: {} | Ram+: {}\n", used(p.HighPrio), used(p.LAAEnabled));
        s += &format!("Cores+: {} | Online: {}\n", used(p.UseMoreCores), used(p.OnlineMode));
        s += &format!("Damage: {} | Dirt: {}\n", used(p.VehicleDamage), used(p.VehicleDirt));
        s += &format!("RunParams: {}\nGamemods({}):\n", p.Arguments, p.Usermods.len());
        for m in &p.Usermods {
            s += &format!("-Mod: {}|{} Installed: {}\n", m.Name, m.Version, m.Installed);
        }
    }
    s += "\n```\n";
    s
}
