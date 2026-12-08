use embed_manifest::manifest::{DpiAwareness, ExecutionLevel};
use embed_manifest::{embed_manifest, new_manifest};

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // Same manifest semantics as the original app.manifest: the launcher writes HKLM keys
        // and the hosts file, so it asks for the highest available rights.
        embed_manifest(
            new_manifest("ProjectParadise2.Uplauncher")
                .requested_execution_level(ExecutionLevel::HighestAvailable)
                .dpi_awareness(DpiAwareness::PerMonitorV2),
        )
        .expect("unable to embed manifest");
        resources();
    }
    println!("cargo:rustc-env=PP2_BUILD_DATE={}", build_date());
    // Any source change rebuilds, so the date is that of the build that contains the change.
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
}

/// Exe icon (shown by Explorer, the taskbar pin and shortcuts) and version information.
fn resources() {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let icon = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets").join("icon.ico");
    let version = env!("CARGO_PKG_VERSION");
    let mut parts: Vec<u16> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    parts.resize(4, 0);
    let comma = parts.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {comma}
PRODUCTVERSION {comma}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Project Paradise 2"
      VALUE "FileDescription", "Project Paradise 2 Launcher"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "Uplauncher"
      VALUE "OriginalFilename", "Uplauncher.exe"
      VALUE "ProductName", "Project Paradise 2 Launcher"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon.display().to_string().replace('\\', "/"),
    );
    let rc_path = out.join("uplauncher.rc");
    std::fs::write(&rc_path, rc).expect("write uplauncher.rc");
    embed_resource::compile(&rc_path, embed_resource::NONE).manifest_optional().expect("compile resources");
}

/// Today's date (UTC) as YYYY-MM-DD, without extra crates (civil-from-days).
fn build_date() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}
