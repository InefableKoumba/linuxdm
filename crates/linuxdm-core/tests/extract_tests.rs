#![cfg(unix)]
//! Web-page downloads through yt-dlp, end to end, with a fake `yt-dlp` script that lists
//! formats served by a local HTTP server. Skipped when ffmpeg is not installed.

use axum::body::Body;
use axum::extract::{Path as AxPath, State};
use axum::http::{header, HeaderMap, Method, Response, StatusCode};
use axum::routing::any;
use axum::Router;
use linuxdm_core::db::Database;
use linuxdm_core::manager::DownloadManager;
use linuxdm_core::models::{AddDownloadRequest, DownloadStatus, StreamKind, StreamSpec};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

#[derive(Clone)]
struct Cdn {
    root: PathBuf,
    range_requests: Arc<AtomicUsize>,
    violations: Arc<Mutex<Vec<String>>>,
}

async fn serve(State(st): State<Cdn>, method: Method, AxPath(name): AxPath<String>, headers: HeaderMap) -> Response<Body> {
    // Media must be fetched with yt-dlp's headers and without the page's cookies.
    if headers.get("x-test").is_none() {
        st.violations.lock().unwrap().push(format!("{name}: missing X-Test header"));
        return Response::builder().status(StatusCode::FORBIDDEN).body(Body::empty()).unwrap();
    }
    if headers.get(header::COOKIE).is_some() {
        st.violations.lock().unwrap().push(format!("{name}: page cookie leaked to CDN"));
    }
    let Ok(data) = std::fs::read(st.root.join(&name)) else {
        return Response::builder().status(StatusCode::NOT_FOUND).body(Body::empty()).unwrap();
    };
    let total = data.len();
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes="))
        .and_then(|v| v.split_once('-'))
        .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok().unwrap_or(total - 1).min(total - 1))));
    let builder = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, "application/octet-stream");
    if method == Method::HEAD {
        return builder.header(header::CONTENT_LENGTH, total).body(Body::empty()).unwrap();
    }
    match range {
        Some((start, end)) if start <= end && start < total => {
            st.range_requests.fetch_add(1, Ordering::Relaxed);
            builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{total}"))
                .body(Body::from(data[start..=end].to_vec()))
                .unwrap()
        }
        _ => builder.body(Body::from(data)).unwrap(),
    }
}

