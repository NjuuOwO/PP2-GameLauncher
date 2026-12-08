//! Unit tests: file-format compatibility with the C# launcher and the pure helpers.

use crate::*;
use std::fs;

/// Tests that use the (test) savegame folder must not run at the same time.
static SAVE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// The mod cache tests share one cache folder (one clears it at the start).
static MODCACHE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn tmpdir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("pp2test-{name}-{}", fastrand::u32(..)));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn lang_tables_load() {
    // English is LangId 1 by default.
    assert_eq!(lang::t(0), "Play");
    assert_eq!(lang::t(7), "Exit");
    assert!(lang::tip(0).starts_with("Discord"));
    assert!(lang::about().contains("Project Paradise 2"));
    assert_eq!(lang::fmt("Found Files: {0} Folders: {1}", &[&3, &"x"]), "Found Files: 3 Folders: x");
}

#[test]
fn profile_json_from_csharp_launcher() {
    // Shape written by Newtonsoft (note the null Arguments).
    let json = r#"{
      "Usermods": [{"ModId": 75, "Name": "Fix", "Version": "2.7", "Installed": "12:00 01.01.2025", "Packed": true,
                    "Files": [{"FileName": "d3d9.dll", "FilePath": "/d3d9.dll", "FileSize": 4472846, "FileHash": "70771affb4726dabd6b8ffd73771d800"}]}],
      "Build": 1, "Gametype": 2, "Profilename": "TDU2-Unpacked",
      "Gamepath": "D:\\Games\\TDU2\\TestDrive2.exe", "Basedir": "D:\\Games\\TDU2", "Executable": "TestDrive2.exe",
      "Arguments": null, "ProductVersion": "TDU2 DLC2 v034", "FileVersion": "TDU2 v.012", "Version": "TDU2 DLC2 v034",
      "InternalName": "TDU2 PC", "IsDebug": false, "SteamBuild": false, "ModBrowserAktive": false, "LAAEnabled": true,
      "HighPrio": true, "UseMoreCores": true, "VehicleDirt": true, "VehicleDamage": false, "OnlineMode": true
    }"#;
    let p: profile::GameProfile = serde_json::from_str(json).unwrap();
    assert_eq!(p.Arguments, "");
    assert_eq!(p.Build, profile::BUILD_UNPACKED);
    assert!(p.is_tdu2());
    assert_eq!(p.mutex_name(), "44938b8f");
    assert_eq!(p.launch_arguments(), "  -high -USEALLAVAILABLECORES");
    assert!(p.installed_version_matches("Fix", "2.7"));
    assert_eq!(p.Usermods[0].Files[0].FileSize, 4472846);
    // Round trip keeps every key the C# launcher expects.
    let back: serde_json::Value = serde_json::from_str(&jsonx::to_pretty(&p)).unwrap();
    for k in ["Usermods", "Build", "Gametype", "Profilename", "Gamepath", "LAAEnabled", "VehicleDamage", "OnlineMode"] {
        assert!(back.get(k).is_some(), "missing {k}");
    }
}

#[test]
fn settings_json_from_csharp_launcher() {
    let json = "\u{feff}{\"Usersettings\":{\"Launcherverion\":\"3.1.9\",\"Ingamename\":\"\",\"Mutexlivetime\":30,\"Acountname\":null,\
        \"Accountpassword\":null,\"IsLogged\":false,\"Gamedirectory\":\"D:\\\\Games\",\"ExePath\":\"\",\"FileVersion\":\"\",\
        \"ProductVersion\":\"\",\"Onlinemode\":true,\"Packedgame\":false,\"DiscordRPC\":true,\"Autoupdatecheck\":true,\
        \"UpnpWorker\":true,\"Launcherlogging\":true,\"Userlang\":\"en-EN\",\"LangId\":8,\"IsSteambuild\":false,\
        \"LocalBackup\":true,\"NumOfBackups\":3,\"BackupType\":1,\"SelectedProfile\":0},\"DatabaseVersion\":\"2.0.0\"}";
    let d: db::PP2Database = serde_json::from_str(json.trim_start_matches('\u{feff}')).unwrap();
    assert_eq!(d.Usersettings.LangId, 8);
    assert_eq!(d.Usersettings.BackupType, db::BACKUP_ON_CLOSE);
    assert_eq!(d.Usersettings.Acountname, None);
    assert_eq!(d.Usersettings.Gamedirectory, "D:\\Games");
    // Missing keys fall back to the C# defaults.
    let d: db::PP2Database = serde_json::from_str("{}").unwrap();
    assert!(d.Usersettings.UpnpWorker);
    assert_eq!(d.Usersettings.NumOfBackups, 2);
}

#[test]
fn modpack_and_update_manifest_parse() {
    let modpack = r#"{"Modimage":"iVBORw0KGgo=","Directorys":[],"File":[{"FileName":"a","FilePath":"/a","FileSize":5,"FileHash":"x"}],
        "ProjectName":"vkfix","ModCreator":"mafia220","Modversion":"2.7","Modname":"Fix","Moddescription":"see https://x.y",
        "Modtype":1,"Downloadsize":10,"Discsize":20}"#;
    let m: mods::GameMod = serde_json::from_str(modpack).unwrap();
    assert_eq!(&m.Modimage[..4], &[0x89, b'P', b'N', b'G']);
    assert_eq!(m.File[0].FilePath, "/a");
    let live: update::LiveFile = serde_json::from_str(r#"{"FileName":"Audio.cpr","FilePath":"Audio.cpr","FileSize":"512 B","FileHash":"0f"}"#).unwrap();
    assert_eq!(live.FileSize, "512 B");
}

