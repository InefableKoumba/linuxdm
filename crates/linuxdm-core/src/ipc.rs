use crate::error::{LinuxDmError, Result};
use crate::manager::DownloadManager;
use crate::models::{
    AddDownloadRequest, BatchCapturePayload, BatchItem, Download, RefreshLinkRequest, StreamInfo,
    StreamSpec,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tracing::{debug, error, info, warn};

pub const PROTOCOL_VERSION: u32 = 1;
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// IPC-01: Native Messaging / IPC messages are capped at 1 MiB.
pub const MAX_IPC_MESSAGE_BYTES: usize = 1024 * 1024;

/// Derive a deterministic local Windows Named Pipe path from any socket/pipe path.
/// If `path` already begins with `\\.\pipe\`, it is returned verbatim.
pub fn windows_pipe_name_for_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\.\pipe\") {
        return raw.into_owned();
    }
    use sha2::{Digest, Sha256};
    let digest = hex::encode(Sha256::digest(raw.as_bytes()));
    format!(r"\\.\pipe\linuxdm-ipc-{}", &digest[..16])
}

/// IPC-03 / NFR-S1:
/// - Unix: `$XDG_RUNTIME_DIR/linuxdm/ipc.sock` (fallback `/tmp/linuxdm-<uid>/ipc.sock`).
/// - Windows: `\\.\pipe\linuxdm-ipc-<username>`.
pub fn default_socket_path() -> PathBuf {
    #[cfg(unix)]
    {
        let base = dirs::runtime_dir().unwrap_or_else(|| {
            let uid = unsafe { libc::geteuid() };
            PathBuf::from(format!("/tmp/linuxdm-{uid}"))
        });
        base.join("linuxdm").join("ipc.sock")
    }
    #[cfg(windows)]
    {
        let user: String = std::env::var("USERNAME")
            .unwrap_or_else(|_| "user".into())
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .take(32)
            .collect();
        let scope = if user.is_empty() { "user" } else { &user };
        PathBuf::from(format!(r"\\.\pipe\linuxdm-ipc-{scope}"))
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::env::temp_dir().join("linuxdm").join("ipc.sock")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcEnvelope {
    pub v: u32,
    #[serde(rename = "type")]
    pub msg_type: String,
    #[serde(flatten)]
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddDownloadPayload {
    pub id: Option<String>,
    pub url: String,
    pub final_url: Option<String>,
    pub referrer: Option<String>,
    pub page_url: Option<String>,
    pub page_title: Option<String>,
    pub filename: Option<String>,
    pub file_size: Option<u64>,
    pub mime: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub silent: bool,
    pub save_dir: Option<String>,
    pub connections: Option<u32>,
    pub queue_id: Option<i64>,
    /// ENG-16: download an HLS/DASH stream; `url` is the manifest.
    #[serde(default)]
    pub stream: Option<StreamSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeStreamPayload {
    pub url: String,
    #[serde(default)]
    pub kind: Option<crate::models::StreamKind>,
    pub referrer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddBatchPayload {
    pub page_url: Option<String>,
    #[serde(default)]
    pub items: Vec<BatchItem>,
    #[serde(default)]
    pub cookies_by_origin: HashMap<String, String>,
    pub user_agent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshLinkPayload {
    pub download_id: i64,
    pub url: String,
    pub referrer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcResponse {
    pub v: u32,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downloads: Option<Vec<Download>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed_bps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Reply to `probe_stream`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamInfo>,
    /// Reply to `ping`: whether yt-dlp is installed (web-page video extraction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ytdlp_available: Option<bool>,
    /// Reply to `ping`: whether ffmpeg is available (needed to merge separate video/audio tracks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ffmpeg_available: Option<bool>,
}

impl IpcResponse {
    pub fn ok_ping(speed_bps: u64, active_count: usize) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            ok: true,
            app_version: Some(APP_VERSION.to_string()),
            download_id: None,
            count: None,
            downloads: None,
            speed_bps: Some(speed_bps),
            active_count: Some(active_count),
            error: None,
            message: None,
            stream: None,
            ytdlp_available: None,
            ffmpeg_available: None,
        }
    }

    pub fn ok_download(download_id: Option<i64>) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            ok: true,
            app_version: Some(APP_VERSION.to_string()),
            download_id,
            count: None,
            downloads: None,
            speed_bps: None,
            active_count: None,
            error: None,
            message: None,
            stream: None,
            ytdlp_available: None,
            ffmpeg_available: None,
        }
    }

    pub fn ok_count(count: usize) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            ok: true,
            app_version: Some(APP_VERSION.to_string()),
            download_id: None,
            count: Some(count),
            downloads: None,
            speed_bps: None,
            active_count: None,
            error: None,
            message: None,
            stream: None,
            ytdlp_available: None,
            ffmpeg_available: None,
        }
    }

    pub fn err(code: &str, message: impl Into<String>) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            ok: false,
            app_version: Some(APP_VERSION.to_string()),
            download_id: None,
            count: None,
            downloads: None,
            speed_bps: None,
            active_count: None,
            error: Some(code.to_string()),
            message: Some(message.into()),
            stream: None,
            ytdlp_available: None,
            ffmpeg_available: None,
        }
    }
}

