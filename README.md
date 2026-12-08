# Project Paradise 2 Launcher – Rust port

A rewrite of [Project-Paradise-2/Gamelauncher](https://github.com/Project-Paradise-2/Gamelauncher)
(C# / WPF / .NET Core 3.1, launcher version 3.1.8) in Rust, using `egui` for the UI.
The Rust launcher has its own version (starting at 1.0.0); where the game or the server read a
launcher version (TDU2 registry key, `dbData.db`), it still writes 3.1.8 for compatibility.
It is a single native `Uplauncher.exe` with no .NET runtime dependency.

The data formats are unchanged, so it works side by side with the C# launcher:

| Data | Location |
| --- | --- |
| Settings | `Documents/Project-Paradise 2/dbData.db` (same JSON keys) |
| Game profiles | `Documents/Project-Paradise 2/GameProfiles/*.profile` |
| Log | `Documents/Project-Paradise 2/Log/launcher_YYYY-MM-DD_HH-MM-SS.log` (one per start, newest 20 kept) |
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
  "Create backup now" zips the current save at once as `Manual_<date>.zip` (never deleted
  automatically). Each backup is coloured by its type, told by its file name: automatic
  (`Backup_NN`), manual, before restore, before cloud download; a legend explains them.
* **Cloud out of sync:** when the upload after the game closes fails (no connection), the
  launcher remembers it in `cloud_sync.json`, rechecks every minute and, once the cloud is
  reachable, asks to upload it – or, if the cloud save changed meanwhile (another PC), sends
  you to the cloud page to choose. The Service page shows a "Not synchronised" banner until
  then. With a cloud account, Play first checks that the cloud is reachable and otherwise warns
  that playing may create a conflict ("Play anyway" / "Cancel", can be turned off).
* **Tray icon:** show the launcher, play, upload / download the save, exit. Closing the window
  (X, Alt+F4) while the game runs only hides the launcher to the tray, with a Windows
  notification; exiting the launcher never closes the game (the UPnP port mapping is kept).
* **Force Quit** next to Play while the game runs (with confirmation); the Start page shows the
  running time. While the game runs the launcher is hidden completely (no taskbar button) and
  comes back when the game closes. Alt+F4 closes the borderless window.
* **Information page:** cards for system, network (status badge, server / player reachability,
  port forwarding, half-masked address with an eye button to show it in full), game requirements (DirectX 9.0c,
  detected by `d3dx9_43.dll` in SysWOW64 / System32, with a button to Microsoft's download page
  of the web installer when missing; Visual C++ runtimes as labels, with a warning and a link to the
  TechPowerUp all-in-one runtime package when the x86 2005 / 2008 runtimes TDU2 needs are missing) and the launcher (version, build date and time, update state, log folder, copy
  buttons), with footnotes ¹ ² ³ on DirectX, Visual C++ and the NAT type. Two columns in a wide window, one in a narrow one.
* **Log files:** every start writes its own dated log (`launcher_2026-12-04_14-05-33.log`); the
  newest 20 are kept, older ones are deleted at start. A `last.log` from older versions is kept,
  renamed after its date. Settings has "Open folder" next to "Launcher logging".
* **Log for bug reports:** "Copy log for a bug report" on the Info page copies the current session's log in a
  Discord code block with IP addresses, the PP2 account name and the Windows user name masked.
* **Mod updates:** the installed-mods page checks every installed mod against the mod browser
  (in the background), shows "update available x -> y" / "up to date" / "not found" and has
  "Update" per mod and "Update all". Mods installed by this launcher remember their project;
  older installs are matched by name once and then remembered in the profile.
  When the version number is the same, the check also compares every file of the mod (size and
  MD5) with the server and the game folder: files changed on the server without a new version
  show as "Hotfix available: n file(s) changed" (Update), files missing or changed in the game
  folder as "⚠ File mismatch: n" (Repair). The hover lists the files; only those are
  downloaded. Hashes are cached by size and modification time, so later checks are quick.
  The mod browser runs the same check after every load / ⟳ refresh with the manifests it has
  just loaded (no extra requests): on a problem it shows "⚠ File mismatch in n installed mod(s)"
  next to ⟳ (hover: mod names) and the "Installed Mods" button breathes.
* **Mod browser:** all mods in one scrolling list (no pages). Each mod's `Modpack.json` (the
  server embeds the picture as a base64 PNG, up to ~4 MB) is cached in
  `%LOCALAPPDATA%\PP2\ModCache` without the picture plus a ≤512 px thumbnail and the ETag.
  Cached mods are shown at once; the server is then asked with `If-None-Match` which mods
  changed and only those are downloaded (~40 MB → a few KB on later visits). Without a
  connection the cache is used. The mod update check uses the same cache.
  Mods removed from the server are deleted from the cache; card pictures are freed from RAM once
  they are uploaded as textures.
* **Mod download queue:** tick several mods in the mod browser (or "Add to queue" on a mod
  page); the queue survives page changes and is installed one after another with
  "Download all". "Clear selection" empties it.
* **First start inside the game folder:** when the launcher starts for the first time on a PC
  (no `dbData.db` yet) and `TestDrive2.exe` is in the launcher's own folder, it asks whether to
  add the game as a profile ("Add profile" with an editable name, "Customize…" opens the
  profile editor prefilled, "Not now"). Not shown when a profile for that exe already exists.
* **Install guide** (`install.html`, written and opened on the first start): one page with a
  language picker (English by default, `install.html#pl` etc. opens another language) and
  screenshots of the current launcher.
* Local backups can be deleted from the list (trash icon, second click confirms).
* **Launcher updates from GitHub Releases:** the launcher checks
  <https://github.com/NjuuOwO/PP2-GameLauncher/releases> (latest release; tag like `v1.1.0`,
  must be newer than the running version). If the release has an `.exe` attached, "Install and
  restart" downloads it, swaps it with the running exe (the old one is kept as
  `<name>.old.exe` and removed on the next start) and restarts. "Check for updates" in the
  settings checks on demand. Release notes are shown with basic Markdown (headings, lists,
  bold / italic, code, links).
