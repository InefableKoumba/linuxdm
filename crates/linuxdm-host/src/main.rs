use linuxdm_core::ipc::{
    default_socket_path, read_native_message, send_ipc_raw, write_native_message, IpcResponse,
};
use std::io::{self};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const START_RETRY_TIMEOUT: Duration = Duration::from_secs(5);
const RETRY_POLL_INTERVAL: Duration = Duration::from_millis(100);

fn main() {
    // Log only metadata/errors to rotating file; never write anything to stdout except framed JSON
    linuxdm_core::logging::init_logging("linuxdm-host", false);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");

    let socket_path = std::env::var_os("LINUXDM_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(default_socket_path);

    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();

    loop {
        let raw_msg = match read_native_message(&mut stdin) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => break, // EOF — browser closed native messaging channel
            Err(e) => {
                let err_resp = IpcResponse::err("BAD_REQUEST", e.to_string());
                if let Ok(bytes) = serde_json::to_vec(&err_resp) {
                    let _ = write_native_message(&mut stdout, &bytes);
                }
                break;
            }
        };

        let reply_bytes = rt.block_on(relay_with_autostart(&socket_path, &raw_msg));
        if write_native_message(&mut stdout, &reply_bytes).is_err() {
            break;
        }
    }
}

async fn relay_with_autostart(socket_path: &Path, raw_msg: &[u8]) -> Vec<u8> {
    // Fast path: app is already running and listening on IPC socket
    if let Ok(reply) = send_ipc_raw(socket_path, raw_msg).await {
        return reply;
    }

    // IPC-03: Start the app in background mode and retry for up to 5 seconds
    if let Err(spawn_err) = spawn_linuxdm_background() {
        let resp = IpcResponse::err(
            "APP_START_FAILED",
            format!("Could not start LinuxDM: {spawn_err}"),
        );
        return serde_json::to_vec(&resp).unwrap_or_default();
    }

    let deadline = Instant::now() + START_RETRY_TIMEOUT;
    while Instant::now() < deadline {
        tokio::time::sleep(RETRY_POLL_INTERVAL).await;
        if let Ok(reply) = send_ipc_raw(socket_path, raw_msg).await {
            return reply;
        }
    }

    let resp = IpcResponse::err(
        "APP_TIMEOUT",
        "Timed out waiting for LinuxDM to accept IPC connection",
    );
    serde_json::to_vec(&resp).unwrap_or_default()
}

fn spawn_linuxdm_background() -> io::Result<()> {
    // Candidate binaries in priority order: explicit env override, sibling GUI binary, sibling CLI daemon, PATH
    let mut candidates: Vec<(PathBuf, Vec<&str>)> = Vec::new();
    let app_bin = format!("linuxdm-app{}", std::env::consts::EXE_SUFFIX);
    let cli_bin = format!("linuxdm{}", std::env::consts::EXE_SUFFIX);

    if let Ok(custom) = std::env::var("LINUXDM_APP_BIN") {
        candidates.push((PathBuf::from(custom), vec!["--background"]));
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push((dir.join(&app_bin), vec!["--background"]));
            candidates.push((dir.join(&cli_bin), vec!["daemon"]));
        }
    }

    candidates.push((PathBuf::from(&app_bin), vec!["--background"]));
    candidates.push((PathBuf::from(&cli_bin), vec!["daemon"]));

    let mut last_err = io::Error::new(io::ErrorKind::NotFound, "No LinuxDM binary found");

    for (bin, args) in candidates {
        let mut cmd = Command::new(&bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
        }
        match cmd.spawn() {
            Ok(_child) => return Ok(()),
            Err(e) => last_err = e,
        }
    }

    Err(last_err)
}