// ---------- Synchronous Native Messaging Framing (IPC-01) ----------

pub fn read_native_message<R: Read>(reader: &mut R) -> Result<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(LinuxDmError::Io(e)),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_IPC_MESSAGE_BYTES {
        return Err(LinuxDmError::Ipc(format!(
            "Invalid native message length: {len} (max {MAX_IPC_MESSAGE_BYTES})"
        )));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    Ok(Some(payload))
}

pub fn write_native_message<W: Write>(writer: &mut W, payload: &[u8]) -> Result<()> {
    if payload.len() > MAX_IPC_MESSAGE_BYTES {
        return Err(LinuxDmError::Ipc(format!(
            "Outgoing message exceeds 1 MiB limit ({} bytes)",
            payload.len()
        )));
    }
    let len_bytes = (payload.len() as u32).to_le_bytes();
    writer.write_all(&len_bytes)?;
    writer.write_all(payload)?;
    writer.flush()?;
    Ok(())
}

// ---------- Async Framed Socket I/O ----------

pub async fn read_framed_async<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(LinuxDmError::Io(e)),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_IPC_MESSAGE_BYTES {
        return Err(LinuxDmError::Ipc(format!(
            "Invalid framed IPC length: {len}"
        )));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    Ok(Some(payload))
}

pub async fn write_framed_async<W: AsyncWriteExt + Unpin>(writer: &mut W, payload: &[u8]) -> Result<()> {
    if payload.len() > MAX_IPC_MESSAGE_BYTES {
        return Err(LinuxDmError::Ipc("Message exceeds 1 MiB limit".into()));
    }
    let len_bytes = (payload.len() as u32).to_le_bytes();
    writer.write_all(&len_bytes).await?;
    writer.write_all(payload).await?;
    writer.flush().await?;
    Ok(())
}

// ---------- Local IPC Server (Unix Domain Socket on Unix / Named Pipe on Windows) ----------

pub struct IpcServer {
    socket_path: PathBuf,
    #[cfg(windows)]
    shutdown_tx: Option<tokio::sync::watch::Sender<bool>>,
}

impl IpcServer {
    pub fn bind_and_spawn(
        socket_path: PathBuf,
        manager: Arc<DownloadManager>,
        has_ui: bool,
    ) -> Result<Self> {
        #[cfg(unix)]
        {
            if let Some(parent) = socket_path.parent() {
                std::fs::create_dir_all(parent)?;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }

            if socket_path.exists() {
                let _ = std::fs::remove_file(&socket_path);
            }

            let listener = UnixListener::bind(&socket_path)?;
            // NFR-S1: socket accessible only by current user (0600)
            std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))?;
            info!(path = %socket_path.display(), "IPC Unix socket listening (mode 0600)");

