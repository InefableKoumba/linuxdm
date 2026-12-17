use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Response, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use linuxdm_core::checksum::compute_file_checksum_sync;
use linuxdm_core::db::Database;
use linuxdm_core::ipc::{send_ipc_request, IpcServer, PROTOCOL_VERSION};
use linuxdm_core::manager::DownloadManager;
use linuxdm_core::models::{
    AddDownloadRequest, ChecksumType, DownloadStatus, EngineEvent, RefreshLinkRequest,
};
use rand::{RngCore, SeedableRng};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

#[derive(Clone)]
struct TestServerState {
    data: Arc<Vec<u8>>,
    sha256: String,
    etag: Arc<Mutex<String>>,
    /// Per-connection throttle in bytes/sec (0 = unlimited)
    per_conn_bps: Arc<AtomicUsize>,
    /// Drop connection after N bytes for the first K requests
    drop_after_bytes: Arc<AtomicUsize>,
    drops_remaining: Arc<AtomicUsize>,
    /// Return 429 with Retry-After: 1 for first K range requests
    rate_limit_429_remaining: Arc<AtomicUsize>,
    /// Slow down only range starting at 0 (for dynamic segmentation test)
    slow_first_segment: Arc<AtomicBool>,
    /// Mark /expired endpoint as 410 Gone
    expired_gone: Arc<AtomicBool>,
}

async fn start_test_server(size_bytes: usize) -> (SocketAddr, TestServerState) {
    let mut rng = rand::rngs::StdRng::seed_from_u64(42);
    let mut buf = vec![0u8; size_bytes];
    rng.fill_bytes(&mut buf);
    let sha256 = hex::encode(Sha256::digest(&buf));

    let state = TestServerState {
        data: Arc::new(buf),
        sha256,
        etag: Arc::new(Mutex::new("\"etag-v1\"".to_string())),
        per_conn_bps: Arc::new(AtomicUsize::new(0)),
        drop_after_bytes: Arc::new(AtomicUsize::new(0)),
        drops_remaining: Arc::new(AtomicUsize::new(0)),
        rate_limit_429_remaining: Arc::new(AtomicUsize::new(0)),
        slow_first_segment: Arc::new(AtomicBool::new(false)),
        expired_gone: Arc::new(AtomicBool::new(false)),
    };

    let app = Router::new()
        .route("/file.bin", get(serve_file).head(serve_head))
        .route("/no-range.bin", get(serve_no_range).head(serve_no_range_head))
        .route("/auth.bin", get(serve_auth).head(serve_auth_head))
        .route("/redirect", get(serve_redirect).head(serve_redirect))
        .route("/evil-cd", get(serve_evil_cd).head(serve_evil_cd_head))
        .route("/expired.bin", get(serve_expired).head(serve_expired_head))
        .route("/fresh.bin", get(serve_file).head(serve_head))
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (addr, state)
}

fn parse_range(headers: &HeaderMap, total: usize) -> Option<(usize, usize)> {
    let val = headers.get(header::RANGE)?.to_str().ok()?;
    let rest = val.strip_prefix("bytes=")?;
    let (s, e) = rest.split_once('-')?;
    let start: usize = s.parse().ok()?;
    let end: usize = if e.is_empty() {
        total - 1
    } else {
        e.parse::<usize>().ok()?.min(total - 1)
    };
    if start <= end && start < total {
        Some((start, end))
    } else {
        None
    }
}

async fn serve_head(State(st): State<TestServerState>) -> impl IntoResponse {
    let etag = st.etag.lock().unwrap().clone();
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, etag)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::empty())
        .unwrap()
}