* **Resizable window:** drag any edge or corner, maximise with the title-bar button or a
  double-click; minimum size 960 x 620. Pages scroll when they do not fit; the sidebar
  categories scroll between the logo and the footer (avatar, version stay in place).
* **Collapsible sidebar:** the « / » button folds the sidebar to icons with an animation
  (names show on hover); the choice is remembered.
* **Appearance** (settings, stored in `Documents/Project-Paradise 2/launcher_ui.json`):
  theme System / Dark / Light / Midnight / Graphite (System follows the Windows app theme
  live), text size 90 – 150 % and accent colour (14 presets or any colour; it is lightened or
  darkened automatically so it stays readable on the theme).
* **Settings sections** (General, Network, Appearance, Diagnostics, Launcher updates), each
  with a short description; "Check for updates when the launcher starts" sits next to the
  "Check for updates" button. Select boxes are outlined in the accent colour; the language
  list is taller. Items that may be unclear explain themselves on hover. Only values worth
  copying (Information page) can be selected as text.
* **Build date and time** of the launcher (local time, `YYYY-MM-DD HH:MM:SS`, 24 h) in Settings
  (Launcher updates) and on the Information page.
* **Exit** stays at the bottom of the sidebar. The About links have their brand icons
  (Simple Icons, CC0).
* **Edit game instance** is grouped into Game, Detected game (version, build, folder, size,
  type), Options (performance / gameplay) and Tools.
* Sidebar categories have icons and a hover highlight; checkboxes are larger, filled with
  the accent colour and ticked when on.

## Deliberate behaviour changes

* The game update no longer starts by itself when its page opens – use "Check only" or
  "Start update" (so exclusions can be set first).

* Launcher updates come from GitHub Releases (see above) instead of the old CDN updater
  (~140 MB, which the C# version started downloading into the game folder as soon as the
  update page opened).
* `-Skipupnp` now really skips UPnP/NAT-PMP (the flag was parsed but unused).
* Savegame backups respect the "Local Backup" switch (the C# version backed up on every
  start even when it was off).
* Editing a profile keeps its installed-mod list, renaming removes the old `.profile` file,
  and the dirt/damage exe patch is only applied to TDU2 executables.
* Uninstalling a mod deletes the files at their installed `FilePath` (the C# version used the
  bare file name in the game root).
* NAT type: a STUN CHANGE-REQUEST answer only counts if it really comes from another address.
* While the game runs the window is hidden to the tray icon (see Tray icon).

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
assets/guide/      install guide: one page with all languages + language picker, screenshots
src/selfupdate.rs  launcher self-update from GitHub Releases
src/theme.rs       dark / light palette, text size, launcher_ui.json
src/tray.rs        tray icon and menu
src/backup.rs      save archives, restore
src/markdown.rs    Markdown rendering for release notes
src/modcache.rs    disk cache for mod manifests and thumbnails (ETag)
```