            tokio::spawn(async move {
                loop {
                    match listener.accept().await {
                        Ok((stream, _addr)) => {
                            let mgr = manager.clone();
                            tokio::spawn(async move {
                                if let Err(e) = handle_connection(stream, mgr, has_ui).await {
                                    debug!(error = %e, "IPC client connection closed with error");
                                }
                            });
                        }
                        Err(e) => {
                            error!(error = %e, "IPC socket accept failed");
                            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        }
                    }
                }
            });

            Ok(Self { socket_path })
        }

        #[cfg(windows)]
        {
            use tokio::net::windows::named_pipe::ServerOptions;

            let pipe_name = windows_pipe_name_for_path(&socket_path);
            let mut server = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&pipe_name)?;
            info!(pipe = %pipe_name, "IPC Windows named pipe listening (local-only)");

            let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
            let pipe_name_loop = pipe_name.clone();
            tokio::spawn(async move {
                loop {
                    let connected = tokio::select! {
                        _ = shutdown_rx.changed() => break,
                        res = server.connect() => res,
                    };
                    match connected {
                        Ok(()) => {
                            let next = match ServerOptions::new()
                                .reject_remote_clients(true)
                                .create(&pipe_name_loop)
                            {
                                Ok(s) => s,
                                Err(e) => {
                                    error!(error = %e, "Failed to create next Windows named pipe instance");
                                    break;
                                }
                            };
                            let client_pipe = std::mem::replace(&mut server, next);
                            let mgr = manager.clone();
                            tokio::spawn(async move {
                                if let Err(e) = handle_connection(client_pipe, mgr, has_ui).await {
                                    debug!(error = %e, "IPC client connection closed with error");
                                }
                            });
                        }
                        Err(e) => {
                            error!(error = %e, "IPC named pipe accept failed");
                            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        }
                    }
                }
            });

            Ok(Self {
                socket_path: PathBuf::from(pipe_name),
                shutdown_tx: Some(shutdown_tx),
            })
        }
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            if self.socket_path.exists() {
                let _ = std::fs::remove_file(&self.socket_path);
            }
        }
        #[cfg(windows)]
        {
            if let Some(tx) = self.shutdown_tx.take() {
                let _ = tx.send(true);
            }
        }
    }
}

async fn handle_connection<S: AsyncReadExt + AsyncWriteExt + Unpin>(
    mut stream: S,
    manager: Arc<DownloadManager>,
    has_ui: bool,
) -> Result<()> {
    while let Some(raw) = read_framed_async(&mut stream).await? {
        // IPC-06: NEVER log raw message contents (may contain cookies/auth!)
        let resp = dispatch_ipc_bytes(&raw, &manager, has_ui).await;
        let out = serde_json::to_vec(&resp)?;
        write_framed_async(&mut stream, &out).await?;
    }
    Ok(())
}

