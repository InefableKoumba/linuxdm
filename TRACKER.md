# LinuxDM — Project Build Tracker

> Living progress tracker for building **LinuxDM** according to [LinuxDM-Project-Requirements.md](./LinuxDM-Project-Requirements.md).

## Overall Progress

| Phase | Milestone | Status | Notes |
|---|---|---|---|
| 1 | Workspace & Project Scaffolding | ✅ Done | Cargo workspace, directory layout, tracker |
| 2 | Core Engine & SQLite Persistence (`linuxdm-core`) | ✅ Done | Probing, dynamic segmentation, resume, retry, rate limit, checksums, queues, scheduler, D-Bus |
| 3 | IPC Protocol, Native Host & CLI (`linuxdm-host`, `linuxdm-cli`) | ✅ Done | Unix socket server (0600), 4-byte LE native messaging shim, CLI commands, host manifest installer |
| 4 | Engine Unit & Integration Test Suite | ✅ Done | 11 unit + 9 integration tests passing (AC-3, AC-4, AC-5, AC-6, AC-7, ENG-04..14) |
| 5 | Tauri 2 Desktop Application (`app/`) | ✅ Done | Native-feeling React/TS UI, `ksni` D-Bus tray, notifications, segment inspector, batch picker, settings |
| 6 | Manifest V3 Browser Extension (`extension/`) | ✅ Done | TypeScript + Vite MV3 extension, capture rules, fallback, context menus, popup, options, 8 Vitest tests |
| 7 | Packaging, CI & Documentation | ✅ Done | `.deb`, `.rpm`, AppImage, AUR scripts, GitHub Actions CI, `README.md`, `CHROMEWEBSTORE.md` |
| 8 | Final End-to-End Verification | ✅ Done | Full workspace binaries linked, 28 automated tests passing, live Native Messaging host -> daemon roundtrip verified |
| 10 | Video-site downloads via optional yt-dlp | ✅ Done | yt-dlp lists formats only; LinuxDM's parallel chunk engine downloads; extension "This page" entry, app dialog, CLI |
| 9 | Streaming Video Capture (EXT-11, ENG-16) | ✅ Done | Browser media detection + video button, HLS/DASH quality picker (extension, app, CLI), parallel chunk engine, AES-128, ffmpeg merge, DRM refusal |

---

## Detailed Requirements Checklist

### Browser Extension (`EXT-*`)
- [x] **EXT-01** Manifest V3 extension for Chrome, Chromium, Brave, Edge, Vivaldi, Opera (`extension/manifest.json`)
- [x] **EXT-02** Catch new downloads (`onDeterminingFilename`), hand off to LinuxDM, cancel & erase browser item only after ack
- [x] **EXT-03** Configurable capture rules (extensions, min size, MIME types, site allow/block lists) in options page
- [x] **EXT-04** Skip `blob:`, `data:`, `file:`, and extension URLs
- [x] **EXT-05** Send URL, final URL, referrer, page URL/title, cookies, UA, suggested filename, size, MIME
- [x] **EXT-06** Graceful fallback to browser download + one-time setup notice when host/app unreachable
- [x] **EXT-07** Context menu items ("Download with LinuxDM", "Download all links on this page") with toast/notification confirmation
- [x] **EXT-08** Modifier key (`Alt`) click bypass tracked via content script + `chrome.storage.session`
- [x] **EXT-09** Toolbar popup toggle + live connection status indicator (`connected` / `app_not_running` / `host_not_installed`)
- [x] **EXT-10** "Download all links" batch handoff to app picker (`add_batch`)
- [x] **EXT-11** Media detection via `webRequest` (HLS/DASH manifests, large video/audio files) with per-tab list, badge count, "Download video" button over players, quality list, and `blob:` player context-menu fallback
- [x] **EXT-13** Minimal permissions documented in `extension/CHROMEWEBSTORE.md`

### Native Host & IPC (`IPC-*`)
- [x] **IPC-01** Standard Native Messaging 4-byte LE framing + UTF-8 JSON, capped at 1 MB
- [x] **IPC-02** Manifest `allowed_origins` restricted to configured extension IDs
- [x] **IPC-03** Unix socket at `$XDG_RUNTIME_DIR/linuxdm/ipc.sock` (0600), auto-start app + 5 s retry
- [x] **IPC-04** Versioned protocol (`"v": 1`), unknown fields ignored, clear `UNSUPPORTED_VERSION` error
- [x] **IPC-05** Message types: `add_download`, `add_batch`, `ping`, `refresh_link`
- [x] **IPC-06** Secrets (cookies, auth, headers) never logged or passed via CLI arguments

