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

#[cfg(not(windows))]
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

#[cfg(not(windows))]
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

/// Detect installed browsers, sandbox warnings (Flatpak/Snap on Linux), and native host status (SET-06).
#[cfg(not(windows))]
pub fn detect_browser_hosts() -> Vec<BrowserHostStatus> {
    let home = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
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
#[cfg(not(windows))]
pub fn install_user_manifests(
    host_binary: &Path,
    browser_ids: &[String],
    extension_ids: &[String],
) -> Result<Vec<PathBuf>> {
    let home = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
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
#[cfg(not(windows))]
pub fn set_autostart(enabled: bool, exec_path: &Path) -> Result<PathBuf> {
    let config_dir = dirs::config_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(std::env::temp_dir).join(".config"));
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

#[cfg(windows)]
mod win {
    use super::*;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    struct WinBrowserSpec {
        id: &'static str,
        name: &'static str,
        family: &'static str,
        reg_subkey: &'static str,
        vendor_key: &'static str,
        local_data_rel: Option<&'static str>,
        roaming_data_rel: Option<&'static str>,
    }

    const WIN_BROWSERS: &[WinBrowserSpec] = &[
        WinBrowserSpec {
            id: "chrome",
            name: "Google Chrome",
            family: "chromium",
            reg_subkey: r"Software\Google\Chrome\NativeMessagingHosts\com.linuxdm.host",
            vendor_key: r"Software\Google\Chrome",
            local_data_rel: Some(r"Google\Chrome\User Data"),
            roaming_data_rel: None,
        },
        WinBrowserSpec {
            id: "chromium",
            name: "Chromium",
            family: "chromium",
            reg_subkey: r"Software\Chromium\NativeMessagingHosts\com.linuxdm.host",
            vendor_key: r"Software\Chromium",
            local_data_rel: Some(r"Chromium\User Data"),
            roaming_data_rel: None,
        },
        WinBrowserSpec {
            id: "brave",
            name: "Brave",
            family: "chromium",
            reg_subkey: r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.linuxdm.host",
            vendor_key: r"Software\BraveSoftware\Brave-Browser",
            local_data_rel: Some(r"BraveSoftware\Brave-Browser\User Data"),
            roaming_data_rel: None,
        },
        WinBrowserSpec {
            id: "edge",
            name: "Microsoft Edge",
            family: "chromium",
            reg_subkey: r"Software\Microsoft\Edge\NativeMessagingHosts\com.linuxdm.host",
            vendor_key: r"Software\Microsoft\Edge",
            local_data_rel: Some(r"Microsoft\Edge\User Data"),
            roaming_data_rel: None,
        },
        WinBrowserSpec {
            id: "vivaldi",
            name: "Vivaldi",
            family: "chromium",
            reg_subkey: r"Software\Vivaldi\NativeMessagingHosts\com.linuxdm.host",
            vendor_key: r"Software\Vivaldi",
            local_data_rel: Some(r"Vivaldi\User Data"),
            roaming_data_rel: None,
        },
        WinBrowserSpec {
            id: "opera",
            name: "Opera",
            family: "chromium",
            reg_subkey: r"Software\Opera Software\NativeMessagingHosts\com.linuxdm.host",
            vendor_key: r"Software\Opera Software",
            local_data_rel: None,
            roaming_data_rel: Some(r"Opera Software\Opera Stable"),
        },
        WinBrowserSpec {
            id: "firefox",
            name: "Mozilla Firefox",
            family: "firefox",
            reg_subkey: r"Software\Mozilla\NativeMessagingHosts\com.linuxdm.host",
            vendor_key: r"Software\Mozilla\Mozilla Firefox",
            local_data_rel: None,
            roaming_data_rel: Some(r"Mozilla\Firefox"),
        },
    ];

    fn manifest_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("linuxdm")
            .join("native-messaging")
    }

    fn reg_manifest_exists(hive: winreg::HKEY, subkey: &str) -> bool {
        let root = RegKey::predef(hive);
        let Ok(key) = root.open_subkey(subkey) else {
            return false;
        };
        let Ok(path_str) = key.get_value::<String, _>("") else {
            return false;
        };
        !path_str.trim().is_empty() && Path::new(path_str.trim()).is_file()
    }

    fn browser_detected(b: &WinBrowserSpec) -> bool {
        if let Some(rel) = b.local_data_rel {
            if dirs::data_local_dir().is_some_and(|d| d.join(rel).exists()) {
                return true;
            }
        }
        if let Some(rel) = b.roaming_data_rel {
            if dirs::data_dir().is_some_and(|d| d.join(rel).exists()) {
                return true;
            }
        }
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(b.vendor_key).is_ok()
            || RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(b.vendor_key).is_ok()
    }

    pub fn detect_browser_hosts() -> Vec<BrowserHostStatus> {
        let dir = manifest_dir();
        WIN_BROWSERS
            .iter()
            .map(|b| {
                let manifest_file = if b.family == "firefox" {
                    dir.join(format!("{HOST_NAME}.firefox.json"))
                } else {
                    dir.join(format!("{HOST_NAME}.chromium.json"))
                };
                BrowserHostStatus {
                    id: b.id.to_string(),
                    name: b.name.to_string(),
                    family: b.family.to_string(),
                    detected: browser_detected(b),
                    sandboxed_warning: None,
                    user_manifest_path: manifest_file.to_string_lossy().to_string(),
                    system_manifest_path: format!(r"HKLM\{}", b.reg_subkey),
                    installed_user: reg_manifest_exists(HKEY_CURRENT_USER, b.reg_subkey),
                    installed_system: reg_manifest_exists(HKEY_LOCAL_MACHINE, b.reg_subkey),
                }
            })
            .collect()
    }

    pub fn install_user_manifests(
        host_binary: &Path,
        browser_ids: &[String],
        extension_ids: &[String],
    ) -> Result<Vec<PathBuf>> {
        let dir = manifest_dir();
        fs::create_dir_all(&dir)?;

        let chromium_path = dir.join(format!("{HOST_NAME}.chromium.json"));
        let firefox_path = dir.join(format!("{HOST_NAME}.firefox.json"));
        let mut wrote_chromium = false;
        let mut wrote_firefox = false;
        let mut written = Vec::new();
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);

        for b in WIN_BROWSERS {
            let should_install = if browser_ids.is_empty() {
                browser_detected(b) || b.id == "chrome" || b.id == "edge"
            } else {
                browser_ids.iter().any(|id| id.eq_ignore_ascii_case(b.id))
            };
            if !should_install {
                continue;
            }

            let target_manifest = if b.family == "firefox" {
                if !wrote_firefox {
                    let content = serde_json::to_string_pretty(&build_firefox_manifest(host_binary))?;
                    fs::write(&firefox_path, format!("{content}\n"))?;
                    wrote_firefox = true;
                }
                &firefox_path
            } else {
                if !wrote_chromium {
                    let content = serde_json::to_string_pretty(&build_chromium_manifest(
                        host_binary,
                        extension_ids,
                    ))?;
                    fs::write(&chromium_path, format!("{content}\n"))?;
                    wrote_chromium = true;
                }
                &chromium_path
            };

            let (key, _) = hkcu.create_subkey(b.reg_subkey)?;
            key.set_value("", &target_manifest.to_string_lossy().as_ref())?;
            written.push(target_manifest.clone());
        }

        Ok(written)
    }

    pub fn set_autostart(enabled: bool, exec_path: &Path) -> Result<PathBuf> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let run_subkey = r"Software\Microsoft\Windows\CurrentVersion\Run";
        if enabled {
            let (key, _) = hkcu.create_subkey(run_subkey)?;
            let cmd = format!("\"{}\" --background", exec_path.to_string_lossy());
            key.set_value("LinuxDM", &cmd)?;
        } else if let Ok(key) = hkcu.open_subkey_with_flags(run_subkey, winreg::enums::KEY_SET_VALUE)
        {
            let _ = key.delete_value("LinuxDM");
        }
        Ok(PathBuf::from(format!(r"HKCU\{run_subkey}\LinuxDM")))
    }
}

#[cfg(windows)]
pub use win::{detect_browser_hosts, install_user_manifests, set_autostart};
