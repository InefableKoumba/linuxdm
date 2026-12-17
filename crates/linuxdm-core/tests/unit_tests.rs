use linuxdm_core::browser_host::{build_chromium_manifest, build_firefox_manifest};
use linuxdm_core::checksum::{compute_file_checksum_sync, verify_file_checksum};
use linuxdm_core::db::Database;
use linuxdm_core::engine::{backoff_duration, compute_initial_segment_count, is_retryable_status, parse_retry_after};
use linuxdm_core::filename::{
    classify_file, filename_from_url, parse_content_disposition, resolve_filename_conflict,
    safe_destination_path, sanitize_filename, sanitize_windows_filename,
};
use linuxdm_core::ipc::{
    read_native_message, windows_pipe_name_for_path, write_native_message, MAX_IPC_MESSAGE_BYTES,
};
use linuxdm_core::models::{
    AppSettings, Category, ChecksumType, Download, DownloadSecrets, DownloadStatus,
    FileConflictPolicy, Segment,
};
use linuxdm_core::rate_limit::RateLimiter;
use chrono::Utc;
use reqwest::header::HeaderValue;
use reqwest::StatusCode;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::time::{Duration, Instant};

#[test]
fn test_content_disposition_parsing() {
    assert_eq!(
        parse_content_disposition("attachment; filename=\"ubuntu-24.04.iso\""),
        Some("ubuntu-24.04.iso".to_string())
    );
    assert_eq!(
        parse_content_disposition("attachment; filename=plain.tar.gz"),
        Some("plain.tar.gz".to_string())
    );
    // RFC 5987 filename*= takes precedence over filename=
    assert_eq!(
        parse_content_disposition(
            "attachment; filename=\"fallback.txt\"; filename*=UTF-8''hello%20w%C3%B6rld.pdf"
        ),
        Some("hello wörld.pdf".to_string())
    );
    assert_eq!(
        parse_content_disposition("attachment; filename=\"../../.bashrc\""),
        Some("../../.bashrc".to_string())
    );
}

#[test]
fn test_filename_sanitization_and_path_traversal() {
    // Acceptance Criterion 7: malicious Content-Disposition "../../.bashrc" -> ".bashrc"
    assert_eq!(sanitize_filename("../../.bashrc"), ".bashrc");
    assert_eq!(sanitize_filename("..\\..\\Windows\\system.ini"), "system.ini");
    assert_eq!(sanitize_filename("/etc/passwd"), "passwd");
    assert_eq!(sanitize_filename(".."), "download");
    assert_eq!(sanitize_filename("."), "download");
    assert_eq!(sanitize_filename("   "), "download");
    assert_eq!(sanitize_filename("bad\x00name\r\n.zip"), "badname.zip");

    let tmp = tempfile::tempdir().unwrap();
    let safe = safe_destination_path(tmp.path(), "../../.bashrc").unwrap();
    assert_eq!(safe, tmp.path().join(".bashrc"));
    assert_eq!(safe.parent(), Some(tmp.path()));

    // Windows NTFS filename rules: illegal chars, trailing dots/spaces, and reserved DOS device names
    assert_eq!(
        sanitize_windows_filename("Batman: Knightfall? \"Part 2\" | <HD>.mp4"),
        "Batman_ Knightfall_ _Part 2_ _ _HD_.mp4"
    );
    assert_eq!(sanitize_windows_filename("trailing.dots..  "), "trailing.dots");
    assert_eq!(sanitize_windows_filename("CON"), "_CON");
    assert_eq!(sanitize_windows_filename("nul.txt"), "_nul.txt");
    assert_eq!(sanitize_windows_filename("COM1.mp4"), "_COM1.mp4");
    assert_eq!(sanitize_windows_filename("..."), "download");

    // Windows Named Pipe path normalization
    assert_eq!(
        windows_pipe_name_for_path(Path::new(r"\\.\pipe\linuxdm-ipc-alice")),
        r"\\.\pipe\linuxdm-ipc-alice"
    );
    let mapped = windows_pipe_name_for_path(Path::new(r"C:\Temp\ipc.sock"));
    assert!(mapped.starts_with(r"\\.\pipe\linuxdm-ipc-"), "{mapped}");
    assert_eq!(mapped, windows_pipe_name_for_path(Path::new(r"C:\Temp\ipc.sock")));
}