async fn serve_file(State(st): State<TestServerState>, headers: HeaderMap) -> impl IntoResponse {
    let total = st.data.len();
    let etag = st.etag.lock().unwrap().clone();

    if let Some((start, end)) = parse_range(&headers, total) {
        // Simulate 429 Retry-After if configured (skip probe bytes=0-0)
        if !(start == 0 && end == 0) && st.rate_limit_429_remaining.load(Ordering::SeqCst) > 0 {
            let prev = st.rate_limit_429_remaining.fetch_sub(1, Ordering::SeqCst);
            if prev > 0 {
                return Response::builder()
                    .status(StatusCode::TOO_MANY_REQUESTS)
                    .header(header::RETRY_AFTER, "1")
                    .body(Body::empty())
                    .unwrap();
            }
        }

        let slice = st.data[start..=end].to_vec();
        let bps = if st.slow_first_segment.load(Ordering::Relaxed) && start == 0 && end > 0 {
            // Make segment 0 deliberately slow (256 KiB/s) so fast workers dynamically split it
            256 * 1024
        } else {
            st.per_conn_bps.load(Ordering::Relaxed)
        };

        let should_drop = !(start == 0 && end == 0)
            && st.drop_after_bytes.load(Ordering::Relaxed) > 0
            && st.drops_remaining.try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                if v > 0 { Some(v - 1) } else { None }
            }).is_ok();
        let drop_at = if should_drop {
            Some(st.drop_after_bytes.load(Ordering::Relaxed))
        } else {
            None
        };

        let body = build_stream_body(slice, bps, drop_at);
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_LENGTH, end - start + 1)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{total}"))
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::ETAG, etag)
            .body(body)
            .unwrap()
    } else {
        let bps = st.per_conn_bps.load(Ordering::Relaxed);
        let body = build_stream_body(st.data.as_ref().clone(), bps, None);
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_LENGTH, total)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::ETAG, etag)
            .body(body)
            .unwrap()
    }
}

fn build_stream_body(data: Vec<u8>, bps: usize, drop_after: Option<usize>) -> Body {
    let chunk_size = 32 * 1024;
    let stream = async_stream_chunks(data, chunk_size, bps, drop_after);
    Body::from_stream(stream)
}

fn async_stream_chunks(
    data: Vec<u8>,
    chunk_size: usize,
    bps: usize,
    drop_after: Option<usize>,
) -> impl futures_util::Stream<Item = std::result::Result<bytes::Bytes, std::io::Error>> {
    futures_util::stream::unfold((data, 0usize), move |(data, offset)| async move {
        if offset >= data.len() {
            return None;
        }
        if let Some(limit) = drop_after {
            if offset >= limit {
                let end_pos = data.len();
                return Some((
                    Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionReset,
                        "simulated connection drop",
                    )),
                    (data, end_pos),
                ));
            }
        }
        let end = (offset + chunk_size).min(data.len());
        let slice = bytes::Bytes::copy_from_slice(&data[offset..end]);
        if bps > 0 {
            let delay_secs = slice.len() as f64 / bps as f64;
            tokio::time::sleep(Duration::from_secs_f64(delay_secs)).await;
        }
        Some((Ok(slice), (data, end)))
    })
}

async fn serve_no_range_head(State(st): State<TestServerState>) -> impl IntoResponse {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len())
        .body(Body::empty())
        .unwrap()
}

async fn serve_no_range(State(st): State<TestServerState>) -> impl IntoResponse {
    // Ignores Range header, always returns 200 OK
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len())
        .body(Body::from(st.data.as_ref().clone()))
        .unwrap()
}

async fn serve_auth_head(State(st): State<TestServerState>, headers: HeaderMap) -> impl IntoResponse {
    if !check_auth(&headers) {
        return Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Body::empty())
            .unwrap();
    }
    serve_head(State(st)).await.into_response()
}

async fn serve_auth(State(st): State<TestServerState>, headers: HeaderMap) -> impl IntoResponse {
    if !check_auth(&headers) {
        return Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Body::empty())
            .unwrap();
    }
    serve_file(State(st), headers).await.into_response()
}

fn check_auth(headers: &HeaderMap) -> bool {
    let has_cookie = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.contains("session=secret_tok"))
        .unwrap_or(false);
    let has_ref = headers
        .get(header::REFERER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s == "https://example.com/downloads")
        .unwrap_or(false);
    has_cookie && has_ref
}

async fn serve_redirect() -> impl IntoResponse {
    Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, "/evil-cd")
        .body(Body::empty())
        .unwrap()
}