#[test]
fn version_compare_and_formatting() {
    use std::cmp::Ordering::*;
    assert_eq!(net::version_cmp("3.1.9", "3.1.8"), Greater);
    assert_eq!(net::version_cmp("3.1.10", "3.1.9"), Greater);
    assert_eq!(net::version_cmp("3.1", "3.1.0"), Equal);
    assert_eq!(net::version_cmp("3.0.9", "3.1.8"), Less);
    // Release tags may omit trailing zeros ("v1.0" is the same release as 1.0.0).
    assert_eq!(net::version_cmp(&crate::selfupdate::version_from_tag("v1.0"), "1.0.0"), std::cmp::Ordering::Equal);
    assert_eq!(net::version_cmp(&crate::selfupdate::version_from_tag("v1.1"), "1.0.0"), Greater);
    assert_eq!(net::format_bytes(512), "512 B");
    assert_eq!(net::format_bytes(1536), "1.5 KB");
    assert_eq!(net::format_bytes(4472846), "4.27 MB");
    assert_eq!(net::format_file_size(0), "0 Bytes");
    assert_eq!(net::format_elapsed(std::time::Duration::from_millis(3_723_004)), "1h:02m:03s.004ms");
    assert_eq!(net::format_elapsed(std::time::Duration::from_millis(4_005)), "04s.005ms");
    assert_eq!(net::query_escape("a b+/="), "a%20b+/=");
    assert_eq!(net::escape_data("1|2"), "1%7C2");
}

#[test]
fn nat_helpers() {
    use std::net::IpAddr;
    assert!(nat::is_cgnat("100.64.1.1".parse::<IpAddr>().unwrap()));
    assert!(!nat::is_cgnat("100.128.0.1".parse::<IpAddr>().unwrap()));
    assert!(nat::is_private("192.168.0.10".parse::<IpAddr>().unwrap()));
    assert!(nat::is_private("172.20.0.1".parse::<IpAddr>().unwrap()));
    assert!(nat::is_private("fd00::1".parse::<IpAddr>().unwrap()));
    assert!(!nat::is_private("8.8.8.8".parse::<IpAddr>().unwrap()));
}

#[test]
fn region_mapping() {
    assert_eq!(profile::region_from_country("pl"), "EU");
    assert_eq!(profile::region_from_country("US"), "NA");
    assert_eq!(profile::region_from_country("JP"), "APAC");
    assert_eq!(profile::region_from_country("ZZ"), "Unknown");
}

#[test]
fn badword_filter() {
    assert_eq!(startup::filter_badwords("Mr Idiot"), "Mr ***");
    assert_eq!(startup::filter_badwords("Ceasar"), "Ceasar"); // "ce" only as a whole word
    assert_eq!(startup::filter_badwords("Kuxii"), "Kuxii");
}