fn ffmpeg(dir: &Path, args: &[&str]) {
    let out = Command::new("ffmpeg")
        .current_dir(dir)
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

fn probe_streams(path: &Path) -> (Vec<String>, Option<u64>) {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=codec_type,height", "-of", "json"])
        .arg(path)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut kinds = Vec::new();
    let mut height = None;
    for s in v["streams"].as_array().unwrap() {
        kinds.push(s["codec_type"].as_str().unwrap().to_string());
        if s["codec_type"] == "video" {
            height = s["height"].as_u64();
        }
    }
    kinds.sort();
    (kinds, height)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn page_download_through_ytdlp_formats() {
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        eprintln!("ffmpeg not installed; skipping");
        return;
    }
    let media = tempfile::tempdir().unwrap();
    ffmpeg(media.path(), &[
        "-f", "lavfi", "-i", "testsrc=size=1280x720:rate=25", "-f", "lavfi", "-i", "sine=frequency=440",
        "-t", "6", "-vf", "noise=alls=40:allf=t", "-c:v", "libx264", "-b:v", "3M", "-pix_fmt", "yuv420p", "-c:a", "aac", "src.mp4",
    ]);
    ffmpeg(media.path(), &["-i", "src.mp4", "-an", "-c", "copy", "video720.mp4"]);
    ffmpeg(media.path(), &["-i", "src.mp4", "-vn", "-c", "copy", "audio.m4a"]);
    ffmpeg(media.path(), &["-i", "src.mp4", "-vf", "scale=640:360", "-c:v", "libx264", "-c:a", "copy", "muxed360.mp4"]);

    let cdn = Cdn {
        root: media.path().to_path_buf(),
        range_requests: Arc::new(AtomicUsize::new(0)),
        violations: Arc::new(Mutex::new(Vec::new())),
    };
    let app = Router::new().route("/:name", any(serve)).with_state(cdn.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    // Fake yt-dlp: logs its arguments and the cookie file, prints formats on our CDN.
    let tools = tempfile::tempdir().unwrap();
    let log = tools.path().join("calls.log");
    let json = serde_json::json!({
        "title": "My Test Video",
        "duration": 6.0,
        "webpage_url": "https://video.example/watch?v=abc",
        "formats": [
            {"format_id": "sb0", "protocol": "mhtml", "vcodec": "none", "acodec": "none", "url": "https://x/sb"},
            {"format_id": "140", "url": format!("http://{addr}/audio.m4a"), "protocol": "https",
             "vcodec": "none", "acodec": "mp4a.40.2", "tbr": 128,
             "http_headers": {"X-Test": "1", "User-Agent": "FakeUA"}},
            {"format_id": "18", "url": format!("http://{addr}/muxed360.mp4"), "protocol": "https",
             "vcodec": "avc1", "acodec": "mp4a.40.2", "height": 360, "width": 640, "tbr": 600,
             "http_headers": {"X-Test": "1"}},
            {"format_id": "136", "url": format!("http://{addr}/video720.mp4"), "protocol": "https",
             "vcodec": "avc1.4d401f", "acodec": "none", "height": 720, "width": 1280, "fps": 25, "tbr": 3000,
             "downloader_options": {"http_chunk_size": 262144},
             "http_headers": {"X-Test": "1", "User-Agent": "FakeUA"}}
        ]
    });
    let script = tools.path().join("yt-dlp");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho \"ARGS $*\" >> '{log}'\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = --cookies ]; then echo \"COOKIES $(cat \"$2\" | tr '\\t\\n' '| ')\" >> '{log}'; fi\n  shift\ndone\ncat <<'JSON'\n{json}\nJSON\n",
            log = log.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("LINUXDM_YTDLP", &script);

    let out = tempfile::tempdir().unwrap();
    let db = Database::open(&out.path().join("db.sqlite")).unwrap();
    let mgr = DownloadManager::new(db).unwrap();
    let page = "https://video.example/watch?v=abc";
    let cookies = "SID=secret1; PREF=hl=en";

    // Quality list from the page.
    let info = mgr.probe_stream(page, None, Some(cookies), None, HashMap::new()).await.unwrap();
    assert_eq!(info.kind, StreamKind::Page);
    assert_eq!(info.title.as_deref(), Some("My Test Video"));
    let labels: Vec<_> = info.variants.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(labels, ["720p", "360p", "Audio only"]);
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(calls.contains(&format!("-- {page}")), "URL passed after --: {calls}");
    assert!(calls.contains("SID|secret1"), "cookies go through a cookie file: {calls}");
    assert!(
        calls.lines().filter(|l| l.starts_with("ARGS")).all(|l| !l.contains("secret1")),
        "cookies never on the command line: {calls}"
    );

    // Download 720p: separate video + audio, merged.
    let best = &info.variants[0];
    let dl = mgr
        .add_download(AddDownloadRequest {
            url: page.into(),
            page_title: info.title.clone(),
            cookies: Some(cookies.into()),
            save_dir: Some(out.path().to_string_lossy().to_string()),
            connections: Some(4),
            stream: Some(StreamSpec {
                kind: StreamKind::Page,
                video_id: best.video_id.clone(),
                audio_id: best.audio_id.clone(),
                label: Some(best.label.clone()),
            }),
            start_now: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(dl.file_name, "My Test Video [720p].mp4");

    let deadline = Instant::now() + Duration::from_secs(60);
    let done = loop {
        let d = mgr.get_download(dl.id).unwrap();
        match d.status {
            DownloadStatus::Finished => break d,
            DownloadStatus::Error => panic!("download failed: {:?}", d.error),
            _ => {}
        }
        assert!(Instant::now() < deadline, "timed out");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let (kinds, height) = probe_streams(&done.destination_path());
    assert_eq!(kinds, ["audio", "video"]);
    assert_eq!(height, Some(720));
    let video_size = std::fs::metadata(media.path().join("video720.mp4")).unwrap().len();
    assert!(video_size > 4 * 262_144, "fixture should span several chunks");
    assert!(
        cdn.range_requests.load(Ordering::Relaxed) as u64 >= video_size / 262_144,
        "video fetched in parallel byte-range chunks"
    );
    assert!(cdn.violations.lock().unwrap().is_empty(), "{:?}", cdn.violations.lock().unwrap());
    // Extraction ran again for the download itself (fresh URLs every start).
    assert!(std::fs::read_to_string(&log).unwrap().matches("ARGS").count() >= 2);

    // No yt-dlp installed: a clear message.
    std::env::set_var("LINUXDM_YTDLP", tools.path().join("missing"));
    let err = mgr.probe_stream(page, None, None, None, HashMap::new()).await.unwrap_err();
    assert!(err.to_string().contains("Install yt-dlp"), "{err}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn managed_ytdlp_installer_verifies_sha256_and_executes() {
    use sha2::{Digest, Sha256};

    let release_dir = tempfile::tempdir().unwrap();
    let script_body = b"#!/bin/sh\necho '2026.12.16'\n";
    let good_hash = hex::encode(Sha256::digest(script_body));
    std::fs::write(release_dir.path().join("yt-dlp_linux"), script_body).unwrap();
    std::fs::write(
        release_dir.path().join("SHA2-256SUMS"),
        format!("{good_hash}  yt-dlp_linux\n"),
    )
    .unwrap();

    let root = release_dir.path().to_path_buf();
    let app = Router::new().route(
        "/:name",
        axum::routing::get(move |AxPath(name): AxPath<String>| {
            let root = root.clone();
            async move {
                match std::fs::read(root.join(&name)) {
                    Ok(bytes) => Response::builder().status(StatusCode::OK).body(Body::from(bytes)).unwrap(),
                    Err(_) => Response::builder().status(StatusCode::NOT_FOUND).body(Body::empty()).unwrap(),
                }
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let client = reqwest::Client::new();
    let install_dir = tempfile::tempdir().unwrap();
    let dest = install_dir.path().join("bin/yt-dlp");
    let base = format!("http://{addr}");

    // 1. Valid checksum: installs atomically, sets +x, and smoke-tests `--version`.
    let version = linuxdm_core::extract::install_ytdlp_from_base_url(&client, &base, &dest, "yt-dlp_linux")
        .await
        .unwrap();
    assert_eq!(version, "2026.12.16");
    assert!(dest.is_file());
    let mode = std::fs::metadata(&dest).unwrap().permissions().mode();
    assert_eq!(mode & 0o111, 0o111);

    // 2. Tampered checksum: rejected before replacing the installed file.
    let bad_hash = "0".repeat(64);
    std::fs::write(
        release_dir.path().join("SHA2-256SUMS"),
        format!("{bad_hash}  yt-dlp_linux\n"),
    )
    .unwrap();
    let bad_dest = install_dir.path().join("bin/yt-dlp-bad");
    let err = linuxdm_core::extract::install_ytdlp_from_base_url(&client, &base, &bad_dest, "yt-dlp_linux")
        .await
        .unwrap_err();
    assert!(err.to_string().to_lowercase().contains("checksum"), "{err}");
    assert!(!bad_dest.exists());
}