async fn serve_evil_cd_head(State(st): State<TestServerState>) -> impl IntoResponse {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; filename=\"../../.bashrc\""),
        )
        .body(Body::empty())
        .unwrap()
}

async fn serve_evil_cd(State(st): State<TestServerState>, headers: HeaderMap) -> impl IntoResponse {
    let mut resp = serve_file(State(st), headers).await.into_response();
    resp.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"../../.bashrc\""),
    );
    resp
}

async fn serve_expired_head(State(st): State<TestServerState>) -> impl IntoResponse {
    if st.expired_gone.load(Ordering::Relaxed) {
        return Response::builder()
            .status(StatusCode::GONE)
            .body(Body::empty())
            .unwrap();
    }
    serve_head(State(st)).await.into_response()
}

async fn serve_expired(State(st): State<TestServerState>, headers: HeaderMap) -> impl IntoResponse {
    if st.expired_gone.load(Ordering::Relaxed) {
        return Response::builder()
            .status(StatusCode::GONE)
            .body(Body::empty())
            .unwrap();
    }
    serve_file(State(st), headers).await.into_response()
}

async fn wait_for_completion(
    mgr: &Arc<DownloadManager>,
    dl_id: i64,
    timeout: Duration,
) -> std::result::Result<linuxdm_core::Download, String> {
    let mut rx = mgr.subscribe_events();
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(dl) = mgr.get_download(dl_id) {
            if dl.status == DownloadStatus::Finished {
                return Ok(dl);
            }
            if dl.status == DownloadStatus::Error {
                return Err(dl.error.unwrap_or_else(|| "unknown error".into()));
            }
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err("Timed out waiting for download".into());
        }
        match tokio::time::timeout(rem.min(Duration::from_millis(200)), rx.recv()).await {
            Ok(Ok(EngineEvent::DownloadFinished { download })) if download.id == dl_id => {
                return Ok(download);
            }
            Ok(Ok(EngineEvent::DownloadError { download, message })) if download.id == dl_id => {
                return Err(message);
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn integration_multi_connection_speed_boost_ac4() {
    // AC-4: On a server limited to 1 MiB/s per connection, 8 connections on an 8 MiB file
    // should achieve >= 5 MiB/s (and far exceed the 1 MiB/s single-connection ceiling).
    let file_size = 8 * 1024 * 1024;
    let (addr, st) = start_test_server(file_size).await;
    st.per_conn_bps.store(1024 * 1024, Ordering::Relaxed);

    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("db.sqlite")).unwrap();
    let mgr = DownloadManager::new(db).unwrap();

    let t8 = Instant::now();
    let dl8 = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/file.bin"),
            save_dir: Some(tmp.path().to_string_lossy().to_string()),
            file_name: Some("fast8.bin".into()),
            connections: Some(8),
            checksum_type: Some(ChecksumType::Sha256),
            checksum: Some(st.sha256.clone()),
            start_now: true,
            ..Default::default()
        })
        .unwrap();
    let finished8 = wait_for_completion(&mgr, dl8.id, Duration::from_secs(15))
        .await
        .unwrap();
    let dur8 = t8.elapsed();

    let actual_sha =
        compute_file_checksum_sync(&finished8.destination_path(), ChecksumType::Sha256).unwrap();
    assert_eq!(actual_sha, st.sha256);

    let speed_mib = (file_size as f64 / (1024.0 * 1024.0)) / dur8.as_secs_f64();
    println!("AC-4 8-connection speed: {speed_mib:.2} MiB/s in {dur8:?}");
    assert!(
        speed_mib >= 5.0,
        "Expected 8-connection speed >= 5.0 MiB/s on 1 MiB/s-per-conn server, got {speed_mib:.2} MiB/s ({dur8:?})"
    );
}

