//! Thin wrappers around the Win32 APIs the launcher needs.

use std::ffi::c_void;
use std::net::Ipv4Addr;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[derive(Clone, Debug)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

pub fn local_time() -> LocalTime {
    let mut st = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st) };
    LocalTime {
        year: st.wYear,
        month: st.wMonth,
        day: st.wDay,
        hour: st.wHour,
        minute: st.wMinute,
        second: st.wSecond,
    }
}

/// Converts a file time to local wall-clock time (what zip archives store).
pub fn to_local(t: std::time::SystemTime) -> Option<LocalTime> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    // 100 ns intervals since 1601-01-01
    let since = t.duration_since(std::time::UNIX_EPOCH).ok()?;
    let ticks = since.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0 {
            return None;
        }
    }
    Some(LocalTime { year: local.wYear, month: local.wMonth, day: local.wDay, hour: local.wHour, minute: local.wMinute, second: local.wSecond })
}

/// Local wall-clock time back to a `SystemTime`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn from_local(lt: &LocalTime) -> Option<std::time::SystemTime> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    local.wYear = lt.year;
    local.wMonth = lt.month;
    local.wDay = lt.day;
    local.wHour = lt.hour;
    local.wMinute = lt.minute;
    local.wSecond = lt.second;
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut ft: FILETIME = unsafe { std::mem::zeroed() };
    unsafe {
        if TzSpecificLocalTimeToSystemTime(null(), &local, &mut utc) == 0 || SystemTimeToFileTime(&utc, &mut ft) == 0 {
            return None;
        }
    }
    let ticks = ((ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64).checked_sub(116_444_736_000_000_000)?;
    Some(std::time::UNIX_EPOCH + std::time::Duration::from_nanos(ticks * 100))
}

impl LocalTime {
    /// Seconds on a naive (time-zone free) scale, for comparing wall-clock times.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn naive_secs(&self) -> i64 {
        let (y, m, d) = (self.year as i64, self.month as i64, self.day as i64);
        // days from civil (Howard Hinnant)
        let y2 = if m <= 2 { y - 1 } else { y };
        let era = y2.div_euclid(400);
        let yoe = y2 - era * 400;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        days * 86_400 + self.hour as i64 * 3600 + self.minute as i64 * 60 + self.second as i64
    }

    /// "dd.MM.yyyy HH:mm:ss"
    pub fn display(&self) -> String {
        format!("{:02}.{:02}.{:04} {:02}:{:02}:{:02}", self.day, self.month, self.year, self.hour, self.minute, self.second)
    }
}

/// "HH:mm dd.MM.yyyy"
pub fn now_string() -> String {
    let t = local_time();
    format!("{:02}:{:02} {:02}.{:02}.{:04}", t.hour, t.minute, t.day, t.month, t.year)
}

/// e.g. "pl-PL"
pub fn user_locale() -> String {
    let mut buf = [0u16; 85];
    let n = unsafe { windows_sys::Win32::Globalization::GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if n > 0 {
        from_wide(&buf)
    } else {
        "en-US".into()
    }
}

/// Excludes the application directory from the DLL search path (same as the C# `App` ctor).
pub fn harden_dll_search() {
    use windows_sys::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS};
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) };
}

// ---------------------------------------------------------------- message boxes

pub enum Icon {
    Info,
    Warning,
    Error,
    Question,
}

fn msgbox(text: &str, title: &str, icon: Icon, yes_no: bool) -> bool {
    let icon_flag = match icon {
        Icon::Info => MB_ICONINFORMATION,
        Icon::Warning => MB_ICONWARNING,
        Icon::Error => MB_ICONERROR,
        Icon::Question => MB_ICONQUESTION,
    };
    let flags = icon_flag | MB_TOPMOST | MB_SETFOREGROUND | if yes_no { MB_YESNO } else { MB_OK };
    let r = unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), flags) };
    r == IDYES
}

/// Blocking message box.
pub fn message(text: &str, title: &str, icon: Icon) {
    msgbox(text, title, icon, false);
}

/// Non-blocking message box (shown from a helper thread so the UI keeps rendering).
pub fn message_async(text: impl Into<String>, title: impl Into<String>, icon: Icon) {
    let (text, title) = (text.into(), title.into());
    std::thread::spawn(move || message(&text, &title, icon));
}

/// Blocking Yes/No question.
pub fn ask(text: &str, title: &str) -> bool {
    msgbox(text, title, Icon::Question, true)
}

// ---------------------------------------------------------------- shell

