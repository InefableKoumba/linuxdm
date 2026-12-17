use linuxdm_core::browser_host::{
    detect_browser_hosts, install_user_manifests, set_autostart, BrowserHostStatus,
};
use linuxdm_core::extract::YtdlpStatus;
use linuxdm_core::models::{
    AddDownloadRequest, AppSettings, Download, ExportBundle, OnCompleteAction, ProbeResult, Queue,
    RefreshLinkRequest, ScheduleConfig, Segment, StreamInfo,
};
use linuxdm_core::system::execute_power_action;
use linuxdm_core::DownloadManager;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use tauri::{AppHandle, State};

pub struct AppState {
    pub manager: Arc<DownloadManager>,
}

type CmdResult<T> = std::result::Result<T, String>;

fn map_err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[tauri::command]
pub fn list_downloads(state: State<'_, AppState>) -> CmdResult<Vec<Download>> {
    state.manager.list_downloads().map_err(map_err)
}

#[tauri::command]
pub fn get_download(state: State<'_, AppState>, id: i64) -> CmdResult<Download> {
    state.manager.get_download(id).map_err(map_err)
}

#[tauri::command]
pub fn get_segments(state: State<'_, AppState>, id: i64) -> CmdResult<Vec<Segment>> {
    state.manager.get_segments(id).map_err(map_err)
}

#[tauri::command]
pub async fn probe_download_url(
    state: State<'_, AppState>,
    url: String,
    referrer: Option<String>,
    cookies: Option<String>,
    user_agent: Option<String>,
) -> CmdResult<ProbeResult> {
    state
        .manager
        .probe(
            &url,
            referrer.as_deref(),
            cookies.as_deref(),
            user_agent.as_deref(),
        )
        .await
        .map_err(map_err)
}

/// ENG-16: list the qualities offered by an HLS/DASH manifest.
#[tauri::command]
pub async fn probe_stream(
    state: State<'_, AppState>,
    url: String,
    referrer: Option<String>,
    cookies: Option<String>,
    user_agent: Option<String>,
    headers: Option<std::collections::HashMap<String, String>>,
) -> CmdResult<StreamInfo> {
    state
        .manager
        .probe_stream(
            &url,
            referrer.as_deref(),
            cookies.as_deref(),
            user_agent.as_deref(),
            headers.unwrap_or_default(),
        )
        .await
        .map_err(map_err)
}

#[tauri::command]
pub fn add_download(state: State<'_, AppState>, request: AddDownloadRequest) -> CmdResult<Download> {
    state.manager.add_download(request).map_err(map_err)
}

#[tauri::command]
pub fn add_batch_downloads(
    state: State<'_, AppState>,
    requests: Vec<AddDownloadRequest>,
) -> CmdResult<Vec<Download>> {
    let mut added = Vec::with_capacity(requests.len());
    for req in requests {
        added.push(state.manager.add_download(req).map_err(map_err)?);
    }
    Ok(added)
}

#[tauri::command]
pub fn pause_download(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.manager.pause_download(id).map_err(map_err)
}

#[tauri::command]
pub fn resume_download(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.manager.resume_download(id).map_err(map_err)
}

#[tauri::command]
pub fn restart_download(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.manager.restart_download(id).map_err(map_err)
}

#[tauri::command]
pub fn delete_download(state: State<'_, AppState>, id: i64, delete_file: bool) -> CmdResult<()> {
    state.manager.delete_download(id, delete_file).map_err(map_err)
}

#[tauri::command]
pub async fn refresh_address(
    state: State<'_, AppState>,
    request: RefreshLinkRequest,
) -> CmdResult<Download> {
    state.manager.refresh_address(request).await.map_err(map_err)
}

#[tauri::command]
pub fn pause_all(state: State<'_, AppState>) -> CmdResult<()> {
    state.manager.pause_all().map_err(map_err)
}

#[tauri::command]
pub fn resume_all(state: State<'_, AppState>) -> CmdResult<()> {
    state.manager.resume_all().map_err(map_err)
}

#[tauri::command]
pub fn set_global_speed_limit(
    state: State<'_, AppState>,
    limit_bps: Option<u64>,
) -> CmdResult<()> {
    state.manager.set_global_speed_limit(limit_bps).map_err(map_err)
}

#[tauri::command]
pub fn set_download_speed_limit(
    state: State<'_, AppState>,
    id: i64,
    limit_bps: Option<u64>,
) -> CmdResult<()> {
    state
        .manager
        .set_download_speed_limit(id, limit_bps)
        .map_err(map_err)
}

// ---------- Queues ----------

#[tauri::command]
pub fn list_queues(state: State<'_, AppState>) -> CmdResult<Vec<Queue>> {
    state.manager.list_queues().map_err(map_err)
}

#[tauri::command]
pub fn create_queue(
    state: State<'_, AppState>,
    name: String,
    max_parallel: u32,
    speed_limit: Option<u64>,
    schedule: Option<ScheduleConfig>,
    on_complete: OnCompleteAction,
) -> CmdResult<Queue> {
    state
        .manager
        .create_queue(&name, max_parallel, speed_limit, schedule, on_complete)
        .map_err(map_err)
}