#[tokio::test]
async fn integration_dynamic_segmentation_eng04() {
    let (addr, st) = start_test_server(2 * 1024 * 1024).await;
    st.slow_first_segment.store(true, Ordering::Relaxed);

    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("db.sqlite")).unwrap();
    let mgr = DownloadManager::new(db).unwrap();

    let mut rx = mgr.subscribe_events();
    let dl = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/file.bin"),
            save_dir: Some(tmp.path().to_string_lossy().to_string()),
            file_name: Some("dyn.bin".into()),
            connections: Some(4),
            start_now: true,
            ..Default::default()
        })
        .unwrap();

    let mut max_segments_seen = 0usize;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if Instant::now() > deadline {
            panic!("Timed out waiting for dynamic segmentation test");
        }
        if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
            match ev {
                EngineEvent::DownloadProgress { progress } if progress.download_id == dl.id => {
                    max_segments_seen = max_segments_seen.max(progress.segments.len());
                }
                EngineEvent::DownloadFinished { download } if download.id == dl.id => {
                    let actual_sha =
                        compute_file_checksum_sync(&download.destination_path(), ChecksumType::Sha256)
                            .unwrap();
                    assert_eq!(actual_sha, st.sha256);
                    break;
                }
                EngineEvent::DownloadError { download, message } if download.id == dl.id => {
                    panic!("Download failed: {message}");
                }
                _ => {}
            }
        }
    }

    assert!(
        max_segments_seen > 4,
        "Expected dynamic segmentation to split slow segment (> 4 total segments), saw max {max_segments_seen}"
    );
}

#[tokio::test]
async fn integration_no_range_fallback_eng06() {
    let (addr, st) = start_test_server(512 * 1024).await;
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("db.sqlite")).unwrap();
    let mgr = DownloadManager::new(db).unwrap();

    let dl = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/no-range.bin"),
            save_dir: Some(tmp.path().to_string_lossy().to_string()),
            file_name: Some("noranges.bin".into()),
            connections: Some(8),
            start_now: true,
            ..Default::default()
        })
        .unwrap();

    let finished = wait_for_completion(&mgr, dl.id, Duration::from_secs(10))
        .await
        .unwrap();
    assert!(!finished.resumable, "Expected resumable=false for non-range server");
    let sha = compute_file_checksum_sync(&finished.destination_path(), ChecksumType::Sha256).unwrap();
    assert_eq!(sha, st.sha256);
}

#[tokio::test]
async fn integration_dropped_connections_and_429_retry_ac5_eng08() {
    let (addr, st) = start_test_server(1024 * 1024).await;
    // Drop first 3 connections mid-stream + return 429 Retry-After: 1 on 1 request
    st.drop_after_bytes.store(64 * 1024, Ordering::Relaxed);
    st.drops_remaining.store(3, Ordering::Relaxed);
    st.rate_limit_429_remaining.store(1, Ordering::Relaxed);

    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("db.sqlite")).unwrap();
    let mgr = DownloadManager::new(db).unwrap();

    let dl = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/file.bin"),
            save_dir: Some(tmp.path().to_string_lossy().to_string()),
            file_name: Some("resilient.bin".into()),
            connections: Some(4),
            start_now: true,
            ..Default::default()
        })
        .unwrap();

    let finished = wait_for_completion(&mgr, dl.id, Duration::from_secs(20))
        .await
        .unwrap();
    let sha = compute_file_checksum_sync(&finished.destination_path(), ChecksumType::Sha256).unwrap();
    assert_eq!(sha, st.sha256);
}

