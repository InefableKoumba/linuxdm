use crate::manager::DownloadManager;
use crate::models::OnCompleteAction;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::sync::Arc;
use tracing::{debug, info, warn};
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