pub async fn dispatch_ipc_bytes(
    raw: &[u8],
    manager: &Arc<DownloadManager>,
    has_ui: bool,
) -> IpcResponse {
    let envelope: IpcEnvelope = match serde_json::from_slice(raw) {
        Ok(env) => env,
        Err(e) => return IpcResponse::err("BAD_REQUEST", format!("Invalid JSON: {e}")),
    };

    // IPC-04: versioned protocol ("v": 1)
    if envelope.v != PROTOCOL_VERSION {
        return IpcResponse::err(
            "UNSUPPORTED_VERSION",
            format!(
                "Protocol version {} is not supported (expected {})",
                envelope.v, PROTOCOL_VERSION
            ),
        );
    }

    match envelope.msg_type.as_str() {
        "ping" => IpcResponse {
            ytdlp_available: Some(crate::extract::find_ytdlp().is_some()),
            ffmpeg_available: Some(crate::stream::find_ffmpeg().is_some()),
            ..IpcResponse::ok_ping(manager.total_speed_bps(), manager.active_count())
        },

        "add_download" => {
            let payload: AddDownloadPayload = match serde_json::from_value(envelope.payload) {
                Ok(p) => p,
                Err(e) => return IpcResponse::err("BAD_REQUEST", format!("Invalid add_download payload: {e}")),
            };
            let req = AddDownloadRequest {
                url: payload.url,
                final_url: payload.final_url,
                referrer: payload.referrer,
                page_url: payload.page_url,
                page_title: payload.page_title,
                file_name: payload.filename,
                save_dir: payload.save_dir,
                file_size: payload.file_size,
                mime: payload.mime,
                cookies: payload.cookies,
                user_agent: payload.user_agent,
                headers: payload.headers,
                connections: payload.connections,
                queue_id: payload.queue_id,
                start_now: true,
                silent: payload.silent,
                stream: payload.stream,
                ..Default::default()
            };
            match manager.handle_browser_download(req, has_ui) {
                Ok(Some(dl)) => IpcResponse::ok_download(Some(dl.id)),
                Ok(None) => IpcResponse::ok_download(None),
                Err(e) => {
                    warn!(error = %e, "add_download failed");
                    IpcResponse::err("INTERNAL", e.to_string())
                }
            }
        }

        // ENG-16 / EXT-11: list the qualities of an HLS/DASH manifest the browser saw.
        "probe_stream" => {
            let payload: ProbeStreamPayload = match serde_json::from_value(envelope.payload) {
                Ok(p) => p,
                Err(e) => return IpcResponse::err("BAD_REQUEST", format!("Invalid probe_stream payload: {e}")),
            };
            match manager
                .probe_stream_with_hint(
                    &payload.url,
                    payload.kind,
                    payload.referrer.as_deref(),
                    payload.cookies.as_deref(),
                    payload.user_agent.as_deref(),
                    payload.headers,
                )
                .await
            {
                Ok(info) => IpcResponse { stream: Some(info), ..IpcResponse::ok_download(None) },
                Err(e) => IpcResponse::err("STREAM_PROBE_FAILED", e.to_string()),
            }
        }

        // Fire-and-forget warm-up: start yt-dlp extraction in the background and reply immediately.
        "warm_stream" => {
            let payload: ProbeStreamPayload = match serde_json::from_value(envelope.payload) {
                Ok(p) => p,
                Err(e) => return IpcResponse::err("BAD_REQUEST", format!("Invalid warm_stream payload: {e}")),
            };
            manager.warm_page_extraction(
                &payload.url,
                payload.cookies.as_deref(),
                payload.user_agent.as_deref(),
                payload.headers,
            );
            IpcResponse::ok_download(None)
        }

        "install_ytdlp" => match manager.install_or_update_ytdlp().await {
            Ok(status) => IpcResponse {
                ytdlp_available: Some(status.available),
                message: status.version,
                ..IpcResponse::ok_download(None)
            },
            Err(e) => IpcResponse::err("YTDLP_INSTALL_FAILED", e.to_string()),
        },

        "add_batch" => {
            let payload: AddBatchPayload = match serde_json::from_value(envelope.payload) {
                Ok(p) => p,
                Err(e) => return IpcResponse::err("BAD_REQUEST", format!("Invalid add_batch payload: {e}")),
            };
            let batch = BatchCapturePayload {
                page_url: payload.page_url,
                items: payload.items,
                cookies_by_origin: payload.cookies_by_origin,
                user_agent: payload.user_agent,
            };
            match manager.handle_browser_batch(batch, has_ui) {
                Ok(count) => IpcResponse::ok_count(count),
                Err(e) => IpcResponse::err("INTERNAL", e.to_string()),
            }
        }

        "refresh_link" => {
            let payload: RefreshLinkPayload = match serde_json::from_value(envelope.payload) {
                Ok(p) => p,
                Err(e) => return IpcResponse::err("BAD_REQUEST", format!("Invalid refresh_link payload: {e}")),
            };
            let req = RefreshLinkRequest {
                download_id: payload.download_id,
                new_url: payload.url,
                referrer: payload.referrer,
                cookies: payload.cookies,
                user_agent: payload.user_agent,
                headers: payload.headers,
            };
            match manager.refresh_address(req).await {
                Ok(dl) => IpcResponse::ok_download(Some(dl.id)),
                Err(e) => IpcResponse::err("INTERNAL", e.to_string()),
            }
        }

        // Internal CLI management verbs
        "list" => match manager.list_downloads() {
            Ok(dls) => IpcResponse {
                v: PROTOCOL_VERSION,
                ok: true,
                app_version: Some(APP_VERSION.to_string()),
                download_id: None,
                count: Some(dls.len()),
                downloads: Some(dls),
                speed_bps: Some(manager.total_speed_bps()),
                active_count: Some(manager.active_count()),
                error: None,
                message: None,
                stream: None,
                ytdlp_available: None,
                ffmpeg_available: None,
            },
            Err(e) => IpcResponse::err("INTERNAL", e.to_string()),
        },

        "pause" => {
            let Some(id) = envelope.payload.get("downloadId").and_then(|v| v.as_i64()) else {
                return IpcResponse::err("BAD_REQUEST", "Missing downloadId");
            };
            match manager.pause_download(id) {
                Ok(()) => IpcResponse::ok_download(Some(id)),
                Err(e) => IpcResponse::err("INTERNAL", e.to_string()),
            }
        }

        "resume" => {
            let Some(id) = envelope.payload.get("downloadId").and_then(|v| v.as_i64()) else {
                return IpcResponse::err("BAD_REQUEST", "Missing downloadId");
            };
            match manager.resume_download(id) {
                Ok(()) => IpcResponse::ok_download(Some(id)),
                Err(e) => IpcResponse::err("INTERNAL", e.to_string()),
            }
        }

        "delete" => {
            let Some(id) = envelope.payload.get("downloadId").and_then(|v| v.as_i64()) else {
                return IpcResponse::err("BAD_REQUEST", "Missing downloadId");
            };
            let delete_file = envelope
                .payload
                .get("deleteFile")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match manager.delete_download(id, delete_file) {
                Ok(()) => IpcResponse::ok_download(Some(id)),
                Err(e) => IpcResponse::err("INTERNAL", e.to_string()),
            }
        }

        other => IpcResponse::err("BAD_REQUEST", format!("Unknown message type: {other}")),
    }
}