pub fn shell_open(target: &str) {
    unsafe {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(target).as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

/// Starts a program through the shell (honours its manifest, e.g. elevation) with arguments.
pub fn shell_open_with_args(target: &str, args: &str) -> bool {
    let a = wide(args);
    let r = unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(target).as_ptr(), if args.is_empty() { null() } else { a.as_ptr() }, null(), SW_SHOWNORMAL) };
    r as isize > 32
}

pub fn open_folder(path: &Path) -> bool {
    if path.is_dir() {
        let p = path.to_string_lossy().replace('/', "\\");
        std::process::Command::new("explorer.exe").arg(p).spawn().is_ok()
    } else {
        false
    }
}

// ---------------------------------------------------------------- version resource

#[derive(Default, Debug, Clone)]
pub struct VersionInfo {
    pub product_version: String,
    pub file_version: String,
    pub internal_name: String,
    pub is_debug: bool,
}

/// Equivalent of `FileVersionInfo.GetVersionInfo`.
pub fn file_version(path: &str) -> Option<VersionInfo> {
    let wpath = wide(path);
    let size = unsafe { GetFileVersionInfoSizeW(wpath.as_ptr(), null_mut()) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(wpath.as_ptr(), 0, size, data.as_mut_ptr() as *mut c_void) } == 0 {
        return None;
    }
    let query = |sub: &str| -> Option<(*const c_void, u32)> {
        let mut ptr: *mut c_void = null_mut();
        let mut len: u32 = 0;
        let ok = unsafe { VerQueryValueW(data.as_ptr() as *const c_void, wide(sub).as_ptr(), &mut ptr, &mut len) };
        (ok != 0 && !ptr.is_null() && len > 0).then_some((ptr as *const c_void, len))
    };
    let mut info = VersionInfo::default();
    if let Some((p, _)) = query("\\") {
        let fixed = unsafe { &*(p as *const VS_FIXEDFILEINFO) };
        info.is_debug = fixed.dwFileFlags & fixed.dwFileFlagsMask & 0x1 != 0;
    }
    let mut codepages: Vec<String> = Vec::new();
    if let Some((p, len)) = query("\\VarFileInfo\\Translation") {
        let pairs = unsafe { std::slice::from_raw_parts(p as *const u16, (len / 2) as usize) };
        for c in pairs.chunks(2) {
            if c.len() == 2 {
                codepages.push(format!("{:04x}{:04x}", c[0], c[1]));
            }
        }
    }
    codepages.extend(["040904b0".into(), "040904e4".into(), "04090000".into()]);
    let string_value = |cp: &str, name: &str| -> Option<String> {
        query(&format!("\\StringFileInfo\\{cp}\\{name}")).map(|(p, len)| {
            let s = unsafe { std::slice::from_raw_parts(p as *const u16, len as usize) };
            from_wide(s)
        })
    };
    for cp in &codepages {
        if let Some(pv) = string_value(cp, "ProductVersion") {
            info.product_version = pv;
            info.file_version = string_value(cp, "FileVersion").unwrap_or_default();
            info.internal_name = string_value(cp, "InternalName").unwrap_or_default();
            break;
        }
    }
    Some(info)
}

// ---------------------------------------------------------------- named mutex

pub struct NamedMutex(HANDLE);
unsafe impl Send for NamedMutex {}
unsafe impl Sync for NamedMutex {}