### Download Engine (`ENG-*`)
- [x] **ENG-01** HTTP/HTTPS with HTTP/1.1 & HTTP/2 (`reqwest` + `rustls-tls-native-roots`)
- [x] **ENG-02** Server probe: size, `Accept-Ranges`, `ETag`, `Last-Modified`, RFC 5987 `Content-Disposition`
- [x] **ENG-03** Multi-connection segmented downloads (1–32, default 8)
- [x] **ENG-04** Dynamic segmentation (split largest remaining part on worker completion)
- [x] **ENG-05** Preallocated `.part` file (`fallocate`) with positional `pwrite`, atomic rename on finish
- [x] **ENG-06** Single-connection fallback when server lacks `Range` support ("Resume not supported")
- [x] **ENG-07** Persistent segment progress (≤ 1 s checkpoint & on pause) + `ETag`/`Last-Modified`/size check on resume
- [x] **ENG-08** Exponential backoff retries (default 10, max 60 s), 429 `Retry-After`, no retry on non-408/429 4xx
- [x] **ENG-09** Token-bucket global, per-queue, and per-download dynamic speed limits
- [x] **ENG-10** Simultaneous downloads limit (default 3) with queueing
- [x] **ENG-11** Cookies, referrer, User-Agent, and custom headers support
- [x] **ENG-12** HTTP Basic auth & HTTP/HTTPS/SOCKS5 proxy support
- [x] **ENG-13** Checksum verification (MD5 / SHA-1 / SHA-256)
- [x] **ENG-14** Refresh address (attach fresh URL to existing partial file)
- [x] **ENG-16** HLS/DASH stream download: quality listing (`probe_stream` IPC / Tauri / `linuxdm streams`), parallel chunk download with per-chunk resume, AES-128 HLS, ffmpeg merge to MP4/MKV (optional dependency), live and DRM streams refused
- [x] **ENG-17** Free disk space check (`statvfs`) before start and `ENOSPC` handling
- [x] **ENG-18** D-Bus NetworkManager & logind sleep/wake auto-pause/resume

### Queue & Scheduler (`Q-*`)
- [x] **Q-01** Default "Main" queue + user-created queues + drag-and-drop ordering
- [x] **Q-02** Per-queue max parallel downloads and speed limit
- [x] **Q-03** Scheduler: start/stop times, days of week, one-off or repeating
- [x] **Q-04** Post-queue actions (none, notify, quit, suspend, shutdown via logind with 60 s cancellable countdown)

### User Interface & Settings (`UI-*`, `SET-*`)
- [x] **UI-01** Main window download table (name, size, progress, speed, ETA, status, date; sortable, searchable, virtualized)
- [x] **UI-02** Side panel with categories and status filters + queues
- [x] **UI-03** "New download" dialog with probe & silent mode option
- [x] **UI-04** Per-download progress modal with live per-segment bars & speed limit
- [x] **UI-05** Actions: pause, resume, restart, refresh address, delete (with/without file), open file/folder, copy URL, properties
- [x] **UI-06** System tray icon (`ksni`) showing speed; close keeps running in tray
- [x] **UI-07** Batch link picker modal with extension/pattern filters
- [x] **UI-08** Desktop notifications (freedesktop D-Bus) on finish & error
- [x] **UI-09** System light/dark theme (`color-scheme: light dark` + `light-dark()`); Wayland & X11 support
- [x] **UI-10** Keyboard shortcuts (`Ctrl+N`, `Space`, `Del`, `Ctrl+F`, `Ctrl+,`)
- [x] **SET-01..SET-07** Folders/categories, connection/speed limits, XDG autostart, conflict policy, proxy, browser host installer, JSON import/export

### Verification & Acceptance Criteria Summary
- [x] **AC-1 / AC-2**: MV3 extension implements ack-gated handoff (`onDeterminingFilename`) + browser fallback + one-time notice; unit tests verify capture rules & scheme skips; live binary test verified `linuxdm-host` 4-byte LE Native Messaging roundtrip against `linuxdm daemon`
- [x] **AC-3**: Cookie-authenticated download succeeds and deletes `download_secrets` on completion (`integration_cookie_auth_and_secret_purge_ac3`)
- [x] **AC-4**: 8 connections on 1 MiB/s-per-connection server achieved `5.94 MiB/s` (`6.23 MB/s`) in debug build (`integration_multi_connection_speed_boost_ac4`)
- [x] **AC-5**: Mid-download connection drops & HTTP 429 `Retry-After` recover automatically with matching SHA-256 (`integration_dropped_connections_and_429_retry_ac5_eng08`)
- [x] **AC-6**: Mid-download pause/restart resumes from persisted SQLite segments and verifies ETag changes (`integration_pause_crash_resume_and_etag_change_ac6_eng07`)
- [x] **AC-7**: Malicious `Content-Disposition: filename="../../.bashrc"` saves strictly as `.bashrc` inside the download folder (`integration_redirect_and_malicious_content_disposition_ac7`)