#[test]
fn test_filename_from_url_and_conflict_resolution() {
    assert_eq!(
        filename_from_url("https://cdn.example.com/releases/my%20app-1.0.deb?sig=abc"),
        "my app-1.0.deb"
    );

    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("archive.tar.gz"), b"x").unwrap();
    let renamed = resolve_filename_conflict(tmp.path(), "archive.tar.gz", FileConflictPolicy::Rename).unwrap();
    assert_eq!(renamed, "archive (1).tar.gz");

    let overwrite = resolve_filename_conflict(tmp.path(), "archive.tar.gz", FileConflictPolicy::Overwrite).unwrap();
    assert_eq!(overwrite, "archive.tar.gz");

    let ask = resolve_filename_conflict(tmp.path(), "archive.tar.gz", FileConflictPolicy::Ask);
    assert!(ask.is_err());
}

#[test]
fn test_category_classification() {
    let settings = AppSettings::default();
    assert_eq!(classify_file("movie.mkv", &settings).0, Category::Video);
    assert_eq!(classify_file("ubuntu.iso", &settings).0, Category::Compressed);
    assert_eq!(classify_file("linuxdm.AppImage", &settings).0, Category::Programs);
    assert_eq!(classify_file("report.pdf", &settings).0, Category::Documents);
    assert_eq!(classify_file("song.flac", &settings).0, Category::Music);
    assert_eq!(classify_file("unknown.xyz", &settings).0, Category::Other);
}

#[tokio::test]
async fn test_checksum_verification() {
    let tmp = tempfile::tempdir().unwrap();
    let file_path = tmp.path().join("sample.bin");
    std::fs::write(&file_path, b"hello linuxdm").unwrap();

    let sha256 = compute_file_checksum_sync(&file_path, ChecksumType::Sha256).unwrap();
    let md5 = compute_file_checksum_sync(&file_path, ChecksumType::Md5).unwrap();
    let sha1 = compute_file_checksum_sync(&file_path, ChecksumType::Sha1).unwrap();

    verify_file_checksum(&file_path, ChecksumType::Sha256, &sha256.to_uppercase()).await.unwrap();
    verify_file_checksum(&file_path, ChecksumType::Md5, &md5).await.unwrap();
    verify_file_checksum(&file_path, ChecksumType::Sha1, &sha1).await.unwrap();

    assert!(verify_file_checksum(&file_path, ChecksumType::Sha256, "0000").await.is_err());
}

#[tokio::test]
async fn test_rate_limiter_enforces_speed_and_updates_live() {
    // 200 KiB/s limit; burst is ~50 KiB; consuming 150 KiB should take roughly ~0.4-0.6s
    let limiter = RateLimiter::new(Some(200 * 1024));
    let start = Instant::now();
    for _ in 0..10 {
        limiter.acquire(16 * 1024).await;
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(300),
        "Expected throttling delay >= 300ms, got {:?}",
        elapsed
    );

    // Live remove limit -> instant acquire
    limiter.set_limit(None);
    let fast_start = Instant::now();
    limiter.acquire(1024 * 1024).await;
    assert!(fast_start.elapsed() < Duration::from_millis(50));
}

#[test]
fn test_retry_status_and_backoff() {
    assert!(is_retryable_status(StatusCode::INTERNAL_SERVER_ERROR));
    assert!(is_retryable_status(StatusCode::SERVICE_UNAVAILABLE));
    assert!(is_retryable_status(StatusCode::REQUEST_TIMEOUT));
    assert!(is_retryable_status(StatusCode::TOO_MANY_REQUESTS));
    assert!(!is_retryable_status(StatusCode::NOT_FOUND));
    assert!(!is_retryable_status(StatusCode::FORBIDDEN));
    assert!(!is_retryable_status(StatusCode::GONE));

    let ra = parse_retry_after(Some(&HeaderValue::from_static("3")));
    assert_eq!(ra, Some(Duration::from_secs(3)));
    assert_eq!(backoff_duration(1, 60, ra), Duration::from_secs(3));
    assert_eq!(backoff_duration(1, 60, None), Duration::from_millis(500));
    assert_eq!(backoff_duration(10, 60, None), Duration::from_secs(60));
}

