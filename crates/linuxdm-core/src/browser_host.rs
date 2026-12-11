use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const HOST_NAME: &str = "com.linuxdm.host";
pub const DEFAULT_CHROME_EXTENSION_ID: &str = "egjbcmpjnhmbnibklgmnpaldoodoacmd";
pub const FIREFOX_EXTENSION_ID: &str = "linuxdm@linuxdm.org";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserHostStatus {
    pub id: String,
    pub name: String,
    pub family: String, // "chromium" | "firefox"
    pub detected: bool,
    pub sandboxed_warning: Option<String>,
    pub user_manifest_path: String,
    pub system_manifest_path: String,
    pub installed_user: bool,
    pub installed_system: bool,
}

struct BrowserSpec {
    id: &'static str,
    name: &'static str,
    family: &'static str,
    user_rel_dir: &'static str,
    system_dir: &'static str,
    config_probe_rel: &'static str,
    flatpak_app_id: Option<&'static str>,
    snap_name: Option<&'static str>,
}

const BROWSERS: &[BrowserSpec] = &[
    BrowserSpec {
        id: "chrome",
        name: "Google Chrome",
        family: "chromium",
        user_rel_dir: ".config/google-chrome/NativeMessagingHosts",
        system_dir: "/etc/opt/chrome/native-messaging-hosts",
        config_probe_rel: ".config/google-chrome",
        flatpak_app_id: Some("com.google.Chrome"),
        snap_name: None,
    },
    BrowserSpec {
        id: "chromium",
        name: "Chromium",
        family: "chromium",
        user_rel_dir: ".config/chromium/NativeMessagingHosts",
        system_dir: "/etc/chromium/native-messaging-hosts",
        config_probe_rel: ".config/chromium",
        flatpak_app_id: Some("org.chromium.Chromium"),
        snap_name: Some("chromium"),
    },
    BrowserSpec {
        id: "brave",
        name: "Brave",
        family: "chromium",
        user_rel_dir: ".config/BraveSoftware/Brave-Browser/NativeMessagingHosts",
        system_dir: "/etc/opt/chrome/native-messaging-hosts",
        config_probe_rel: ".config/BraveSoftware/Brave-Browser",
        flatpak_app_id: Some("com.brave.Browser"),
        snap_name: Some("brave"),
    },
    BrowserSpec {
        id: "edge",
        name: "Microsoft Edge",
        family: "chromium",
        user_rel_dir: ".config/microsoft-edge/NativeMessagingHosts",
        system_dir: "/etc/opt/edge/native-messaging-hosts",
        config_probe_rel: ".config/microsoft-edge",
        flatpak_app_id: Some("com.microsoft.Edge"),
        snap_name: None,
    },
    BrowserSpec {
        id: "vivaldi",
        name: "Vivaldi",
        family: "chromium",
        user_rel_dir: ".config/vivaldi/NativeMessagingHosts",
        system_dir: "/etc/opt/chrome/native-messaging-hosts",
        config_probe_rel: ".config/vivaldi",
        flatpak_app_id: Some("com.vivaldi.Vivaldi"),
        snap_name: None,
    },
    BrowserSpec {
        id: "opera",
        name: "Opera",
        family: "chromium",
        user_rel_dir: ".config/opera/NativeMessagingHosts",
        system_dir: "/etc/opt/chrome/native-messaging-hosts",
        config_probe_rel: ".config/opera",
        flatpak_app_id: None,
        snap_name: Some("opera"),
    },
    BrowserSpec {
        id: "firefox",
        name: "Mozilla Firefox",
        family: "firefox",
        user_rel_dir: ".mozilla/native-messaging-hosts",
        system_dir: "/usr/lib/mozilla/native-messaging-hosts",
        config_probe_rel: ".mozilla/firefox",
        flatpak_app_id: Some("org.mozilla.firefox"),
        snap_name: Some("firefox"),
    },
];

pub fn build_chromium_manifest(host_binary: &Path, allowed_extension_ids: &[String]) -> serde_json::Value {
    let origins: Vec<String> = if allowed_extension_ids.is_empty() {
        vec![format!("chrome-extension://{DEFAULT_CHROME_EXTENSION_ID}/")]
    } else {
        allowed_extension_ids
            .iter()
            .map(|id| {
                let trimmed = id.trim().trim_start_matches("chrome-extension://").trim_end_matches('/');
                format!("chrome-extension://{trimmed}/")
            })
            .collect()
    };

    serde_json::json!({
        "name": HOST_NAME,
        "description": "LinuxDM browser integration",
        "path": host_binary.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": origins
    })
}

