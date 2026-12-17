use crate::manager::DownloadManager;
use crate::models::OnCompleteAction;
use std::sync::Arc;
#[cfg(unix)]
use tracing::{debug, info, warn};
#[cfg(windows)]
use tracing::{debug, info};

#[cfg(unix)]
mod imp {
    use super::*;
    use futures_util::StreamExt;
    use std::collections::HashMap;
    use zbus::zvariant::Value;

    /// Send a Freedesktop D-Bus desktop notification (`org.freedesktop.Notifications`) (UI-08).
    /// Gracefully no-ops if no session D-Bus daemon is available.
    pub async fn send_desktop_notification(title: &str, body: &str, open_target: Option<&str>) {
        let Ok(conn) = zbus::Connection::session().await else {
            debug!("No session D-Bus available; skipping desktop notification");
            return;
        };

        let actions: Vec<&str> = if open_target.is_some() {
            vec!["open", "Open"]
        } else {
            vec![]
        };
        let hints: HashMap<&str, Value<'_>> = HashMap::new();

        let res = conn
            .call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &("LinuxDM", 0u32, "linuxdm", title, body, actions, hints, 5000i32),
            )
            .await;

        if let Err(e) = res {
            debug!(error = %e, "Failed to send freedesktop notification");
        }
    }

    /// Trigger systemd-logind Suspend or PowerOff via D-Bus (Q-04).
    pub async fn execute_power_action(action: OnCompleteAction) -> crate::error::Result<()> {
        let method = match action {
            OnCompleteAction::Suspend => "Suspend",
            OnCompleteAction::Shutdown => "PowerOff",
            _ => return Ok(()),
        };

        let conn = zbus::Connection::system()
            .await
            .map_err(|e| crate::error::LinuxDmError::Internal(format!("System D-Bus unavailable: {e}")))?;

        conn.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            method,
            &(false,),
        )
        .await
        .map_err(|e| crate::error::LinuxDmError::Internal(format!("logind {method} failed: {e}")))?;

        Ok(())
    }

    /// Spawn background D-Bus watchers for logind `PrepareForSleep` and NetworkManager
    /// connectivity state changes (ENG-18). Gracefully exits if system bus is unavailable.
    pub fn spawn_system_watchers(manager: Arc<DownloadManager>) {
        // Watcher 1: systemd-logind PrepareForSleep(bool)
        let mgr_sleep = manager.clone();
        tokio::spawn(async move {
            let Ok(conn) = zbus::Connection::system().await else {
                debug!("System D-Bus unavailable; skipping logind sleep watcher");
                return;
            };

            let Ok(proxy) = zbus::Proxy::new(
                &conn,
                "org.freedesktop.login1",
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
            )
            .await
            else {
                return;
            };

            let Ok(mut stream) = proxy.receive_signal("PrepareForSleep").await else {
                return;
            };

            info!("Listening to systemd-logind PrepareForSleep signals");
            while let Some(signal) = stream.next().await {
                if let Ok(going_to_sleep) = signal.body().deserialize::<bool>() {
                    if going_to_sleep {
                        mgr_sleep.handle_network_or_sleep_pause("system-suspend");
                    } else {
                        // Brief delay after wake for Wi-Fi/DHCP to come back up
                        let mgr_w = mgr_sleep.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                            mgr_w.handle_network_or_sleep_resume("system-wake");
                        });
                    }
                }
            }
        });

        // Watcher 2: NetworkManager StateChanged(u32)
        // NM_STATE_CONNECTED_GLOBAL = 70, NM_STATE_CONNECTED_SITE = 60, NM_STATE_CONNECTED_LOCAL = 50
        let mgr_net = manager;
        tokio::spawn(async move {
            let Ok(conn) = zbus::Connection::system().await else {
                debug!("System D-Bus unavailable; skipping NetworkManager watcher");
                return;
            };

            let Ok(proxy) = zbus::Proxy::new(
                &conn,
                "org.freedesktop.NetworkManager",
                "/org/freedesktop/NetworkManager",
                "org.freedesktop.NetworkManager",
            )
            .await
            else {
                return;
            };

            let Ok(mut stream) = proxy.receive_signal("StateChanged").await else {
                return;
            };

            info!("Listening to NetworkManager StateChanged signals");
            while let Some(signal) = stream.next().await {
                if let Ok(state) = signal.body().deserialize::<u32>() {
                    if state < 50 {
                        warn!(nm_state = state, "Network connectivity lost");
                        mgr_net.handle_network_or_sleep_pause("network-offline");
                    } else if state >= 60 {
                        info!(nm_state = state, "Network connectivity restored");
                        mgr_net.handle_network_or_sleep_resume("network-online");
                    }
                }
            }
        });
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::time::{Duration, Instant, SystemTime};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// Show a non-blocking Windows toast notification using WinRT via hidden PowerShell.
    /// Text is passed through environment variables so untrusted titles/filenames are never interpolated.
    pub async fn send_desktop_notification(title: &str, body: &str, _open_target: Option<&str>) {
        let script = r#"
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml('<toast><visual><binding template="ToastText02"><text id="1"></text><text id="2"></text></binding></visual></toast>')
$nodes = $xml.GetElementsByTagName('text')
$nodes.Item(0).AppendChild($xml.CreateTextNode($env:LINUXDM_TOAST_TITLE)) | Out-Null
$nodes.Item(1).AppendChild($xml.CreateTextNode($env:LINUXDM_TOAST_BODY)) | Out-Null
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('org.linuxdm.app').Show($toast)
"#;
        let mut cmd = tokio::process::Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
            .env("LINUXDM_TOAST_TITLE", title)
            .env("LINUXDM_TOAST_BODY", body)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if let Err(e) = cmd.spawn() {
            debug!(error = %e, "Could not spawn Windows toast notification");
        }
    }

    /// Trigger Windows Suspend (`SetSuspendState`) or Shutdown (`shutdown.exe /s /t 0`) (Q-04).
    pub async fn execute_power_action(action: OnCompleteAction) -> crate::error::Result<()> {
        match action {
            OnCompleteAction::Suspend => {
                let ok = unsafe { windows_sys::Win32::System::Power::SetSuspendState(0, 0, 0) };
                if ok == 0 {
                    return Err(crate::error::LinuxDmError::Io(std::io::Error::last_os_error()));
                }
                Ok(())
            }
            OnCompleteAction::Shutdown => {
                let status = tokio::process::Command::new("shutdown.exe")
                    .args(["/s", "/t", "0"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status()
                    .await?;
                if !status.success() {
                    return Err(crate::error::LinuxDmError::Internal(
                        "Windows shutdown command failed".into(),
                    ));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Detect system sleep/wake transitions on Windows via monotonic vs wall-clock delta so
    /// paused/interrupted transfers recover promptly after waking up (ENG-18).
    pub fn spawn_system_watchers(manager: Arc<DownloadManager>) {
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(5));
            let mut last_mono = Instant::now();
            let mut last_wall = SystemTime::now();
            ticker.tick().await;
            loop {
                ticker.tick().await;
                let now_mono = Instant::now();
                let now_wall = SystemTime::now();
                let mono_dt = now_mono.duration_since(last_mono);
                let wall_dt = now_wall.duration_since(last_wall).unwrap_or(mono_dt);
                last_mono = now_mono;
                last_wall = now_wall;

                if wall_dt > mono_dt + Duration::from_secs(15) {
                    info!("Detected Windows wake from sleep; resuming transfers");
                    let mgr = manager.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        mgr.handle_network_or_sleep_resume("system-wake");
                    });
                }
            }
        });
    }
}

pub use imp::{execute_power_action, send_desktop_notification, spawn_system_watchers};