/// Send a single raw JSON message over the local IPC channel (Unix socket / Windows named pipe)
/// and return the raw JSON reply.
pub async fn send_ipc_raw(socket_path: &Path, raw_json: &[u8]) -> Result<Vec<u8>> {
    #[cfg(unix)]
    {
        let mut stream = UnixStream::connect(socket_path).await?;
        write_framed_async(&mut stream, raw_json).await?;
        let reply = read_framed_async(&mut stream)
            .await?
            .ok_or_else(|| LinuxDmError::Ipc("Empty response from LinuxDM daemon".into()))?;
        Ok(reply)
    }
    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ClientOptions;

        const ERROR_PIPE_BUSY: i32 = 231;
        let pipe_name = windows_pipe_name_for_path(socket_path);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut client = loop {
            match ClientOptions::new().open(&pipe_name) {
                Ok(c) => break c,
                Err(e)
                    if e.raw_os_error() == Some(ERROR_PIPE_BUSY)
                        && std::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
                Err(e) => return Err(e.into()),
            }
        };
        write_framed_async(&mut client, raw_json).await?;
        let reply = read_framed_async(&mut client)
            .await?
            .ok_or_else(|| LinuxDmError::Ipc("Empty response from LinuxDM daemon".into()))?;
        Ok(reply)
    }
}

pub async fn send_ipc_request(socket_path: &Path, request: &serde_json::Value) -> Result<IpcResponse> {
    let raw = serde_json::to_vec(request)?;
    let reply = send_ipc_raw(socket_path, &raw).await?;
    Ok(serde_json::from_slice(&reply)?)
}