#[tokio::test]
async fn integration_pause_crash_resume_and_etag_change_ac6_eng07() {
    let (addr, st) = start_test_server(2 * 1024 * 1024).await;
    st.per_conn_bps.store(256 * 1024, Ordering::Relaxed);

    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("resume.sqlite");
    let dl_id = {
        let db = Database::open(&db_path).unwrap();
        let mgr = DownloadManager::new(db).unwrap();
        let dl = mgr
            .add_download(AddDownloadRequest {
                url: format!("http://{addr}/file.bin"),
                save_dir: Some(tmp.path().to_string_lossy().to_string()),
                file_name: Some("resumable.bin".into()),
                connections: Some(2),
                start_now: true,
                ..Default::default()
            })
            .unwrap();

        // Let it download for ~1.5s (~768 KiB) then pause (simulating restart)
        tokio::time::sleep(Duration::from_millis(1600)).await;
        mgr.pause_download(dl.id).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;

        let paused = mgr.get_download(dl.id).unwrap();
        assert!(paused.downloaded > 100 * 1024, "Expected persisted progress > 100 KiB, got {}", paused.downloaded);
        dl.id
    };

    // First verify ETag change is detected (ENG-07)
    *st.etag.lock().unwrap() = "\"etag-v2-changed\"".to_string();
    {
        let db = Database::open(&db_path).unwrap();
        let mgr = DownloadManager::new(db).unwrap();
        mgr.resume_download(dl_id).unwrap();
        let err = wait_for_completion(&mgr, dl_id, Duration::from_secs(10))
            .await
            .unwrap_err();
        assert!(
            err.contains("ETag changed"),
            "Expected ETag mismatch error, got: {err}"
        );
    }

    // Restore original ETag and resume to completion with fresh manager (AC-6)
    *st.etag.lock().unwrap() = "\"etag-v1\"".to_string();
    st.per_conn_bps.store(0, Ordering::Relaxed);
    {
        let db = Database::open(&db_path).unwrap();
        let mgr = DownloadManager::new(db).unwrap();
        let before = mgr.get_download(dl_id).unwrap().downloaded;
        assert!(before > 100 * 1024);
        mgr.resume_download(dl_id).unwrap();
        let finished = wait_for_completion(&mgr, dl_id, Duration::from_secs(10))
            .await
            .unwrap();
        let sha =
            compute_file_checksum_sync(&finished.destination_path(), ChecksumType::Sha256).unwrap();
        assert_eq!(sha, st.sha256);
    }
}

#[tokio::test]
async fn integration_cookie_auth_and_secret_purge_ac3() {
    let (addr, st) = start_test_server(512 * 1024).await;
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("auth.sqlite")).unwrap();
    let mgr = DownloadManager::new(db.clone()).unwrap();

    let dl = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/auth.bin"),
            referrer: Some("https://example.com/downloads".into()),
            cookies: Some("session=secret_tok; theme=dark".into()),
            save_dir: Some(tmp.path().to_string_lossy().to_string()),
            file_name: Some("protected.bin".into()),
            connections: Some(4),
            start_now: true,
            ..Default::default()
        })
        .unwrap();

    let finished = wait_for_completion(&mgr, dl.id, Duration::from_secs(10))
        .await
        .unwrap();
    let sha = compute_file_checksum_sync(&finished.destination_path(), ChecksumType::Sha256).unwrap();
    assert_eq!(sha, st.sha256);

    // NFR-S2: Secrets MUST be deleted once download finishes
    assert!(db.get_secrets(dl.id).unwrap().is_none());
}

#[tokio::test]
async fn integration_redirect_and_malicious_content_disposition_ac7() {
    let (addr, st) = start_test_server(256 * 1024).await;
    let tmp = tempfile::tempdir().unwrap();
    let save_dir = tmp.path().join("downloads");
    std::fs::create_dir_all(&save_dir).unwrap();

    let db = Database::open(&tmp.path().join("cd.sqlite")).unwrap();
    let mgr = DownloadManager::new(db).unwrap();

    // Pass URL with no explicit filename so Content-Disposition is used
    let dl = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/redirect"),
            save_dir: Some(save_dir.to_string_lossy().to_string()),
            file_name: Some("download".into()),
            connections: Some(2),
            start_now: true,
            ..Default::default()
        })
        .unwrap();

    let finished = wait_for_completion(&mgr, dl.id, Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(finished.file_name, ".bashrc");
    assert_eq!(finished.destination_path(), save_dir.join(".bashrc"));
    assert!(save_dir.join(".bashrc").exists());
    // Ensure nothing was written outside save_dir
    assert!(!tmp.path().join(".bashrc").exists());
    let sha = compute_file_checksum_sync(&finished.destination_path(), ChecksumType::Sha256).unwrap();
    assert_eq!(sha, st.sha256);
}

