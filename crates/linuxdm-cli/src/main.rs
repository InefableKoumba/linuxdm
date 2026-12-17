use anyhow::Result;
use clap::{Parser, Subcommand};
use linuxdm_core::browser_host::{detect_browser_hosts, install_user_manifests};
use linuxdm_core::db::{default_db_path, Database};
use linuxdm_core::ipc::{
    default_socket_path, read_native_message, send_ipc_raw, send_ipc_request, write_native_message,
    IpcResponse, IpcServer, PROTOCOL_VERSION,
};
use linuxdm_core::manager::DownloadManager;
use linuxdm_core::models::{
    AddDownloadRequest, ChecksumType, DownloadStatus, EngineEvent, StreamInfo, StreamKind, StreamSpec,
};
use linuxdm_core::system::spawn_system_watchers;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(name = "linuxdm", version, about = "LinuxDM — Multi-connection download manager for Linux")]
struct Cli {
    /// Run in Chrome/Firefox Native Messaging host relay mode (same as linuxdm-host)
    #[arg(long)]
    native_host: bool,

    /// Custom IPC Unix socket path
    #[arg(long, env = "LINUXDM_SOCKET")]
    socket: Option<PathBuf>,

    /// Custom SQLite database path
    #[arg(long, env = "LINUXDM_DB")]
    db: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Run headless LinuxDM daemon listening on the IPC Unix socket
    Daemon,

    /// Download a URL (uses running daemon if available, or downloads directly)
    Add {
        /// URL to download
        url: String,
        /// Output directory
        #[arg(short = 'd', long)]
        dir: Option<String>,
        /// Output filename
        #[arg(short = 'o', long)]
        output: Option<String>,
        /// Number of parallel connections (1-32)
        #[arg(short = 'n', long)]
        connections: Option<u32>,
        /// Speed limit in KB/s
        #[arg(short = 'l', long)]
        limit_kbps: Option<u64>,
        /// Expected checksum in format algo:hex (e.g. sha256:abcd...)
        #[arg(long)]
        checksum: Option<String>,
        /// Wait until download finishes (standalone mode)
        #[arg(long)]
        wait: bool,
        /// For HLS/DASH streams: best, worst, audio, a label such as 720p, or a maximum height
        #[arg(short = 'q', long)]
        quality: Option<String>,
    },

    /// List the qualities offered by an HLS (.m3u8) or DASH (.mpd) stream
    Streams {
        /// Manifest URL
        url: String,
    },

    /// List all downloads
    List,

    /// Pause a download by ID
    Pause { id: i64 },

    /// Resume a download by ID
    Resume { id: i64 },

    /// Delete a download by ID
    Delete {
        id: i64,
        /// Also delete downloaded file from disk
        #[arg(long)]
        delete_file: bool,
    },

    /// Check daemon connection status
    Ping,

    /// Install or repair per-user native messaging host manifests for detected browsers
    InstallHost {
        /// Browser IDs (chrome, chromium, brave, edge, vivaldi, opera, firefox). Defaults to detected browsers.
        #[arg(long)]
        browsers: Vec<String>,
        /// Allowed Chrome extension ID(s)
        #[arg(long)]
        extension_id: Vec<String>,
        /// Path to linuxdm-host binary (auto-detected if omitted)
        #[arg(long)]
        host_bin: Option<PathBuf>,
    },

    /// Show browser integration status
    BrowserStatus,

    /// Install or update LinuxDM's managed yt-dlp binary (for YouTube & 1,000+ video sites)
    #[command(alias = "update-ytdlp")]
    InstallYtdlp,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let socket_path = cli.socket.unwrap_or_else(default_socket_path);
    let db_path = cli.db.unwrap_or_else(default_db_path);

    if cli.native_host {
        linuxdm_core::logging::init_logging("linuxdm-host", false);
        run_native_host_loop(&socket_path).await;
        return Ok(());
    }

    let Some(cmd) = cli.command else {
        println!("LinuxDM CLI v{}. Run `linuxdm --help` for usage.", env!("CARGO_PKG_VERSION"));
        return Ok(());
    };

