use ksni::menu::StandardItem;
use ksni::{MenuItem, ToolTip, Tray, TrayService};
use linuxdm_core::DownloadManager;
use std::sync::Arc;
use tauri::{AppHandle, Manager};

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
        if let Some(win) = self.app.get_webview_window("main") {
            let _ = win.show();
            let _ = win.unminimize();
            let _ = win.set_focus();
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Show LinuxDM".into(),
                activate: Box::new(|this: &mut Self| {
                    if let Some(win) = this.app.get_webview_window("main") {
                        let _ = win.show();
                        let _ = win.unminimize();
                        let _ = win.set_focus();
                    }
                }),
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

pub fn spawn_tray(app: AppHandle, manager: Arc<DownloadManager>) -> Option<ksni::Handle<LinuxDmTray>> {
    let tray = LinuxDmTray {
        app,
        manager,
        speed_bps: 0,
        active_count: 0,
    };
    let service = TrayService::new(tray);
    let handle = service.handle();
    service.spawn();
    Some(handle)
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