#[test]
fn test_initial_segment_count() {
    assert_eq!(compute_initial_segment_count(50 * 1024, 8), 1);
    assert_eq!(compute_initial_segment_count(10 * 1024 * 1024, 8), 8);
    assert_eq!(compute_initial_segment_count(100 * 1024 * 1024, 64), 32);
}

#[test]
fn test_database_persistence_and_secret_purge() {
    let db = Database::open_in_memory().unwrap();
    let dl = Download {
        stream: None,
        id: 0,
        url: "https://example.com/file.iso".into(),
        final_url: None,
        referrer: Some("https://example.com".into()),
        page_url: None,
        page_title: None,
        file_name: "file.iso".into(),
        save_dir: "/tmp".into(),
        mime: None,
        size: Some(1024),
        downloaded: 0,
        status: DownloadStatus::Downloading,
        resumable: true,
        etag: Some("\"abc\"".into()),
        last_modified: None,
        connections: 8,
        speed_limit: None,
        queue_id: 1,
        queue_position: 0,
        category: Category::Compressed,
        checksum_type: None,
        checksum: None,
        error: None,
        created_at: Utc::now(),
        finished_at: None,
    };
    let sec = DownloadSecrets {
        download_id: 0,
        cookies: Some("session=topsecret".into()),
        user_agent: Some("TestUA".into()),
        headers: HashMap::new(),
        auth: None,
    };

    let id = db.insert_download(&dl, Some(&sec)).unwrap();
    assert!(db.get_secrets(id).unwrap().is_some());

    // Save segments and verify reload
    let segs = vec![
        Segment { download_id: id, index: 0, start: 0, end: 511, done: 256, updated_at: Utc::now() },
        Segment { download_id: id, index: 1, start: 512, end: 1023, done: 128, updated_at: Utc::now() },
    ];
    db.save_segments(id, &segs, 384).unwrap();
    let loaded_segs = db.get_segments(id).unwrap();
    assert_eq!(loaded_segs.len(), 2);
    assert_eq!(loaded_segs[0].done, 256);

    // Crash recovery transitions downloading -> paused
    let recovered = db.recover_interrupted_downloads().unwrap();
    assert_eq!(recovered, vec![id]);
    assert_eq!(db.get_download(id).unwrap().status, DownloadStatus::Paused);

    // NFR-S2: Marking finished deletes secrets immediately
    db.update_download_status(id, DownloadStatus::Finished, None).unwrap();
    assert!(db.get_secrets(id).unwrap().is_none());
}

#[test]
fn test_native_messaging_framing() {
    let payload = br#"{"v":1,"type":"ping"}"#;
    let mut wire = Vec::new();
    write_native_message(&mut wire, payload).unwrap();
    assert_eq!(u32::from_le_bytes(wire[0..4].try_into().unwrap()) as usize, payload.len());

    let mut cursor = Cursor::new(wire);
    let decoded = read_native_message(&mut cursor).unwrap().unwrap();
    assert_eq!(decoded, payload);
    assert!(read_native_message(&mut cursor).unwrap().is_none());

    // Reject oversized messages (> 1 MiB)
    let too_big = vec![b'a'; MAX_IPC_MESSAGE_BYTES + 1];
    let mut sink = Vec::new();
    assert!(write_native_message(&mut sink, &too_big).is_err());
}

#[test]
fn test_browser_manifest_generation() {
    let cm = build_chromium_manifest(Path::new("/usr/bin/linuxdm-host"), &["abcd1234".into()]);
    assert_eq!(cm["name"], "com.linuxdm.host");
    assert_eq!(cm["allowed_origins"][0], "chrome-extension://abcd1234/");

    let fm = build_firefox_manifest(Path::new("/usr/bin/linuxdm-host"));
    assert_eq!(fm["allowed_extensions"][0], "linuxdm@linuxdm.org");
}