    match cmd {
        Commands::Daemon => {
            linuxdm_core::logging::init_logging("linuxdm-daemon", true);
            let db = Database::open(&db_path)?;
            let manager = DownloadManager::new(db)?;
            spawn_system_watchers(manager.clone());
            let _ipc = IpcServer::bind_and_spawn(socket_path.clone(), manager.clone(), false)?;
            println!(
                "LinuxDM daemon running (socket: {}, db: {})",
                socket_path.display(),
                db_path.display()
            );
            tokio::signal::ctrl_c().await?;
            println!("Shutting down LinuxDM daemon...");
            let _ = manager.pause_all();
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        Commands::Ping => {
            let req = serde_json::json!({ "v": PROTOCOL_VERSION, "type": "ping" });
            match send_ipc_request(&socket_path, &req).await {
                Ok(resp) if resp.ok => {
                    println!(
                        "Connected to LinuxDM v{} (active: {}, speed: {}/s)",
                        resp.app_version.unwrap_or_default(),
                        resp.active_count.unwrap_or(0),
                        format_bytes(resp.speed_bps.unwrap_or(0)),
                    );
                }
                Ok(resp) => {
                    eprintln!("Error: {}", resp.message.unwrap_or_default());
                    std::process::exit(1);
                }
                Err(_) => {
                    eprintln!("LinuxDM is not running (socket {} unreachable).", socket_path.display());
                    std::process::exit(1);
                }
            }
        }

        Commands::Add {
            url,
            dir,
            output,
            connections,
            limit_kbps,
            checksum,
            wait,
            quality,
        } => {
            let (stream, title) = match quality.as_deref() {
                Some(q) => {
                    let (spec, title) = resolve_stream_quality(&db_path, &url, q).await?;
                    (Some(spec), title)
                }
                None => (None, None),
            };
            if !wait && socket_path.exists() {
                let req = serde_json::json!({
                    "v": PROTOCOL_VERSION,
                    "type": "add_download",
                    "url": url,
                    "filename": output,
                    "saveDir": dir,
                    "connections": connections,
                    "silent": true,
                    "stream": stream,
                    "pageTitle": title,
                });
                if let Ok(resp) = send_ipc_request(&socket_path, &req).await {
                    if resp.ok {
                        println!("Added download #{:?} to running LinuxDM daemon.", resp.download_id);
                        return Ok(());
                    }
                }
            }

            // Standalone direct download mode
            linuxdm_core::logging::init_logging("linuxdm-cli", false);
            let db = Database::open(&db_path)?;
            let manager = DownloadManager::new(db)?;
            let mut rx = manager.subscribe_events();

            let (csum_type, csum_val) = parse_checksum_arg(checksum.as_deref());
            let dl = manager.add_download(AddDownloadRequest {
                url,
                file_name: output,
                save_dir: dir,
                connections,
                speed_limit: limit_kbps.map(|k| k * 1024),
                checksum_type: csum_type,
                checksum: csum_val,
                start_now: true,
                silent: true,
                stream,
                page_title: title,
                ..Default::default()
            })?;

            println!(
                "Downloading #{} -> {}/{} ({} connections)",
                dl.id, dl.save_dir, dl.file_name, dl.connections
            );

            loop {
                match rx.recv().await {
                    Ok(EngineEvent::DownloadProgress { progress }) if progress.download_id == dl.id => {
                        let pct = progress
                            .total
                            .filter(|t| *t > 0)
                            .map(|t| (progress.downloaded as f64 / t as f64) * 100.0)
                            .unwrap_or(0.0);
                        eprint!(
                            "\r  {:5.1}%  {}/{}  {}/s  [{} conns]   ",
                            pct,
                            format_bytes(progress.downloaded),
                            progress.total.map(format_bytes).unwrap_or_else(|| "?".into()),
                            format_bytes(progress.speed_bps),
                            progress.active_connections,
                        );
                    }
                    Ok(EngineEvent::DownloadFinished { download }) if download.id == dl.id => {
                        eprintln!();
                        println!(
                            "Finished: {} ({})",
                            download.destination_path().display(),
                            format_bytes(download.downloaded)
                        );
                        break;
                    }
                    Ok(EngineEvent::DownloadError { download, message }) if download.id == dl.id => {
                        eprintln!();
                        eprintln!("Failed: {message}");
                        std::process::exit(1);
                    }
                    Err(_) => break,
                    _ => {}
                }
            }
        }

        Commands::Streams { url } => {
            let info = probe_stream_cli(&db_path, &url).await?;
            let kind = match info.kind {
                StreamKind::Hls => "HLS",
                StreamKind::Dash => "DASH",
                StreamKind::Page => "Web video",
            };
            let duration = info
                .duration_secs
                .map(|d| format!(", {}:{:02}", (d as u64) / 60, (d as u64) % 60))
                .unwrap_or_default();
            match &info.title {
                Some(t) => println!("{t} — {kind}{duration}"),
                None => println!("{kind} stream{duration}"),
            }
            if info.drm_protected {
                println!("This stream is DRM-protected; LinuxDM does not download it.");
                return Ok(());
            }
            if info.is_live {
                println!("This is a live stream; only finished (VOD) streams can be downloaded.");
                return Ok(());
            }
            println!("{:<12} {:<11} {:>10} {:>11}  codecs", "quality", "resolution", "bitrate", "est. size");
            for v in &info.variants {
                let res = match (v.width, v.height) {
                    (Some(w), Some(h)) => format!("{w}x{h}"),
                    _ => "-".into(),
                };
                let bw = v.bandwidth.map(|b| format!("{} kb/s", b / 1000)).unwrap_or_else(|| "-".into());
                let size = v.estimated_size.map(format_bytes).unwrap_or_else(|| "-".into());
                println!("{:<12} {:<11} {:>10} {:>11}  {}", v.label, res, bw, size, v.codecs.as_deref().unwrap_or(""));
            }
            if !info.ffmpeg_available && info.variants.iter().any(|v| v.video_id.is_some() && v.audio_id.is_some()) {
                println!("\nNote: install ffmpeg to download qualities with separate video and audio tracks.");
            }
            println!("\nDownload with: linuxdm add --quality <quality> '{url}'");
        }

        Commands::List => {
            let downloads = if socket_path.exists() {
                let req = serde_json::json!({ "v": PROTOCOL_VERSION, "type": "list" });
                match send_ipc_request(&socket_path, &req).await {
                    Ok(r) if r.ok => r.downloads.unwrap_or_default(),
                    _ => Database::open(&db_path)?.list_downloads()?,
                }
            } else {
                Database::open(&db_path)?.list_downloads()?
            };

            if downloads.is_empty() {
                println!("No downloads.");
            } else {
                println!("{:<5} {:<12} {:<10} {:<14} {}", "ID", "STATUS", "PROGRESS", "SIZE", "FILE");
                for d in downloads {
                    let pct = d
                        .size
                        .filter(|s| *s > 0)
                        .map(|s| format!("{:.1}%", (d.downloaded as f64 / s as f64) * 100.0))
                        .unwrap_or_else(|| {
                            if d.status == DownloadStatus::Finished {
                                "100%".into()
                            } else {
                                "-".into()
                            }
                        });
                    let sz = d.size.map(format_bytes).unwrap_or_else(|| "Unknown".into());
                    println!("{:<5} {:<12} {:<10} {:<14} {}", d.id, d.status.as_str(), pct, sz, d.file_name);
                }
            }
        }

        Commands::Pause { id } => {
            let req = serde_json::json!({ "v": PROTOCOL_VERSION, "type": "pause", "downloadId": id });
            let resp = send_ipc_request(&socket_path, &req).await?;
            if resp.ok {
                println!("Paused download #{id}");
            } else {
                eprintln!("Error: {}", resp.message.unwrap_or_default());
            }
        }

        Commands::Resume { id } => {
            let req = serde_json::json!({ "v": PROTOCOL_VERSION, "type": "resume", "downloadId": id });
            let resp = send_ipc_request(&socket_path, &req).await?;
            if resp.ok {
                println!("Resumed download #{id}");
            } else {
                eprintln!("Error: {}", resp.message.unwrap_or_default());
            }
        }

        Commands::Delete { id, delete_file } => {
            let req = serde_json::json!({
                "v": PROTOCOL_VERSION,
                "type": "delete",
                "downloadId": id,
                "deleteFile": delete_file
            });
            let resp = send_ipc_request(&socket_path, &req).await?;
            if resp.ok {
                println!("Deleted download #{id}");
            } else {
                eprintln!("Error: {}", resp.message.unwrap_or_default());
            }
        }

        Commands::InstallHost {
            browsers,
            extension_id,
            host_bin,
        } => {
            let bin = host_bin.unwrap_or_else(|| {
                let host_name = format!("linuxdm-host{}", std::env::consts::EXE_SUFFIX);
                std::env::current_exe()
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
                    })
            });
            let installed = install_user_manifests(&bin, &browsers, &extension_id)?;
            println!("Installed {} native messaging host manifest(s):", installed.len());
            for p in installed {
                println!("  - {}", p.display());
            }
        }