#[tokio::test]
async fn integration_refresh_address_uc7() {
    let (addr, st) = start_test_server(2 * 1024 * 1024).await;
    st.per_conn_bps.store(256 * 1024, Ordering::Relaxed);

    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("refresh.sqlite")).unwrap();
    let mgr = DownloadManager::new(db).unwrap();

    let dl = mgr
        .add_download(AddDownloadRequest {
            url: format!("http://{addr}/expired.bin"),
            save_dir: Some(tmp.path().to_string_lossy().to_string()),
            file_name: Some("refreshed.bin".into()),
            connections: Some(2),
            start_now: true,
            ..Default::default()
        })
        .unwrap();

    tokio::time::sleep(Duration::from_millis(1400)).await;
    mgr.pause_download(dl.id).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Expire old link (410 Gone)
    st.expired_gone.store(true, Ordering::Relaxed);
    st.per_conn_bps.store(0, Ordering::Relaxed);

    let progress_before = mgr.get_download(dl.id).unwrap().downloaded;
    assert!(progress_before > 50 * 1024);

    // Attach fresh URL and continue the same partial file
    mgr.refresh_address(RefreshLinkRequest {
        download_id: dl.id,
        new_url: format!("http://{addr}/fresh.bin"),
        referrer: None,
        cookies: None,
        user_agent: None,
        headers: Default::default(),
    })
    .await
    .unwrap();

    let finished = wait_for_completion(&mgr, dl.id, Duration::from_secs(10))
        .await
        .unwrap();
    let sha = compute_file_checksum_sync(&finished.destination_path(), ChecksumType::Sha256).unwrap();
    assert_eq!(sha, st.sha256);
}

#[tokio::test]
async fn integration_unix_socket_ipc_and_permissions() {
    let tmp = tempfile::tempdir().unwrap();
    let sock = tmp.path().join("ipc.sock");
    let db = Database::open_in_memory().unwrap();
    let mgr = DownloadManager::new(db).unwrap();

    let _server = IpcServer::bind_and_spawn(sock.clone(), mgr.clone(), false).unwrap();
    #[cfg(unix)]
    {
        let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "IPC socket must have 0600 permissions (NFR-S1)");
    }

    let ping = send_ipc_request(&sock, &serde_json::json!({ "v": PROTOCOL_VERSION, "type": "ping" }))
        .await
        .unwrap();
    assert!(ping.ok);
    assert!(ping.app_version.is_some());

    // Unsupported version returns UNSUPPORTED_VERSION (IPC-04)
    let bad_ver = send_ipc_request(&sock, &serde_json::json!({ "v": 99, "type": "ping" }))
        .await
        .unwrap();
    assert!(!bad_ver.ok);
    assert_eq!(bad_ver.error.as_deref(), Some("UNSUPPORTED_VERSION"));
}

#[tokio::test]
async fn integration_add_download_from_non_tokio_thread() {
    let (addr, st) = start_test_server(256 * 1024).await;
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("offthread.sqlite")).unwrap();
    let mgr = DownloadManager::new(db).unwrap();

    // Simulate calling add_download from GTK main thread (no Tokio runtime context on caller thread)
    let mgr_clone = mgr.clone();
    let save_dir = tmp.path().to_string_lossy().to_string();
    let url = format!("http://{addr}/file.bin");
    let dl = std::thread::spawn(move || {
        mgr_clone
            .add_download(AddDownloadRequest {
                url,
                save_dir: Some(save_dir),
                file_name: Some("from-gtk-thread.bin".into()),
                connections: Some(4),
                start_now: true,
                ..Default::default()
            })
            .unwrap()
    })
    .join()
    .expect("add_download must not panic on non-Tokio thread");

    let finished = wait_for_completion(&mgr, dl.id, Duration::from_secs(10))
        .await
        .unwrap();
    let sha = compute_file_checksum_sync(&finished.destination_path(), ChecksumType::Sha256).unwrap();
    assert_eq!(sha, st.sha256);
}
