//! Windows toast notifications (shown by Windows and kept in the notification centre) with
//! the launcher's own name and icon. Unpackaged apps register their name/icon under
//! `HKCU\Software\Classes\AppUserModelId\<id>`; the toast is sent with that id.

use std::sync::OnceLock;
use tauri_winrt_notification::{Duration, Toast};

const APP_ID: &str = "ProjectParadise2.Uplauncher";

/// Registers the display name and icon once per start; false if that failed.
fn register() -> bool {
    static DONE: OnceLock<bool> = OnceLock::new();
    *DONE.get_or_init(|| {
        let icon = dirs::data_local_dir().map(|d| d.join("PP2").join("notification.png"));
        if let Some(icon) = &icon {
            let _ = std::fs::create_dir_all(icon.parent().unwrap_or(icon));
            let _ = std::fs::write(icon, crate::constants::LOGO_PNG);
        }
        use winreg::enums::HKEY_CURRENT_USER;
        let key = winreg::RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
        match key {
            Ok((k, _)) => {
                let _ = k.set_value("DisplayName", &"Project Paradise 2");
                if let Some(icon) = icon.filter(|i| i.is_file()) {
                    let _ = k.set_value("IconUri", &icon.to_string_lossy().to_string());
                }
                true
            }
            Err(e) => {
                crate::error!("Notification registration failed: {e}");
                false
            }
        }
    })
}

/// Shows a notification in the background; clicking it brings the launcher back.
pub fn show(title: String, text: String) {
    std::thread::spawn(move || {
        if !register() {
            return;
        }
        let r = Toast::new(APP_ID)
            .title(&title)
            .text1(&text)
            .duration(Duration::Short)
            .on_activated(|_| {
                crate::winutil::show_launcher();
                Ok(())
            })
            .show();
        if let Err(e) = r {
            crate::error!("Notification could not be shown: {e:?}");
        }
    });
}

/// "The launcher is in the system tray – the game keeps running."
pub fn tray_hidden() {
    show(crate::lang::t(282), crate::lang::t(283));
}