        Commands::BrowserStatus => {
            for b in detect_browser_hosts() {
                println!(
                    "{:<18} detected={:<5} user={:<5} sys={:<5} {}",
                    b.name,
                    b.detected,
                    b.installed_user,
                    b.installed_system,
                    b.sandboxed_warning.unwrap_or_default()
                );
            }
        }

        Commands::InstallYtdlp => {
            let settings = Database::open(&db_path)
                .and_then(|db| db.load_settings())
                .unwrap_or_default();
            println!("Downloading and verifying standalone yt-dlp...");
            let status = linuxdm_core::extract::install_or_update_ytdlp(&settings).await?;
            println!(
                "Installed yt-dlp {} at {}",
                status.version.as_deref().unwrap_or("unknown"),
                status.path.as_deref().unwrap_or("")
            );
            if let Some(rt) = status.js_runtime {
                println!("Detected JS runtime for YouTube challenges: {rt}");
            } else {
                println!("Tip: install deno or node so YouTube JS challenges work for all qualities.");
            }
        }
    }

    Ok(())
}

async fn run_native_host_loop(socket_path: &PathBuf) {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();

    loop {
        let raw_msg = match read_native_message(&mut stdin) {
            Ok(Some(b)) => b,
            Ok(None) => break,
            Err(e) => {
                let err_resp = IpcResponse::err("BAD_REQUEST", e.to_string());
                if let Ok(bytes) = serde_json::to_vec(&err_resp) {
                    let _ = write_native_message(&mut stdout, &bytes);
                }
                break;
            }
        };

        let reply = match send_ipc_raw(socket_path, &raw_msg).await {
            Ok(r) => r,
            Err(_) => {
                // Attempt starting background daemon and retry for 5s
                let mut cmd = std::process::Command::new(
                    std::env::current_exe()
                        .unwrap_or_else(|_| PathBuf::from(format!("linuxdm{}", std::env::consts::EXE_SUFFIX))),
                );
                cmd.arg("daemon")
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000 | 0x0000_0008);
                }
                let _ = cmd.spawn();

                let deadline = Instant::now() + Duration::from_secs(5);
                let mut res = None;
                while Instant::now() < deadline {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    if let Ok(r) = send_ipc_raw(socket_path, &raw_msg).await {
                        res = Some(r);
                        break;
                    }
                }
                res.unwrap_or_else(|| {
                    serde_json::to_vec(&IpcResponse::err(
                        "APP_START_FAILED",
                        "Could not start LinuxDM",
                    ))
                    .unwrap_or_default()
                })
            }
        };

        if write_native_message(&mut stdout, &reply).is_err() {
            break;
        }
    }
}