impl Drop for NamedMutex {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Creates a named mutex; `None` if it already exists (another instance owns it).
pub fn create_mutex(name: &str) -> Option<NamedMutex> {
    let h = unsafe { CreateMutexW(null(), 0, wide(name).as_ptr()) };
    if h.is_null() {
        return None;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { CloseHandle(h) };
        return None;
    }
    Some(NamedMutex(h))
}

// ---------------------------------------------------------------- processes / windows

/// (pid, process name without ".exe") – like `Process.GetProcesses()`.
pub fn processes() -> Vec<(u32, String)> {
    let mut out = Vec::with_capacity(256);
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap as isize == -1 {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let name = from_wide(&e.szExeFile);
            let name = match name.len().checked_sub(4) {
                Some(i) if name[i..].eq_ignore_ascii_case(".exe") => name[..i].to_string(),
                _ => name,
            };
            out.push((e.th32ProcessID, name));
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

struct FindCtx {
    pid: u32,
    hwnd: HWND,
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lp: LPARAM) -> BOOL {
    let ctx = &mut *(lp as *mut FindCtx);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == ctx.pid && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
        ctx.hwnd = hwnd;
        return 0;
    }
    1
}

/// Sets the title of the main window of `pid` (used by the anti-cheat "secured session" marker).
pub fn set_main_window_title(pid: u32, title: &str) -> bool {
    let mut ctx = FindCtx { pid, hwnd: null_mut() };
    unsafe {
        EnumWindows(Some(enum_cb), &mut ctx as *mut FindCtx as LPARAM);
        if ctx.hwnd.is_null() {
            return false;
        }
        SetWindowTextW(ctx.hwnd, wide(title).as_ptr()) != 0
    }
}

// ---------------------------------------------------------------- network

/// All IPv4 default gateways (one per adapter with a default route, e.g. the home router and a
/// VPN), private-network gateways first, then by route metric.
pub fn default_gateways() -> Vec<Ipv4Addr> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetIpForwardTable, MIB_IPFORWARDROW, MIB_IPFORWARDTABLE};
    let mut size = 0u32;
    unsafe { GetIpForwardTable(null_mut(), &mut size, 0) };
    if size == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u64; (size as usize).div_ceil(8)];
    let table = buf.as_mut_ptr() as *mut MIB_IPFORWARDTABLE;
    if unsafe { GetIpForwardTable(table, &mut size, 1) } != 0 {
        return Vec::new();
    }
    let n = unsafe { (*table).dwNumEntries } as usize;
    let rows: &[MIB_IPFORWARDROW] = unsafe { std::slice::from_raw_parts((*table).table.as_ptr(), n) };
    let mut gws: Vec<(bool, u32, Ipv4Addr)> = rows
        .iter()
        .filter(|r| r.dwForwardDest == 0 && r.dwForwardMask == 0)
        .map(|r| {
            let ip = Ipv4Addr::from(r.dwForwardNextHop.to_ne_bytes());
            (!ip.is_private(), r.dwForwardMetric1, ip)
        })
        .filter(|(_, _, ip)| !ip.is_unspecified())
        .collect();
    gws.sort();
    let mut out: Vec<Ipv4Addr> = Vec::new();
    for (_, _, ip) in gws {
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

/// Minimise / restore this process' own main window (Win32, works from any thread).
pub fn show_own_window(minimize: bool) {
    let mut ctx = FindCtx { pid: std::process::id(), hwnd: null_mut() };
    unsafe {
        EnumWindows(Some(enum_cb), &mut ctx as *mut FindCtx as LPARAM);
        if ctx.hwnd.is_null() {
            crate::warn!("Launcher window not found");
            return;
        }
        if minimize {
            ShowWindowAsync(ctx.hwnd, SW_MINIMIZE);
        } else {
            ShowWindowAsync(ctx.hwnd, SW_RESTORE);
            SetForegroundWindow(ctx.hwnd);
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        crate::info!("Launcher window {} (iconic: {})", if minimize { "minimized" } else { "restored" }, IsIconic(ctx.hwnd) != 0);
    }
}

// ---------------------------------------------------------------- own window (tray)

static OWN_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

unsafe extern "system" fn find_own_cb(hwnd: HWND, lp: LPARAM) -> BOOL {
    let out = &mut *(lp as *mut HWND);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == std::process::id() && GetWindow(hwnd, GW_OWNER).is_null() {
        let mut buf = [0u16; 64];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == "Project Paradise 2" {
            *out = hwnd;
            return 0;
        }
    }
    1
}

/// The launcher's main window, also while it is hidden (found by process + title, cached).
fn own_hwnd() -> HWND {
    let cached = OWN_HWND.load(std::sync::atomic::Ordering::Relaxed);
    if cached != 0 {
        return cached as HWND;
    }
    let mut h: HWND = null_mut();
    unsafe { EnumWindows(Some(find_own_cb), &mut h as *mut HWND as LPARAM) };
    if !h.is_null() {
        OWN_HWND.store(h as isize, std::sync::atomic::Ordering::Relaxed);
    }
    h
}

/// Hides the launcher completely (no taskbar button) – it stays reachable via the tray icon.
pub fn hide_own_window() {
    let h = own_hwnd();
    if !h.is_null() {
        unsafe { ShowWindowAsync(h, SW_HIDE) };
        crate::info!("Launcher window hidden to the tray");
    }
}

/// Shows, restores and focuses the launcher window.
pub fn show_launcher() {
    let h = own_hwnd();
    if h.is_null() {
        return;
    }
    unsafe {
        ShowWindow(h, SW_SHOW);
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
    }
    crate::info!("Launcher window shown");
    crate::state::repaint();
}