#[tauri::command]
pub fn update_queue(state: State<'_, AppState>, queue: Queue) -> CmdResult<()> {
    state.manager.update_queue(queue).map_err(map_err)
}

#[tauri::command]
pub fn delete_queue(state: State<'_, AppState>, queue_id: i64) -> CmdResult<()> {
    state.manager.delete_queue(queue_id).map_err(map_err)
}

#[tauri::command]
pub fn reorder_queue(
    state: State<'_, AppState>,
    queue_id: i64,
    ordered_ids: Vec<i64>,
) -> CmdResult<()> {
    state
        .manager
        .reorder_queue(queue_id, &ordered_ids)
        .map_err(map_err)
}

#[tauri::command]
pub fn start_queue(state: State<'_, AppState>, queue_id: i64) -> CmdResult<()> {
    state.manager.start_queue(queue_id).map_err(map_err)
}

#[tauri::command]
pub fn stop_queue(state: State<'_, AppState>, queue_id: i64) -> CmdResult<()> {
    state.manager.stop_queue(queue_id).map_err(map_err)
}

// ---------- Settings & Import/Export ----------

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> CmdResult<AppSettings> {
    Ok(state.manager.get_settings())
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: AppSettings) -> CmdResult<()> {
    let autostart = settings.start_at_login;
    state.manager.update_settings(settings).map_err(map_err)?;
    if let Ok(exe) = std::env::current_exe() {
        let _ = set_autostart(autostart, &exe);
    }
    Ok(())
}

#[tauri::command]
pub fn export_bundle(state: State<'_, AppState>) -> CmdResult<String> {
    let bundle = state.manager.db().export_bundle().map_err(map_err)?;
    serde_json::to_string_pretty(&bundle).map_err(map_err)
}

#[tauri::command]
pub fn import_bundle(state: State<'_, AppState>, json: String) -> CmdResult<usize> {
    let bundle: ExportBundle = serde_json::from_str(&json).map_err(map_err)?;
    let count = state.manager.db().import_bundle(&bundle).map_err(map_err)?;
    let _ = state.manager.update_settings(bundle.settings);
    Ok(count)
}

// ---------- Browser Integration (SET-06) ----------

#[tauri::command]
pub fn get_browser_hosts() -> CmdResult<Vec<BrowserHostStatus>> {
    Ok(detect_browser_hosts())
}

#[tauri::command]
pub fn install_browser_hosts(
    browser_ids: Vec<String>,
    extension_ids: Vec<String>,
) -> CmdResult<Vec<String>> {
    let host_name = format!("linuxdm-host{}", std::env::consts::EXE_SUFFIX);
    let host_bin = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&host_name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| {
            #[cfg(windows)]
            {
                PathBuf::from(&host_name)
            }
            #[cfg(not(windows))]
            {
                PathBuf::from("/usr/bin/linuxdm-host")
            }
        });

    let paths = install_user_manifests(&host_bin, &browser_ids, &extension_ids).map_err(map_err)?;
    Ok(paths
        .into_iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect())
}

#[tauri::command]
pub async fn get_ytdlp_status(state: State<'_, AppState>) -> CmdResult<YtdlpStatus> {
    Ok(state.manager.ytdlp_status().await)
}

#[tauri::command]
pub async fn install_ytdlp(state: State<'_, AppState>) -> CmdResult<YtdlpStatus> {
    state.manager.install_or_update_ytdlp().await.map_err(map_err)
}

// ---------- Desktop Actions ----------

#[tauri::command]
pub fn open_file(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let dl = state.manager.get_download(id).map_err(map_err)?;
    let path = dl.destination_path();
    open_path_in_os(&path)
}

#[tauri::command]
pub fn open_containing_folder(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let dl = state.manager.get_download(id).map_err(map_err)?;
    #[cfg(windows)]
    {
        let dest = dl.destination_path();
        if dest.exists() {
            Command::new("explorer.exe")
                .arg(format!("/select,{}", dest.to_string_lossy()))
                .spawn()
                .map_err(map_err)?;
        } else {
            Command::new("explorer.exe")
                .arg(&dl.save_dir)
                .spawn()
                .map_err(map_err)?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        open_path_in_os(std::path::Path::new(&dl.save_dir))
    }
}

fn open_path_in_os(path: &std::path::Path) -> CmdResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;

        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let target: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let rc = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // SW_SHOWNORMAL
            )
        };
        if (rc as isize) <= 32 {
            return Err(format!(
                "Could not open '{}' (ShellExecute error code {})",
                path.display(),
                rc as isize
            ));
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).spawn().map_err(map_err)?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(path).spawn().map_err(map_err)?;
        Ok(())
    }
}

#[tauri::command]
pub async fn execute_queue_action(
    app: AppHandle,
    action: OnCompleteAction,
) -> CmdResult<()> {
    match action {
        OnCompleteAction::Quit => {
            app.exit(0);
            Ok(())
        }
        OnCompleteAction::Suspend | OnCompleteAction::Shutdown => {
            execute_power_action(action).await.map_err(map_err)
        }
        _ => Ok(()),
    }
}
