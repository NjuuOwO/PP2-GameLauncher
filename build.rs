use embed_manifest::manifest::{DpiAwareness, ExecutionLevel};
use embed_manifest::{embed_manifest, new_manifest};

fn main() {
    // Same manifest semantics as the original app.manifest: the launcher writes HKLM keys
    // and the hosts file, so it asks for the highest available rights.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest(
            new_manifest("ProjectParadise2.Uplauncher")
                .requested_execution_level(ExecutionLevel::HighestAvailable)
                .dpi_awareness(DpiAwareness::PerMonitorV2),
        )
        .expect("unable to embed manifest");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
