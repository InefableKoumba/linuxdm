use linuxdm_core::DownloadManager;
use std::sync::Arc;
use tauri::{AppHandle, Manager};

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn format_speed(bps: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB"];
    let mut v = bps as f64;
    let mut idx = 0;
    while v >= 1024.0 && idx + 1 < UNITS.len() {
        v /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bps} B")
    } else {
        format!("{v:.1} {}", UNITS[idx])
    }
}

#[cfg(not(target_os = "linux"))]
fn tooltip_summary(speed_bps: u64, active_count: usize) -> String {
    if active_count > 0 {
        format!(
            "LinuxDM — {} active {} • {}/s",
            active_count,
            if active_count == 1 { "download" } else { "downloads" },
            format_speed(speed_bps)
        )
    } else {
        "LinuxDM — Idle".into()
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use ksni::menu::StandardItem;
    use ksni::{MenuItem, ToolTip, Tray, TrayService};

    pub struct LinuxDmTray {
        pub app: AppHandle,
        pub manager: Arc<DownloadManager>,
        pub speed_bps: u64,
        pub active_count: usize,
    }

    impl Tray for LinuxDmTray {
        fn id(&self) -> String {
            "org.linuxdm.app".into()
        }

        fn icon_name(&self) -> String {
            if self.active_count > 0 {
                "folder-download".into()
            } else {
                "emblem-downloads".into()
            }
        }

        fn title(&self) -> String {
            if self.active_count > 0 {
                format!("LinuxDM — {}/s", format_speed(self.speed_bps))
            } else {
                "LinuxDM".into()
            }
        }

        fn tool_tip(&self) -> ToolTip {
            let description = if self.active_count > 0 {
                format!(
                    "{} active download(s) • {}/s",
                    self.active_count,
                    format_speed(self.speed_bps)
                )
            } else {
                "Idle — ready to capture downloads".into()
            };
            ToolTip {
                icon_name: self.icon_name(),
                icon_pixmap: vec![],
                title: "LinuxDM".into(),
                description,
            }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            show_main_window(&self.app);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            vec![
                StandardItem {
                    label: "Show LinuxDM".into(),
                    activate: Box::new(|this: &mut Self| show_main_window(&this.app)),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Pause All Downloads".into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.manager.pause_all();
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Resume All Downloads".into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.manager.resume_all();
                    }),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Quit LinuxDM".into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.manager.pause_all();
                        this.app.exit(0);
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    pub struct TrayHandle(ksni::Handle<LinuxDmTray>);

    impl TrayHandle {
        pub fn update_status(&self, speed_bps: u64, active_count: usize) {
            self.0.update(move |t| {
                t.speed_bps = speed_bps;
                t.active_count = active_count;
            });
        }
    }

    pub fn spawn_tray(app: AppHandle, manager: Arc<DownloadManager>) -> Option<TrayHandle> {
        let tray = LinuxDmTray {
            app,
            manager,
            speed_bps: 0,
            active_count: 0,
        };
        let service = TrayService::new(tray);
        let handle = service.handle();
        service.spawn();
        Some(TrayHandle(handle))
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::*;
    use tauri::image::Image;
    use tauri::menu::MenuBuilder;
    use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
    use tracing::warn;

    pub struct TrayHandle(TrayIcon);

    impl TrayHandle {
        pub fn update_status(&self, speed_bps: u64, active_count: usize) {
            let tip = tooltip_summary(speed_bps, active_count);
            let _ = self.0.set_tooltip(Some(tip));
        }
    }

    pub fn spawn_tray(app: AppHandle, manager: Arc<DownloadManager>) -> Option<TrayHandle> {
        let menu = match MenuBuilder::new(&app)
            .text("show", "Show LinuxDM")
            .separator()
            .text("pause_all", "Pause All Downloads")
            .text("resume_all", "Resume All Downloads")
            .separator()
            .text("quit", "Quit LinuxDM")
            .build()
        {
            Ok(m) => m,
            Err(e) => {
                warn!(error = %e, "Failed to build tray menu");
                return None;
            }
        };

        let mgr_menu = manager.clone();
        let mut builder = TrayIconBuilder::with_id("linuxdm-tray")
            .menu(&menu)
            .tooltip(tooltip_summary(0, 0))
            .show_menu_on_left_click(false)
            .on_menu_event(move |app_handle, event| match event.id().as_ref() {
                "show" => show_main_window(app_handle),
                "pause_all" => {
                    let _ = mgr_menu.pause_all();
                }
                "resume_all" => {
                    let _ = mgr_menu.resume_all();
                }
                "quit" => {
                    let _ = mgr_menu.pause_all();
                    app_handle.exit(0);
                }
                _ => {}
            })
            .on_tray_icon_event(|tray, event| match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => show_main_window(tray.app_handle()),
                _ => {}
            });

        if let Some(icon) = app.default_window_icon().cloned() {
            builder = builder.icon(icon);
        } else if let Ok(icon) = Image::from_bytes(include_bytes!("../icons/32x32.png")) {
            builder = builder.icon(icon);
        }

        match builder.build(&app) {
            Ok(icon) => Some(TrayHandle(icon)),
            Err(e) => {
                warn!(error = %e, "Failed to create system tray icon");
                None
            }
        }
    }
}

pub use imp::spawn_tray;
