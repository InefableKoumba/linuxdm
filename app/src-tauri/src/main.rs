#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod tray;

use commands::AppState;
use linuxdm_core::db::{default_db_path, Database};
use linuxdm_core::ipc::{default_socket_path, IpcServer};
use linuxdm_core::models::EngineEvent;
use linuxdm_core::system::{send_desktop_notification, spawn_system_watchers};
use linuxdm_core::DownloadManager;
use tauri::{Emitter, Manager, WindowEvent};
use tracing::{error, info};

fn main() {
    linuxdm_core::logging::init_logging("linuxdm-app", cfg!(debug_assertions));

    let start_in_background = std::env::args().any(|a| a == "--background");
    let db_path = default_db_path();
    let socket_path = default_socket_path();

    let rt = tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");

    let db = Database::open(&db_path).expect("Failed to open LinuxDM database");
    let manager = rt
        .block_on(async { DownloadManager::new(db) })
        .expect("Failed to initialize DownloadManager");

    // Start system D-Bus watchers (sleep/wake, NetworkManager) and Unix socket IPC server
    let _ipc_guard = rt.block_on(async {
        spawn_system_watchers(manager.clone());
        match IpcServer::bind_and_spawn(socket_path.clone(), manager.clone(), true) {
            Ok(srv) => Some(srv),
            Err(e) => {
                error!(error = %e, "Failed to bind IPC Unix socket");
                None
            }
        }
    });

    let mgr_for_setup = manager.clone();
    let mgr_for_close = manager.clone();
    let rt_handle = rt.handle().clone();

    tauri::Builder::default()
        .manage(AppState {
            manager: manager.clone(),
        })
        .setup(move |app| {
            let app_handle = app.handle().clone();

            if start_in_background {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }

            // Spawn StatusNotifierItem tray icon (UI-06)
            let tray_handle = tray::spawn_tray(app_handle.clone(), mgr_for_setup.clone());

            // Forward core engine events to UI + Tray + Freedesktop Notifications
            let mut rx = mgr_for_setup.subscribe_events();
            let emit_handle = app_handle.clone();
            rt_handle.spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(event) => {
                            match &event {
                                EngineEvent::TotalSpeed {
                                    speed_bps,
                                    active_count,
                                } => {
                                    if let Some(ref th) = tray_handle {
                                        let bps = *speed_bps;
                                        let cnt = *active_count;
                                        th.update(move |t| {
                                            t.speed_bps = bps;
                                            t.active_count = cnt;
                                        });
                                    }
                                }
                                EngineEvent::DownloadFinished { download } => {
                                    let dest = download.destination_path();
                                    send_desktop_notification(
                                        "Download Complete",
                                        &download.file_name,
                                        Some(&dest.to_string_lossy()),
                                    )
                                    .await;
                                }
                                EngineEvent::DownloadError { download, message } => {
                                    send_desktop_notification(
                                        "Download Error",
                                        &format!("{}: {}", download.file_name, message),
                                        None,
                                    )
                                    .await;
                                }
                                EngineEvent::PromptNewDownload { .. }
                                | EngineEvent::PromptBatchPicker { .. } => {
                                    // Bring main window to foreground when browser captures a link
                                    if let Some(win) = emit_handle.get_webview_window("main") {
                                        let _ = win.show();
                                        let _ = win.unminimize();
                                        let _ = win.set_focus();
                                    }
                                }
                                _ => {}
                            }

                            let _ = emit_handle.emit("linuxdm://event", &event);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            info!("LinuxDM desktop app initialized");
            Ok(())
        })
        .on_window_event(move |window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let settings = mgr_for_close.get_settings();
                if settings.close_to_tray {
                    // UI-06: Closing window keeps app running in the tray
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    let _ = mgr_for_close.pause_all();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_downloads,
            commands::get_download,
            commands::get_segments,
            commands::probe_download_url,
            commands::probe_stream,
            commands::add_download,
            commands::add_batch_downloads,
            commands::pause_download,
            commands::resume_download,
            commands::restart_download,
            commands::delete_download,
            commands::refresh_address,
            commands::pause_all,
            commands::resume_all,
            commands::set_global_speed_limit,
            commands::set_download_speed_limit,
            commands::list_queues,
            commands::create_queue,
            commands::update_queue,
            commands::delete_queue,
            commands::reorder_queue,
            commands::start_queue,
            commands::stop_queue,
            commands::get_settings,
            commands::save_settings,
            commands::export_bundle,
            commands::import_bundle,
            commands::get_browser_hosts,
            commands::install_browser_hosts,
            commands::get_ytdlp_status,
            commands::install_ytdlp,
            commands::open_file,
            commands::open_containing_folder,
            commands::execute_queue_action,
        ])
        .run(tauri::generate_context!())
        .expect("Error while running LinuxDM Tauri application");
}
