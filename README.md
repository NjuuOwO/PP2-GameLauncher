# Project Paradise 2 Launcher – Rust port

A rewrite of [Project-Paradise-2/Gamelauncher](https://github.com/Project-Paradise-2/Gamelauncher)
(C# / WPF / .NET Core 3.1, launcher version 3.1.8) in Rust, using `egui` for the UI.
It is a single native `Uplauncher.exe` with no .NET runtime dependency.

The data formats are unchanged, so it works side by side with the C# launcher:

| Data | Location |
| --- | --- |
| Settings | `Documents/Project-Paradise 2/dbData.db` (same JSON keys) |
| Game profiles | `Documents/Project-Paradise 2/GameProfiles/*.profile` |
| Log | `Documents/Project-Paradise 2/Log/last.log` |
| Registry | `HKLM\SOFTWARE\WOW6432Node\Atari\TDU2[\Steam]` (32-bit view, as before) |

## Features (all from the original)

Game profiles (TDU1 / TDU2 / TDU2Dev, Steam and unpacked detection, LAA flag, dirt/damage
patch, priority and core flags), game start with the online/offline mutex and window hiding,
the process watchdog ("anti-cheat"), game file verification and repair, the mod browser and
installer, installed-mod manager, cloud savegame login/upload/download, local savegame backups,
NAT / STUN test with UPnP and NAT-PMP port forwarding and the server UDP reachability test,
Discord Rich Presence (including party/join), hosts redirection, server status, news,
launcher update check, hardware/support info, 17 UI languages (converted 1:1 from `Lang.cs`).

## What is faster

| Area | C# launcher | Rust port |
| --- | --- | --- |
| Game file check | live list vs. local files compared O(n·m) with `Thread.Sleep` inside the loops, a fixed 5 s "loading animation", sequential MD5 | hash-map lookup, no sleeps, MD5 on 4 threads (largest file first), **hash cache** keyed by size + mtime |
| Game file repair | one download at a time with sleeps | up to 4 parallel streamed downloads |
| Mod browser | manifests fetched one by one with 50 ms pauses | all manifests of a page in parallel |
| Start-up | UPnP discovery, STUN and the UDP test run one after another before the update check and Discord | everything in parallel, the window is usable immediately |
| Info page | HardwareInformation gathered on the UI path | WMI query once, in the background |
| Game start | UI thread blocked while the game runs | monitoring on a worker thread |

Measured on a real TDU2 install (17.4 GB, 192 files, NVMe SSD, i3-12100F) – full check
without cache: **47.1 s → 11.4 s**. Repeated checks only re-hash files whose size or
modification time changed.

## Additions

* **Cloud vs. local save:** every upload/download done by this launcher stores, in
  `Documents/Project-Paradise 2/cloud_sync.json`, the cloud's "last upload" time and the MD5
  of the newest local `savegame/<profile>/PLAYERSAVE/DATA`. The account panel then knows
  exactly: nothing changed → both up to date; only DATA changed → local newer; only the cloud
  time changed → cloud newer; both → conflict. Dates are not used (uploading an older save
  would otherwise look like "cloud newer"), nothing is downloaded, DATA is only read. Before
  the first sync on a PC the panel says so instead of guessing. The button that brings both
  sides to the newest save pulses. "Last check" shows the time and "x minutes ago".
* **Automatic sync** (checkbox): on launcher start and after the game closes. Uploads when
  only the local save changed, downloads when only the cloud changed, never touches a
  conflict or an unknown state; the result is shown as an in-window notification. Starting
  the game waits for a running transfer.
* **Cloud download archive:** before a cloud save is unpacked, the current save is zipped to
  `Documents/Project-Paradise 2/Local_Backups/SaveBeforeCloudDownload_<date>.zip` (no more
  `*.backup` files next to the save). The new save is downloaded first, so a failed download
  changes nothing.
* **Update exclusions:** files that the game update must never check or replace, per game
  folder, stored in `Documents/Project-Paradise 2/update_exclusions.json`. `*` and `?`
  wildcards; a pattern without `/` matches the file name in every folder. Files found by the
  last check can be excluded with one click. "Check only" reports without downloading.
* The download progress is aggregated over all parallel downloads (no flickering).
* **Backups:** the Service page lists all archives in `Local_Backups` (date, size) with a
  one-click "Restore" and delete. The backup is validated first, the current save is archived as
  `SaveBeforeRestore_<date>.zip`, then the savegame folder is replaced (files that are not in
  the backup are removed). Not possible while the game runs.
* **Tray icon:** show the launcher, play, upload / download the save, exit (asks when the game
  is running). While the game runs the launcher is hidden completely (no taskbar button) and
  comes back when the game closes. Alt+F4 closes the borderless window.
* **Log for bug reports:** "Copy log for a bug report" on the Info page copies `last.log` in a
  Discord code block with IP addresses, the PP2 account name and the Windows user name masked.
* **Mod updates:** the installed-mods page checks every installed mod against the mod browser
  (in the background), shows "update available x -> y" / "up to date" / "not found" and has
  "Update" per mod and "Update all". Mods installed by this launcher remember their project;
  older installs are matched by name once and then remembered in the profile.
* **Mod download queue:** tick several mods in the mod browser (or "Add to queue" on a mod
  page); the queue survives page changes and is installed one after another with
  "Download all". "Clear selection" empties it.
* Local backups can be deleted from the list (trash icon, second click confirms).

## Deliberate behaviour changes

* The game update no longer starts by itself when its page opens – use "Check only" or
  "Start update" (so exclusions can be set first).

* The launcher updater (~140 MB) is downloaded only after clicking "Download update"; the C#
  version started downloading into the game folder as soon as the update page opened.
* `-Skipupnp` now really skips UPnP/NAT-PMP (the flag was parsed but unused).
* Savegame backups respect the "Local Backup" switch (the C# version backed up on every
  start even when it was off).
* Editing a profile keeps its installed-mod list, renaming removes the old `.profile` file,
  and the dirt/damage exe patch is only applied to TDU2 executables.
* Uninstalling a mod deletes the files at their installed `FilePath` (the C# version used the
  bare file name in the game root).
* NAT type: a STUN CHANGE-REQUEST answer only counts if it really comes from another address.
* The window is not hidden from the taskbar while the game runs, only minimised.

## Building

Requirements: Rust (stable). On Windows either the MSVC toolchain with the Visual Studio
Build Tools, or the GNU toolchain plus MinGW binutils (`dlltool`), e.g.

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
scoop install mingw
cargo +stable-x86_64-pc-windows-gnu build --release
```

If the project lives in a very deep folder, point `CARGO_TARGET_DIR` at a short path – some
build scripts exceed the 260-character Windows path limit otherwise.

The executable embeds a `highestAvailable` manifest (HKLM registry and the hosts file need
admin rights), so starting it from a non-elevated shell asks for elevation. Tests:

```powershell
$env:__COMPAT_LAYER = "RunAsInvoker"; cargo test
```

Debug builds additionally honour `PP2_DOCS_DIR` (use a copy of the data folder) and
`PP2_VIEW` (open a page directly); release builds ignore both.

## Layout

```
src/main.rs        start-up, window
src/app.rs         all pages (egui)
src/startup.rs     background start-up work, news, server state, hosts, About data
src/game.rs        start / monitor / kill the game
src/update.rs      game file verification + repair, hash cache, parallel downloads
src/mods.rs        mod browser + installer
src/cloud.rs       cloud savegames
src/nat.rs         STUN, UPnP, NAT-PMP, UDP reachability test
src/discord.rs     Discord IPC rich presence
src/anticheat.rs   process watchdog
src/profile.rs     game profiles, PE patching
src/db.rs          settings (dbData.db)
src/registry.rs    TDU2 registry keys, VC++ redist detection
src/hwinfo.rs      WMI system information
src/lang.rs        translations (assets/lang.json)
```