pub fn build_firefox_manifest(host_binary: &Path) -> serde_json::Value {
    serde_json::json!({
        "name": HOST_NAME,
        "description": "LinuxDM browser integration",
        "path": host_binary.to_string_lossy(),
        "type": "stdio",
        "allowed_extensions": [FIREFOX_EXTENSION_ID]
    })
}

/// Detect installed browsers, sandbox warnings (Flatpak/Snap), and native host manifest status (SET-06).
pub fn detect_browser_hosts() -> Vec<BrowserHostStatus> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
    let filename = format!("{HOST_NAME}.json");

    BROWSERS
        .iter()
        .map(|b| {
            let user_manifest = home.join(b.user_rel_dir).join(&filename);
            let sys_manifest = PathBuf::from(b.system_dir).join(&filename);
            let config_exists = home.join(b.config_probe_rel).exists();

            let mut sandboxed_warning = None;
            if let Some(fp_id) = b.flatpak_app_id {
                if home.join(".var/app").join(fp_id).exists() {
                    sandboxed_warning = Some(format!(
                        "Detected Flatpak {name} ({fp_id}). Sandboxed browsers restrict native messaging hosts.",
                        name = b.name
                    ));
                }
            }
            if sandboxed_warning.is_none() {
                if let Some(snap) = b.snap_name {
                    if home.join("snap").join(snap).exists() {
                        sandboxed_warning = Some(format!(
                            "Detected Snap {name}. Sandboxed Snap browsers may require portal native messaging support.",
                            name = b.name
                        ));
                    }
                }
            }

            BrowserHostStatus {
                id: b.id.to_string(),
                name: b.name.to_string(),
                family: b.family.to_string(),
                detected: config_exists || sandboxed_warning.is_some(),
                sandboxed_warning,
                user_manifest_path: user_manifest.to_string_lossy().to_string(),
                system_manifest_path: sys_manifest.to_string_lossy().to_string(),
                installed_user: user_manifest.exists(),
                installed_system: sys_manifest.exists(),
            }
        })
        .collect()
}

/// Install or repair per-user native messaging host manifests for the requested browser IDs
/// (or all detected browsers if `browser_ids` is empty).
pub fn install_user_manifests(
    host_binary: &Path,
    browser_ids: &[String],
    extension_ids: &[String],
) -> Result<Vec<PathBuf>> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
    let filename = format!("{HOST_NAME}.json");
    let mut written = Vec::new();

    for b in BROWSERS {
        let should_install = if browser_ids.is_empty() {
            home.join(b.config_probe_rel).exists() || b.id == "chrome" || b.id == "chromium"
        } else {
            browser_ids.iter().any(|id| id.eq_ignore_ascii_case(b.id))
        };

        if !should_install {
            continue;
        }

        let dir = home.join(b.user_rel_dir);
        fs::create_dir_all(&dir)?;
        let path = dir.join(&filename);
        let manifest = if b.family == "firefox" {
            build_firefox_manifest(host_binary)
        } else {
            build_chromium_manifest(host_binary, extension_ids)
        };
        let content = serde_json::to_string_pretty(&manifest)?;
        fs::write(&path, format!("{content}\n"))?;
        written.push(path);
    }

    Ok(written)
}

/// Manage XDG autostart desktop entry at `~/.config/autostart/linuxdm.desktop` (SET-03).
pub fn set_autostart(enabled: bool, exec_path: &Path) -> Result<PathBuf> {
    let config_dir = dirs::config_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp")).join(".config"));
    let autostart_dir = config_dir.join("autostart");
    let desktop_path = autostart_dir.join("linuxdm.desktop");

    if enabled {
        fs::create_dir_all(&autostart_dir)?;
        let entry = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=LinuxDM\n\
             Comment=Linux Download Manager\n\
             Exec={} --background\n\
             Icon=linuxdm\n\
             Terminal=false\n\
             Categories=Network;FileTransfer;\n\
             X-GNOME-Autostart-enabled=true\n",
            exec_path.to_string_lossy()
        );
        fs::write(&desktop_path, entry)?;
    } else if desktop_path.exists() {
        let _ = fs::remove_file(&desktop_path);
    }

    Ok(desktop_path)
}