#[test]
fn md5_zip_and_backup_rotation() {
    let dir = tmpdir("zip");
    let src = dir.join("save");
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("a.txt"), b"hello").unwrap();
    fs::write(src.join("sub/b.bin"), vec![7u8; 100_000]).unwrap();
    assert_eq!(update::md5_file(&src.join("a.txt")).unwrap(), "5d41402abc4b2a76b9719d911017c592");

    // zip + single-file extraction (update format)
    let one = dir.join("one");
    fs::create_dir_all(&one).unwrap();
    fs::write(one.join("payload"), b"payload-data").unwrap();
    let zip = dir.join("file.zip");
    backup::zip_dir(&one, &zip).unwrap();
    let target = dir.join("game/Euro/file.bnk");
    backup::extract_single(&zip, &target).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"payload-data");

    // rotation keeps at most N archives and numbers them upwards
    let out = dir.join("backups");
    for _ in 0..4 {
        backup::create_backup_in(&src, &out, 2);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let mut names: Vec<String> = fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
    names.sort();
    assert_eq!(names, vec!["Backup_03.zip", "Backup_04.zip"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parallel_hash_matches_and_uses_cache() {
    let dir = tmpdir("hash");
    let files: Vec<_> = (0..8)
        .map(|i| {
            let p = dir.join(format!("f{i}.bin"));
            fs::write(&p, vec![i as u8; 300_000 + i * 1000]).unwrap();
            p
        })
        .collect();
    let first = update::hash_files(&files, |_| {});
    for (p, h) in files.iter().zip(&first) {
        assert_eq!(h.as_deref().unwrap(), update::md5_file(p).unwrap());
    }
    // A modified file must be re-hashed even with the cache.
    fs::write(&files[3], b"changed").unwrap();
    let second = update::hash_files(&files, |_| {});
    assert_eq!(second[3].as_deref().unwrap(), update::md5_file(&files[3]).unwrap());
    assert_eq!(first[0], second[0]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn laa_flag_and_exe_patch() {
    let dir = tmpdir("pe");
    let exe = dir.join("fake.exe");
    // Minimal PE: e_lfanew at 0x3C -> 0x80, magic 0x10B at pe+0x18, characteristics at pe+0x16.
    let mut data = vec![0u8; 0x200];
    data[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    data[0x80 + 0x18..0x80 + 0x1A].copy_from_slice(&0x10Bu16.to_le_bytes());
    data[0x80 + 0x16..0x80 + 0x18].copy_from_slice(&0x0102u16.to_le_bytes());
    fs::write(&exe, &data).unwrap();
    let path = exe.to_string_lossy().to_string();
    assert!(profile::set_large_address_aware(&path, true));
    let ch = |d: &[u8]| u16::from_le_bytes([d[0x96], d[0x97]]);
    assert_eq!(ch(&fs::read(&exe).unwrap()), 0x0122);
    assert!(profile::set_large_address_aware(&path, false));
    assert_eq!(ch(&fs::read(&exe).unwrap()), 0x0102);
    assert!(profile::edit_exe(0x10, true, &path));
    assert_eq!(fs::read(&exe).unwrap()[0x10], 0x44);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn gametype_detection() {
    assert_eq!(profile::detect_gametype(r"D:\G\TestDrive2.exe"), profile::GT_TDU2);
    assert_eq!(profile::detect_gametype(r"D:\G\testdrive2dev.exe"), profile::GT_TDU2DEV);
    assert_eq!(profile::detect_gametype(r"D:\G\TestDriveUnlimited.exe"), profile::GT_TDU1);
    assert_eq!(profile::detect_gametype(r"D:\G\other.exe"), profile::GT_NONE);
    assert_eq!(profile::base_dir_of(r"D:\Games\TDU2\TestDrive2.exe"), r"D:\Games\TDU2");
}

#[test]
fn exclusion_patterns() {
    let p = vec!["GamePC.cpr".to_string(), "Euro/Bnk/Sound/*.bnk".to_string(), "d3d9.dll".to_string()];
    assert!(exclusions::is_excluded(&p, "GamePC.cpr"));
    assert!(exclusions::is_excluded(&p, "/gamepc.CPR"));
    assert!(exclusions::is_excluded(&p, "Euro/Bnk/Sound/music.bnk"));
    assert!(exclusions::is_excluded(&p, r"Euro\Bnk\Sound\x.bnk"));
    assert!(!exclusions::is_excluded(&p, "Euro/Bnk/Sound/x.big"));
    assert!(!exclusions::is_excluded(&p, "Euro/Bnk/Other/x.bnk"));
    // a pattern without '/' matches the file name in any folder
    assert!(exclusions::is_excluded(&p, "Some/Dir/D3D9.dll"));
    assert!(exclusions::glob("bigfile_EU_?.big", "bigfile_eu_3.big"));
    assert!(!exclusions::glob("bigfile_EU_?.big", "bigfile_eu_10.big"));
    assert_eq!(exclusions::normalize(r"\Euro\x.bnk "), "Euro/x.bnk");
}

#[test]
fn relative_time_plurals() {
    assert_eq!(lang::ago_in(30, 8), "30 sekund temu");
    assert_eq!(lang::ago_in(60, 8), "1 minutę temu");
    assert_eq!(lang::ago_in(3 * 60, 8), "3 minuty temu");
    assert_eq!(lang::ago_in(12 * 60, 8), "12 minut temu");
    assert_eq!(lang::ago_in(22 * 60, 8), "22 minuty temu");
    assert_eq!(lang::ago_in(5 * 3600, 8), "5 godzin temu");
    assert_eq!(lang::ago_in(3600, 8), "1 godzinę temu");
    assert_eq!(lang::ago_in(90, 1), "1 minute ago");
    assert_eq!(lang::ago_in(7200, 1), "2 hours ago");
    assert_eq!(lang::ago_in(45, 0), "vor 45 Sekunden");
}

#[test]
fn local_time_roundtrip_and_zip_mtime() {
    let lt = winutil::LocalTime { year: 2026, month: 11, day: 30, hour: 22, minute: 34, second: 18 };
    let st = winutil::from_local(&lt).unwrap();
    let back = winutil::to_local(st).unwrap();
    assert_eq!(back.naive_secs(), lt.naive_secs());
    assert_eq!(lt.display(), "30.11.2026 22:34:18");
    let a = winutil::LocalTime { year: 2026, month: 12, day: 1, hour: 0, minute: 0, second: 0 };
    assert_eq!(a.naive_secs() - lt.naive_secs(), 3600 + 25 * 60 + 42);

    // zip_dir keeps the file's modification time (needed for the cloud DATA comparison)
    let dir = tmpdir("mtime");
    let src = dir.join("save/P/PLAYERSAVE");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("DATA"), b"x").unwrap();
    let f = fs::OpenOptions::new().write(true).open(src.join("DATA")).unwrap();
    f.set_modified(st).unwrap();
    drop(f);
    let zip = dir.join("s.zip");
    backup::zip_dir(&dir.join("save"), &zip).unwrap();
    let mut z = zip::ZipArchive::new(fs::File::open(&zip).unwrap()).unwrap();
    let e = z.by_name("P/PLAYERSAVE/DATA").unwrap();
    let d = e.last_modified().unwrap();
    assert_eq!((d.year(), d.month(), d.day(), d.hour(), d.minute(), d.second()), (2026, 11, 30, 22, 34, 18));
    drop(e);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cloud_compare_decision() {
    use cloud::Compare::*;
    let rec = cloud::SyncRecord { cloud_time: "2026-11-30 23:31:11".into(), data_rel: "Player1/PLAYERSAVE/DATA".into(), data_md5: "aaa".into(), synced_at: String::new() };
    let d = |r: Option<&cloud::SyncRecord>, l: Option<(&str, &str)>, c: &str| cloud::decide(r, l, c, String::new(), String::new());
    let same = Same { local: String::new(), cloud: String::new() };
    // The reported bug: an OLDER save was uploaded, so "last upload" is later than DATA's
    // date – with the sync record this is still "both up to date".
    assert_eq!(d(Some(&rec), Some(("Player1/PLAYERSAVE/DATA", "aaa")), "2026-11-30 23:31:11"), same);
    assert_eq!(d(Some(&rec), Some(("player1/playersave/data", "AAA")), " 2026-11-30 23:31:11 "), same);
    // played afterwards
    assert!(matches!(d(Some(&rec), Some(("Player1/PLAYERSAVE/DATA", "bbb")), "2026-11-30 23:31:11"), LocalNewer { .. }));
    // another profile became the newest save
    assert!(matches!(d(Some(&rec), Some(("Other/PLAYERSAVE/DATA", "aaa")), "2026-11-30 23:31:11"), LocalNewer { .. }));
    // uploaded from elsewhere
    assert!(matches!(d(Some(&rec), Some(("Player1/PLAYERSAVE/DATA", "aaa")), "2026-12-01 10:00:00"), CloudNewer { .. }));
    // both changed
    assert!(matches!(d(Some(&rec), Some(("Player1/PLAYERSAVE/DATA", "bbb")), "2026-12-01 10:00:00"), Conflict { .. }));
    // never synced here / no local save
    assert!(matches!(d(None, Some(("Player1/PLAYERSAVE/DATA", "aaa")), "2026-11-30 23:31:11"), NoHistory { .. }));
    assert_eq!(d(Some(&rec), None, "x"), NoLocal);
    let up = cloud::parse_server_time("2026-11-30 22:34:35").unwrap();
    assert_eq!(up.display(), "30.11.2026 22:34:35");
}

#[test]
fn cloud_compare_end_to_end_on_disk() {
    let _g = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = fs::remove_dir_all(&*constants::SAVE_FOLDER);
    use cloud::Compare::*;
    // SAVE_FOLDER points to a temp folder in tests; DATA is only ever read.
    let data = constants::SAVE_FOLDER.join("TestProfile/PLAYERSAVE/DATA");
    fs::create_dir_all(data.parent().unwrap()).unwrap();
    fs::write(&data, b"save-v1").unwrap();
    // DATA dated long BEFORE the upload (the older-save case)
    let old = winutil::from_local(&winutil::LocalTime { year: 2026, month: 11, day: 1, hour: 10, minute: 0, second: 0 }).unwrap();
    fs::OpenOptions::new().write(true).open(&data).unwrap().set_modified(old).unwrap();
    let user = format!("tester{}", fastrand::u32(..));
    assert!(matches!(cloud::compare_saves(&user, "2026-11-30 23:31:11"), NoHistory { .. }));
    cloud::store_record(&user, cloud::SyncRecord {
        cloud_time: "2026-11-30 23:31:11".into(),
        data_rel: "TestProfile/PLAYERSAVE/DATA".into(),
        data_md5: update::md5_file(&data).unwrap(),
        synced_at: String::new(),
    });
    let before = fs::read(&data).unwrap();
    assert!(matches!(cloud::compare_saves(&user, "2026-11-30 23:31:11"), Same { .. }));
    // only the date changes (game rewrote identical content) -> still the same
    fs::OpenOptions::new().write(true).open(&data).unwrap().set_modified(std::time::SystemTime::now()).unwrap();
    assert!(matches!(cloud::compare_saves(&user, "2026-11-30 23:31:11"), Same { .. }));
    assert_eq!(fs::read(&data).unwrap(), before, "comparison must not modify DATA");
    // real progress
    fs::write(&data, b"save-v2").unwrap();
    assert!(matches!(cloud::compare_saves(&user, "2026-11-30 23:31:11"), LocalNewer { .. }));
    assert!(matches!(cloud::compare_saves(&user, "2026-12-02 08:00:00"), Conflict { .. }));
    let _ = fs::remove_dir_all(constants::SAVE_FOLDER.join("TestProfile"));
}

/// Network test (run with `--ignored`): parallel downloads update one aggregated progress
/// value that never moves backwards (the old per-file reporting made the bar jump).
#[test]
#[ignore]
fn parallel_download_progress_is_monotonic() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tmpdir("dl");
    let names = ["Audio.cpr", "bigfile_EU_1.map", "CmdFilterPresets.xmb", "Default_KB.xmb", "DevicesPC.cpr", "Language.cpr"];
    let jobs: Vec<update::Job> = names.iter().map(|n| update::Job { name: n.to_string(), rel: n.to_string() }).collect();
    let stop = AtomicBool::new(false);
    let samples = std::thread::scope(|s| {
        let sampler = s.spawn(|| {
            let mut v = Vec::new();
            while !stop.load(Ordering::SeqCst) {
                v.push(state::lock(&update::UI).total);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            v
        });
        let ok = update::download_jobs(&jobs, &dir, &format!("{}/update", constants::CDN), true);
        stop.store(true, Ordering::SeqCst);
        (ok, sampler.join().unwrap())
    });
    let (ok, samples) = samples;
    let lines = state::lock(&update::UI).lines.clone();
    assert!(ok, "download failed: {lines:?}");
    assert!(samples.windows(2).all(|w| w[1] >= w[0]), "progress went backwards: {samples:?}");
    assert_eq!(state::lock(&update::UI).total, 1.0);
    for n in names {
        assert!(dir.join(n).metadata().unwrap().len() > 0, "{n} not extracted");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn restore_backup_replaces_save_and_archives_current() {
    let _g = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let save = constants::SAVE_FOLDER.clone();
    let _ = fs::remove_dir_all(&save);
    // backup content: profile A with DATA "old"
    let src = tmpdir("bk-src");
    fs::create_dir_all(src.join("A/PLAYERSAVE")).unwrap();
    fs::write(src.join("A/PLAYERSAVE/DATA"), b"old").unwrap();
    let zip = tmpdir("bk-zip").join("Backup_07.zip");
    backup::zip_dir(&src, &zip).unwrap();
    // current save: profile A with "new" + profile B that is not in the backup
    fs::create_dir_all(save.join("A/PLAYERSAVE")).unwrap();
    fs::create_dir_all(save.join("B")).unwrap();
    fs::write(save.join("A/PLAYERSAVE/DATA"), b"new").unwrap();
    fs::write(save.join("B/x"), b"b").unwrap();

    let archived = backup::restore(&zip).unwrap().expect("current save archived");
    assert_eq!(fs::read(save.join("A/PLAYERSAVE/DATA")).unwrap(), b"old");
    assert!(!save.join("B").exists(), "files not in the backup are removed");
    assert!(archived.file_name().unwrap().to_string_lossy().starts_with("SaveBeforeRestore_"));
    let mut a = zip::ZipArchive::new(fs::File::open(&archived).unwrap()).unwrap();
    let mut s = String::new();
    std::io::Read::read_to_string(&mut a.by_name("A/PLAYERSAVE/DATA").unwrap(), &mut s).unwrap();
    assert_eq!(s, "new", "the previous save is in the safety archive");
    assert!(a.by_name("B/x").is_ok());

    // a broken archive changes nothing
    let bad = tmpdir("bk-bad").join("bad.zip");
    fs::write(&bad, b"not a zip").unwrap();
    assert!(backup::restore(&bad).is_err());
    assert_eq!(fs::read(save.join("A/PLAYERSAVE/DATA")).unwrap(), b"old");
    let _ = fs::remove_file(&archived);
    let _ = fs::remove_dir_all(&save);
}

#[test]
fn log_report_masks_private_data() {
    db::set(|d| d.Usersettings.Acountname = Some("SecretAcc".into()));
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "Someone".into());
    let log = constants::DOCUMENTS_FOLDER.join("Log").join("last.log");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    let line = format!("[10:00:00] [INFO] x(Public IP 37.225.74.32 user secretacc path C:\\Users\\{user}\\Documents\\x)\n");
    let old = fs::read(&log).unwrap_or_default();
    fs::write(&log, &line).unwrap();
    let (text, lines) = logger::report_text();
    fs::write(&log, old).unwrap();
    db::set(|d| d.Usersettings.Acountname = None);
    assert!(text.contains("37.225.XXX.XXX") && !text.contains("74.32"));
    assert!(text.contains("<account>") && !text.to_lowercase().contains("secretacc"));
    assert!(text.contains(r"\Users\<user>\") && !text.contains(&format!(r"\Users\{user}\")));
    assert!(text.starts_with("```") && lines >= 1);
}

/// Every language has every text and tooltip, with the same `{n}` placeholders and line breaks
/// as English, and every `t(n)` / `tip(n)` used in the code exists.
#[test]
fn translations_complete_and_consistent() {
    let v: serde_json::Value = serde_json::from_str(include_str!("../assets/lang.json")).unwrap();
    let langs = v["languages"].as_array().unwrap();
    assert_eq!(langs.len(), 16);
    let en = langs.iter().find(|l| l["name"] == "English").unwrap();
    let ph = |s: &str| {
        let mut p: Vec<String> = regex::Regex::new(r"\{\d+\}").unwrap().find_iter(s).map(|m| m.as_str().to_string()).collect();
        p.sort();
        p
    };
    for table in ["text", "tooltip"] {
        let reference = en[table].as_array().unwrap();
        for l in langs {
            let name = l["name"].as_str().unwrap();
            let t = l[table].as_array().unwrap();
            assert_eq!(t.len(), reference.len(), "{name}.{table}: wrong number of entries");
            for (i, (s, e)) in t.iter().zip(reference).enumerate() {
                let (s, e) = (s.as_str().unwrap(), e.as_str().unwrap());
                assert!(!s.trim().is_empty(), "{name}.{table}[{i}] is empty");
                assert_eq!(ph(s), ph(e), "{name}.{table}[{i}] placeholders differ: {s:?}");
                // Line breaks are structural in the launcher's own texts (e.g. a path on its own
                // line); the original translators split prose freely, so only check ids >= 142.
                if table == "tooltip" || i >= 142 {
                    assert_eq!(s.matches('\n').count(), e.matches('\n').count(), "{name}.{table}[{i}] line breaks differ");
                }
            }
        }
    }
    // All ids referenced by the code exist.
    let texts = en["text"].as_array().unwrap().len();
    let tips = en["tooltip"].as_array().unwrap().len();
    let re = regex::Regex::new(r"\b(t|tip)\((\d+)\)").unwrap();
    for src in [
        include_str!("app.rs"), include_str!("cloud.rs"), include_str!("update.rs"), include_str!("mods.rs"),
        include_str!("game.rs"), include_str!("tray.rs"), include_str!("backup.rs"), include_str!("startup.rs"),
        include_str!("profile.rs"), include_str!("anticheat.rs"), include_str!("lang.rs"), include_str!("hwinfo.rs"),
    ] {
        for c in re.captures_iter(src) {
            let id: usize = c[2].parse().unwrap();
            let max = if &c[1] == "tip" { tips } else { texts };
            assert!(id < max, "{}({id}) does not exist", &c[1]);
        }
    }
}

#[test]
fn relative_time_all_languages() {
    let ago = lang::ago_in;
    assert_eq!(ago(21 * 60, 9), "21 минуту назад");
    assert_eq!(ago(3 * 60, 9), "3 минуты назад");
    assert_eq!(ago(11 * 60, 9), "11 минут назад");
    assert_eq!(ago(2 * 3600, 9), "2 часа назад");
    assert_eq!(ago(60, 2), "před 1 minutou");
    assert_eq!(ago(30, 2), "před 30 sekundami");
    assert_eq!(ago(30, 3), "hace 30 segundos");
    assert_eq!(ago(3600, 4), "il y a 1 heure");
    assert_eq!(ago(120, 5), "2 menit yang lalu");
    assert_eq!(ago(120, 6), "2 minuti fa");
    assert_eq!(ago(120, 7), "prieš 2 min.");
    assert_eq!(ago(7200, 10), "há 2 horas");
    assert_eq!(ago(7200, 12), "2 uur geleden");
    assert_eq!(ago(25 * 60, 13), "acum 25 de minute");
    assert_eq!(ago(5 * 60, 13), "acum 5 minute");
    assert_eq!(ago(3600, 13), "acum 1 oră");
    assert_eq!(ago(45, 14), "45 saniye önce");
    assert_eq!(ago(45, 15), "45 秒前");
    assert_eq!(ago(45, 11), "45 seconds ago");
    // every language gives a non-English answer where it should and never panics
    for lid in 0..=16 {
        for s in [0u64, 7, 61, 3 * 3600] {
            assert!(!ago(s, lid).is_empty());
        }
    }
}

#[test]
fn install_guide_assembles() {
    let html = crate::db::install_guide();
    assert!(!html.contains("{{IMG"), "placeholder left");
    // Each screenshot is inlined exactly once, every language block references all five.
    assert_eq!(html.matches("data:image/png;base64,iVBORw0KGgo").count(), 5);
    for code in ["en", "de", "es", "fr", "pl", "pt-BR", "ru"] {
        assert!(html.contains(&format!("id=\"lang-{code}\"")), "{code}");
        assert!(html.contains(&format!("<option value=\"{code}\">")), "{code}");
        assert!(html.contains(&format!("id=\"{code}-setup\"")), "{code}");
    }
    assert_eq!(html.matches("data-img=").count(), 7 * 5);
    if std::env::var("PP2_GUIDE_DUMP").is_ok() {
        std::fs::write(std::env::temp_dir().join("guide-install.html"), &html).unwrap();
    }
}

#[test]
fn markdown_release_notes() {
    use crate::markdown::{inline, parse, Block, Span};
    let text = "Intro line\r\ncontinues here.\r\n\r\n### Changes\n- **Bold** item with `code`\n  - nested [link](https://example.com/a)\n1. first\n\n---\n> quoted\n```\nraw *text*\n```\n**Full Changelog**: https://github.com/o/r/compare/v1.0...v1.0.1";
    let b = parse(text);
    assert_eq!(b.len(), 9, "{b:#?}");
    assert!(matches!(&b[0], Block::Paragraph(s) if s[0].text == "Intro line continues here."));
    assert!(matches!(&b[1], Block::Heading(3, s) if s[0].text == "Changes"));
    match &b[2] {
        Block::Bullet(0, s) => {
            assert_eq!(s[0], Span { text: "Bold".into(), bold: true, ..Default::default() });
            assert_eq!(s[1].text, " item with ");
            assert!(s[2].code && s[2].text == "code");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(&b[3], Block::Bullet(1, s) if s[1].link.as_deref() == Some("https://example.com/a") && s[1].text == "link"));
    assert!(matches!(&b[4], Block::Numbered(0, n, s) if n == "1." && s[0].text == "first"));
    assert_eq!(b[5], Block::Rule);
    assert!(matches!(&b[6], Block::Quote(s) if s[0].text == "quoted"));
    assert_eq!(b[7], Block::Code(vec!["raw *text*".into()]));
    match &b[8] {
        Block::Paragraph(s) => {
            assert!(s[0].bold && s[0].text == "Full Changelog");
            assert_eq!(s.last().unwrap().link.as_deref(), Some("https://github.com/o/r/compare/v1.0...v1.0.1"));
        }
        other => panic!("{other:?}"),
    }
    // Underscores in names stay, a trailing dot is not part of a URL, unclosed markers do not panic.
    assert_eq!(inline("file_name_here")[0].text, "file_name_here");
    assert_eq!(inline("see https://x.org/a.")[1].link.as_deref(), Some("https://x.org/a"));
    let _ = inline("**unclosed `tick [bracket](");
    let _ = parse("```\nnever closed");
}

#[test]
fn mod_cache_conditional() {
    let _g = MODCACHE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use base64::Engine;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    // Manifest with a 900x600 opaque picture (must become a ≤512 px JPEG thumbnail).
    let img = image::RgbImage::from_fn(900, 600, |x, y| image::Rgb([(x % 255) as u8, (y % 255) as u8, 90]));
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let b64 = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    let body = format!(r#"{{"Modname":"Cache Test","Modversion":"1.2","ProjectName":"CacheTest","ModCreator":"Tester","Modimage":"{b64}","File":[],"Directorys":[]}}"#);

    // Request 1: 200 + ETag. Request 2: 304 if the ETag is sent. Request 3+: 500 (server down).
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(AtomicUsize::new(0));
    let full_bodies = Arc::new(AtomicUsize::new(0));
    {
        let (requests, full_bodies, body) = (requests.clone(), full_bodies.clone(), body.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut etag_sent = false;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if line.to_ascii_lowercase().starts_with("if-none-match:") && line.contains("\"v1\"") {
                        etag_sent = true;
                    }
                }
                let n = requests.fetch_add(1, Ordering::SeqCst);
                let mut out = stream;
                let resp = if n == 0 {
                    full_bodies.fetch_add(1, Ordering::SeqCst);
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                } else if n == 1 && etag_sent {
                    "HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n".to_string()
                } else if n == 1 {
                    "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                } else {
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = out.write_all(resp.as_bytes());
            }
        });
    }
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("pp2test-modcache"));
    let url = format!("http://127.0.0.1:{port}/Tester/CacheTest/Modpack.json");

    // 1st: downloaded, picture stripped from the manifest, thumbnail ≤512 px.
    let (m1, i1) = crate::modcache::fetch(&url, true).expect("first fetch");
    assert_eq!((m1.Modname.as_str(), m1.Modversion.as_str()), ("Cache Test", "1.2"));
    assert!(m1.Modimage.is_empty());
    let i1 = i1.expect("thumbnail");
    assert_eq!(i1.size, [512, 341]);
    // 2nd: the launcher sent the ETag, the server answered 304, data came from disk.
    let (m2, i2) = crate::modcache::fetch(&url, true).expect("second fetch");
    assert_eq!(m2.Modname, "Cache Test");
    assert_eq!(i2.expect("cached thumbnail").size, [512, 341]);
    // 3rd: server error → cached copy instead of a failure.
    let (m3, _) = crate::modcache::fetch(&url, false).expect("offline fetch");
    assert_eq!(m3.Modversion, "1.2");
    assert_eq!(requests.load(Ordering::SeqCst), 3);
    assert_eq!(full_bodies.load(Ordering::SeqCst), 1, "the manifest must be downloaded only once");
    // Cached manifest file is small (no base64 picture inside).
    let cached_json: u64 = std::fs::read_dir(std::env::temp_dir().join("pp2test-modcache"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".json") && !e.file_name().to_string_lossy().ends_with(".meta.json"))
        .map(|e| e.metadata().unwrap().len())
        .sum();
    assert!(cached_json < 1000, "cached manifest is {cached_json} bytes");

    // Transparent pictures stay PNG (JPEG has no alpha).
    let rgba = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(64, 64, image::Rgba([10, 20, 30, 0])));
    assert_eq!(crate::modcache::thumbnail(&rgba).1, "png");
}

#[test]
fn mod_cache_prune() {
    let _g = MODCACHE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Separate keys in the shared test cache dir; only these files are inspected.
    let dir = std::env::temp_dir().join("pp2test-modcache");
    std::fs::create_dir_all(&dir).unwrap();
    for (k, url) in [("prunekeep", "http://x/keep/Modpack.json"), ("prunegone", "http://x/gone/Modpack.json")] {
        std::fs::write(dir.join(format!("{k}.meta.json")), format!(r#"{{"url":"{url}","etag":null,"last_modified":null,"thumb":"jpg"}}"#)).unwrap();
        std::fs::write(dir.join(format!("{k}.json")), "{}").unwrap();
        std::fs::write(dir.join(format!("{k}.jpg")), [0u8; 4]).unwrap();
    }
    let mut keep: std::collections::HashSet<String> = ["http://x/keep/Modpack.json".to_string()].into();
    // Entries of other tests in the same dir must survive too.
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        if let Some(m) = std::fs::read(e.path()).ok().filter(|_| e.file_name().to_string_lossy().ends_with(".meta.json")) {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&m) {
                if let Some(u) = v["url"].as_str() {
                    if !u.contains("/gone/") {
                        keep.insert(u.to_string());
                    }
                }
            }
        }
    }
    crate::modcache::prune(&keep);
    assert!(dir.join("prunekeep.json").is_file() && dir.join("prunekeep.jpg").is_file());
    assert!(!dir.join("prunegone.json").exists() && !dir.join("prunegone.jpg").exists() && !dir.join("prunegone.meta.json").exists());
}

#[test]
fn log_files_dated_and_pruned() {
    let t = crate::winutil::LocalTime { year: 2026, month: 3, day: 7, hour: 9, minute: 5, second: 2 };
    assert_eq!(crate::logger::log_name(&t), "launcher_2026-03-07_09-05-02.log");
    let dir = std::env::temp_dir().join(format!("pp2test-logs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // 25 dated logs (different days and months, so name order = time order) + unrelated files.
    let mut names = Vec::new();
    for i in 0..25u16 {
        let t = crate::winutil::LocalTime { year: 2026, month: 1 + i / 10, day: 1 + i % 10, hour: 12, minute: 0, second: 0 };
        let n = crate::logger::log_name(&t);
        std::fs::write(dir.join(&n), "x").unwrap();
        names.push(n);
    }
    std::fs::write(dir.join("nat.log"), "keep").unwrap();
    std::fs::write(dir.join("notes.txt"), "keep").unwrap();
    assert_eq!(crate::logger::prune_logs(&dir, 20), 5);
    for (i, n) in names.iter().enumerate() {
        assert_eq!(dir.join(n).exists(), i >= 5, "{n}");
    }
    assert!(dir.join("nat.log").exists() && dir.join("notes.txt").exists());
    assert_eq!(crate::logger::prune_logs(&dir, 20), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mod_hotfix_diff() {
    use crate::profile::ModFile;
    let f = |name: &str, path: &str, size: i64, hash: &str| ModFile { FileName: name.into(), FilePath: path.into(), FileSize: size, FileHash: hash.into() };
    let recorded = vec![f("a.bnk", "\\Euro\\Bnk\\a.bnk", 10, "AAAA"), f("b.bnk", "/Euro/Bnk/b.bnk", 20, "bbbb"), f("c.bnk", "Euro/Bnk/c.bnk", 30, "cccc")];
    // a: unchanged + ok, b: unchanged on the server but broken locally (path spelled differently),
    // c: hotfixed (new hash, same version), d: new file in the hotfix.
    let remote = vec![f("a.bnk", "Euro/Bnk/a.bnk", 10, "aaaa"), f("b.bnk", "\\euro\\bnk\\B.bnk", 20, "BBBB"), f("c.bnk", "Euro/Bnk/c.bnk", 30, "c2c2"), f("d.bnk", "Euro/Bnk/d.bnk", 5, "dddd")];
    let d = crate::mods::diff_files(&remote, &recorded, &[true, false, false, false]);
    assert_eq!(d.hotfix, vec!["c.bnk", "d.bnk"]);
    assert_eq!(d.damaged, vec!["b.bnk"]);
    // Everything correct on disk: nothing to do, even though the record of c is outdated.
    assert_eq!(crate::mods::diff_files(&remote, &recorded, &[true; 4]), crate::mods::FileDiff::default());
    // Install without a file record (older launcher): every bad file counts as a server change.
    assert_eq!(crate::mods::diff_files(&remote, &[], &[false, true, true, true]).hotfix, vec!["a.bnk"]);
}


#[test]
fn backup_kind_from_file_name() {
    use crate::backup::{backup_kind, BackupKind};
    assert_eq!(backup_kind("Backup_03.zip"), BackupKind::Auto);
    assert_eq!(backup_kind("Manual_2026-12-08_10-00-00.zip"), BackupKind::Manual);
    assert_eq!(backup_kind("SaveBeforeRestore_2026.zip"), BackupKind::BeforeRestore);
    assert_eq!(backup_kind("SaveBeforeCloudDownload_2026.zip"), BackupKind::BeforeCloud);
    assert_eq!(backup_kind("whatever.zip"), BackupKind::Other);
}

#[test]
fn pending_upload_prompt() {
    use crate::cloud::{pending_prompt, Compare, SyncPrompt};
    let s = |a: &str| a.to_string();
    assert_eq!(pending_prompt("x", &Compare::Same { local: s("a"), cloud: s("a") }), None);
    assert_eq!(
        pending_prompt("x", &Compare::Conflict { local: s("a"), cloud: s("b") }),
        Some(SyncPrompt::PendingConflict { since: s("x") })
    );
    assert_eq!(
        pending_prompt("x", &Compare::LocalNewer { local: s("a"), cloud: s("b") }),
        Some(SyncPrompt::Pending { since: s("x") })
    );
}

#[test]
fn lang_texts_complete() {
    let v: serde_json::Value = serde_json::from_str(include_str!("../assets/lang.json")).unwrap();
    let langs = v["languages"].as_array().unwrap();
    let n = langs[0]["text"].as_array().unwrap().len();
    assert!(n >= 416);
    for l in langs {
        assert_eq!(l["text"].as_array().unwrap().len(), n, "{}", l["name"]);
    }
}