---

## Activity Log

- **2026-12-10 (Phase 1)**: Initialized project review and created `TRACKER.md`. Verified host environment (`rustc 1.100.0`, `node 22.16.0`, `webkit2gtk-4.1`, `gtk+-3.0`, `sqlite3`, `dbus-1`, `openssl`, `librsvg-2.0`).
- **2026-12-10 (Phases 2–4)**: Implemented `linuxdm-core`, `linuxdm-host`, and `linuxdm-cli`. Wrote 11 unit tests and 9 local-HTTP-server integration tests; all 20 Rust tests passed.
- **2026-12-10 (Phase 5)**: Built Tauri 2 desktop application (`app/` + `app/src-tauri/`) with React/TS UI, `ksni` D-Bus tray, notifications, virtualized sortable table, dynamic segment visualization, batch picker, refresh address, queue scheduler, and browser host settings. Frontend built cleanly (`tsc && vite build`) and Rust backend linked cleanly (`linuxdm-app`).
- **2026-12-10 (Phase 6)**: Built Manifest V3 browser extension (`extension/`) with TypeScript + Vite, real generated PNG icons (`16`, `48`, `128`), `onDeterminingFilename` ack-gated capture & browser fallback, Alt-click bypass, context menus, popup, options page, `CHROMEWEBSTORE.md`, and 8 passing Vitest unit tests.
- **2026-12-10 (Phases 7–8)**: Added `.deb`, `.rpm`, AppImage, and AUR packaging scripts, GitHub Actions CI workflow, and `README.md`. Verified full `cargo build --workspace`, `cargo test --workspace` (20/20 passed), `extension` tests (8/8 passed), and live end-to-end Native Messaging host → Unix socket → daemon roundtrip.
- **2026-12-11 (Phase 9)**: Added streaming video capture. Core `stream.rs` parses HLS master/media playlists and DASH MPDs, lists qualities best-first, downloads the chosen rendition's chunks in parallel (cookies/referrer/headers, retries, speed limits, pause/resume per chunk), decrypts clear-key AES-128, merges tracks with ffmpeg, and refuses DRM-protected and live streams. Extension detects media on pages and offers a quality picker in an in-page button and the popup; the app's New Download dialog and the CLI (`streams`, `add --quality`) offer the same choice. New tests: 11 stream unit tests, 2 ffmpeg-generated HLS/DASH end-to-end tests (encrypted TS HLS, fMP4 HLS with separate audio, audio-only, DASH, cookie auth, pause/resume), 7 extension media-detection tests.
- **2026-12-11 (Phase 10)**: Added web-page video downloads (YouTube and other sites) through the optional, user-installed yt-dlp. New `extract.rs` runs `yt-dlp -J` (cookies via a 0600 temp file, proxy via environment, URL after `--`), builds a best-first quality list (best audio paired with video-only formats when ffmpeg is present), and turns the chosen formats into ~10 MiB byte-range chunks (or HLS/DASH fragments) for the stream engine, re-extracting URLs on every start. Media requests carry yt-dlp's headers and never the page's cookies. Extension shows a "This page" entry over video players and in the popup; app dialog and CLI accept page URLs. Requirements non-goal reworded accordingly. Tests: 4 extractor unit tests and a fake-yt-dlp end-to-end test (parallel range chunks, header use, cookie isolation, merge, naming).
- **2026-12-16**: Upgraded EXT-11 media detection & IDM-style floating widget for embedded cross-origin `<iframe>` video players and disguised HLS/DASH manifests: added passive `MAIN`-world `fetch`/`XHR` payload observer (`media-hook.ts`, `all_frames: true`), preserved exact iframe `Referer`/`Origin` headers into `probe_stream` & `add_download`, anchored the floating "Download video" button to embedded player `<iframe>` elements with viewport-safe panel flipping, added `kind` hint in `probe_stream` IPC, and added disguised-header MPEG-TS sync stripping in `stream.rs`. Verified 40/40 Rust tests + 15/15 extension tests passing and rebuilt release binaries & `extension/dist/`.