fn parse_checksum_arg(raw: Option<&str>) -> (Option<ChecksumType>, Option<String>) {
    let Some(s) = raw else {
        return (None, None);
    };
    if let Some((algo, val)) = s.split_once(':') {
        return (ChecksumType::parse(algo), Some(val.to_string()));
    }
    (Some(ChecksumType::Sha256), Some(s.to_string()))
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB"];
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx + 1 < UNITS.len() {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{val:.1} {}", UNITS[idx])
    }
}

async fn probe_stream_cli(db_path: &std::path::Path, url: &str) -> Result<StreamInfo> {
    let settings = Database::open(db_path).and_then(|db| db.load_settings()).unwrap_or_default();
    let client = linuxdm_core::probe::build_http_client(&settings.proxy)?;
    Ok(linuxdm_core::extract::probe_media(&client, &settings, url, None, None).await?)
}

/// Turn `--quality` into the rendition selection of a stream download.
async fn resolve_stream_quality(
    db_path: &std::path::Path,
    url: &str,
    quality: &str,
) -> Result<(StreamSpec, Option<String>)> {
    let info = probe_stream_cli(db_path, url).await?;
    if info.drm_protected {
        anyhow::bail!("This stream is DRM-protected; LinuxDM does not download it.");
    }
    let v = linuxdm_core::stream::pick_variant(&info.variants, quality).ok_or_else(|| {
        let offered: Vec<_> = info.variants.iter().map(|v| v.label.as_str()).collect();
        anyhow::anyhow!("No quality matches '{quality}'. Offered: {}", offered.join(", "))
    })?;
    let spec = StreamSpec {
        kind: info.kind,
        video_id: v.video_id.clone(),
        audio_id: v.audio_id.clone(),
        label: Some(v.label.clone()),
    };
    Ok((spec, info.title))
}
