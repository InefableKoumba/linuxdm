# LinuxDM — Project Requirements Document

| | |
|---|---|
| **Project** | LinuxDM: a download manager for Linux with browser integration |
| **Version** | 1.0 (draft) |
| **Date** | 2026-12-10 |
| **Status** | Proposed |

---

## 1. Overview

LinuxDM is a download manager for Linux desktops, similar in spirit to Internet Download Manager (IDM) on Windows. It has two separate parts:

1. **Browser extension** (Chromium-based browsers, later Firefox): its only job is to **capture download links** and send them, with the context needed to download them (cookies, referrer, user-agent, suggested file name), to the desktop app. The extension never downloads anything itself.
2. **Standalone desktop app**: a native Linux app that does **all the downloading**. It splits each file into parts and downloads them over several connections at once, and it also handles queueing, resuming, scheduling and the user interface. It works with or without the browser.

### 1.1 Problem statement

Browser download managers on Linux have three main problems: a single connection per file, unreliable resuming, no queueing or scheduling, and no speed control. Linux has no well-integrated IDM equivalent that combines browser capture with a polished native app.

### 1.2 Goals

- G1. Download noticeably faster than the browser on servers that allow several connections (target: ≥ 2× on throttled-per-connection servers).
- G2. Downloads survive network drops, app restarts and reboots, and resume where they stopped.
- G3. Browser capture works without the user doing anything: clicking a download link in the browser hands it to LinuxDM.
- G4. Logged-in and protected downloads (cookies, referrer checks, signed URLs) work as they do in the browser.
- G5. Feels like a native Linux app: system tray, desktop notifications, follows the system light/dark theme, starts with the session if asked.

### 1.3 Non-goals (v1.0)

- Torrent / magnet / P2P downloads.
- Getting around DRM.
- Built-in extractors for video sites (e.g. YouTube). Videos from such sites are supported only through the user-installed `yt-dlp` (optional dependency), which lists a page's formats; complying with each site's terms is the user's responsibility.
- Windows or macOS builds (the code should not make them impossible later).
- Cloud sync of the download list between machines.

---

## 2. Users and use cases

| Persona | Need |
|---|---|
| **Everyday user** | Fast, reliable downloads of large files (ISOs, installers, videos) without setup. |
| **Power user** | Queues, scheduled downloads at night, speed limits, per-category folders, keyboard shortcuts. |
| **User on a poor connection** | Robust resuming, automatic retries, bandwidth limits so browsing stays usable. |

### 2.1 Key use cases

- UC1. User clicks a download link in Chrome → the browser's download is cancelled → LinuxDM shows a "New download" dialog (or starts silently, depending on settings) → the file downloads using 8 connections.
- UC2. User right-clicks a link → "Download with LinuxDM".
- UC3. User pastes a URL into the app (or the app spots a URL on the clipboard) and downloads it with no browser involved.
- UC4. User picks "Download all links" on a page, filters by file type, and adds the selected files to a queue.
- UC5. Laptop sleeps mid-download → on wake, downloads resume on their own.
- UC6. User schedules a queue to start at 01:00 and shut down / suspend the machine when finished.
- UC7. A download link has expired (HTTP 403/410) → user opens the original page again, captures a fresh link, and LinuxDM continues the **same** partial file ("refresh address").

---

## 3. System architecture

```
┌──────────────────────┐    Native Messaging     ┌──────────────────────┐   Unix socket    ┌──────────────────────────┐
│  Browser extension   │  (stdin/stdout, JSON)   │  linuxdm-host (shim) │  (JSON-RPC)      │  LinuxDM app (daemon+UI) │
│  - captures links    │ ──────────────────────▶ │  - started by the    │ ───────────────▶ │  - download engine       │
│  - collects cookies, │ ◀────────────────────── │    browser per msg   │ ◀─────────────── │  - queue / scheduler     │
│    referrer, UA      │       ack / status      │  - starts app if not │                  │  - persistence (SQLite)  │
└──────────────────────┘                         │    running           │                  │  - tray + main window    │
                                                 └──────────────────────┘                  └──────────────────────────┘
```

### 3.1 Why a shim plus a long-running app

The browser starts a fresh copy of a native-messaging host for each message and stops it when the extension's background worker goes idle. Downloads must not depend on the browser being alive, so the host is only a tiny relay: it forwards the job to the running app over a local Unix socket, starting the app first if it isn't running.

The shim can be the same executable run in a different mode (`linuxdm --native-host`), which keeps packaging simple.

### 3.2 Components

| Component | Responsibility |
|---|---|
| **Extension** | Watch for downloads, filter them, collect context, send to the host, show connection status. |
| **Native host (shim)** | Check the message, make sure the app is running, forward the job, return an acknowledgement. |
| **Core daemon** | Download engine, queue, scheduler, persistence, IPC server. Runs in the background, independent of the UI window. |
| **UI** | Main window, "New download" dialog, progress windows, settings, tray icon. Talks to the core in the same process (or over IPC if split later). |
| **CLI** (optional, v1.1) | `linuxdm add <url>`, `linuxdm list`, `linuxdm pause <id>`, for scripting. |

---

## 4. Functional requirements

Priority: **M** = must have (v1.0), **S** = should have (v1.0 if time allows), **C** = could have (later).

### 4.1 Browser extension

| ID | Requirement | Pri |
|---|---|---|
| EXT-01 | Manifest V3 extension for Chrome, Chromium, Brave, Edge, Vivaldi, Opera. | M |
| EXT-02 | Catch new browser downloads (`chrome.downloads.onCreated` / `onDeterminingFilename`), cancel and erase them, and send them to the app. | M |
| EXT-03 | Capture rules: file-extension list, minimum size (when the browser knows it), MIME types; per-site allow and block lists. All editable in the options page. | M |
| EXT-04 | Skip `blob:`, `data:`, `file:` and extension URLs; leave those to the browser. | M |
| EXT-05 | Send with each link: URL, final URL after redirects, referrer, page URL, page title, cookies for the URL (`chrome.cookies`), user-agent, suggested file name, file size and MIME type if known. | M |
| EXT-06 | If the app or host is not reachable, let the browser download normally and show a one-time notice with setup help. Never lose a download. | M |
| EXT-07 | Context menu items: "Download with LinuxDM" (link, image, video, audio), "Download all links on this page". | M |
| EXT-08 | Holding a modifier key (default **Alt**) while clicking skips capture for that click. | S |
| EXT-09 | Toolbar button: turn capture on/off, show connection status (connected / app not running / host not installed). | M |
| EXT-10 | "Download all links" sends the page's link list to the app, which shows a picker with type filters (see APP-UI-07). | S |
| EXT-11 | Media detection: watch `webRequest` for video/audio and HLS/DASH manifests (`.m3u8`, `.mpd`) and offer a "Download this video" button where the site allows it. | C |
| EXT-12 | Firefox port (WebExtensions, same native host protocol). | C |
| EXT-13 | The extension asks for the fewest permissions it can; optional permissions are requested when a feature is first used. | M |

### 4.2 Native host and IPC

| ID | Requirement | Pri |
|---|---|---|
| IPC-01 | Use the standard Native Messaging framing (4-byte little-endian length + UTF-8 JSON), with messages capped at 1 MB. | M |
| IPC-02 | The host manifest's `allowed_origins` lists only the published extension IDs. | M |
| IPC-03 | The host connects to the app on `$XDG_RUNTIME_DIR/linuxdm/ipc.sock` (permissions 0600). If the socket is missing it starts the app in background mode and retries for up to 5 s. | M |
| IPC-04 | The protocol is versioned (`"v": 1`); unknown fields are ignored; an incompatible version returns a clear error to the extension. | M |
| IPC-05 | Message types: `add_download`, `add_batch`, `ping` (status/version), `refresh_link` (for UC7). | M |
| IPC-06 | Cookies and other secrets are never written to logs or passed on the command line. | M |

See Appendix A for the message schema.

### 4.3 Download engine

| ID | Requirement | Pri |
|---|---|---|
| ENG-01 | HTTP/HTTPS downloads with HTTP/1.1 and HTTP/2. | M |
| ENG-02 | Probe each server: size, `Accept-Ranges`, `ETag`, `Last-Modified`, file name from `Content-Disposition` (including `filename*=` RFC 5987). | M |
| ENG-03 | Split downloads into parts: by default up to 8 connections per file (1–32, can be changed per download and globally). | M |
| ENG-04 | **Dynamic segmentation**: when a connection finishes its part, it takes over half of the largest remaining part (IDM-style), so connections never sit idle near the end. | M |
| ENG-05 | Write parts directly at their offsets in one preallocated `.part` file (`fallocate` where supported); rename atomically when finished. | M |
| ENG-06 | Fall back to a single connection when the server doesn't support ranges, and say so in the UI ("Resume not supported"). | M |
| ENG-07 | Resume: save each part's progress to the database at least every 2 s and on pause. On resume, check `ETag`/`Last-Modified`/size; if the file on the server changed, warn the user and offer to restart. | M |
| ENG-08 | Retries with exponential backoff (default 10 tries per part, max delay 60 s); retry on connection resets, timeouts and 5xx; do not retry 4xx except 408/429 (respect `Retry-After`). | M |
| ENG-09 | Speed limits: global and per download, applied smoothly (token bucket), changeable without restarting downloads. | M |
| ENG-10 | Limit on simultaneous downloads (default 3); the rest wait in the queue. | M |
| ENG-11 | Send the cookies, referrer and user-agent captured by the extension; support custom headers per download. | M |
| ENG-12 | Support HTTP Basic/Digest login and proxies (HTTP, HTTPS, SOCKS5), using the system proxy by default. | S |
| ENG-13 | Checksum check (MD5/SHA-1/SHA-256) when the user enters one. | S |
| ENG-14 | Refresh address (UC7): attach a newly captured URL to an existing partial download and continue it if size/ETag match. | S |
| ENG-15 | FTP/FTPS downloads. | C |
| ENG-16 | HLS/DASH stream download and merge (through `ffmpeg`, optional dependency). | C |
| ENG-17 | Check free disk space before starting and pause with a clear error if the disk fills up. | M |
| ENG-18 | Detect network loss and system sleep/wake (NetworkManager / logind over D-Bus); pause and resume on their own. | S |

### 4.4 Queue and scheduler

| ID | Requirement | Pri |
|---|---|---|
| Q-01 | A default "Main" queue plus user-created queues; drag-and-drop ordering. | M |
| Q-02 | Per-queue settings: number of simultaneous downloads, speed limit. | S |
| Q-03 | Scheduler: start/stop times, days of the week, one-off or repeating. | S |
| Q-04 | When a queue finishes: do nothing, notify, quit the app, suspend, or shut down (through logind, with a 60 s cancellable countdown). | S |

### 4.5 User interface

| ID | Requirement | Pri |
|---|---|---|
| UI-01 | Main window: download list with name, size, progress, speed, time left, status, date added; sortable, with search. | M |
| UI-02 | Side panel with categories (All, Compressed, Documents, Music, Video, Programs, Other) and status filters (Downloading, Finished, Unfinished, Queued). | M |
| UI-03 | "New download" dialog: file name, save folder (pre-filled by category), size, number of connections, queue, **Start now / Later**; a "Don't ask again" option for silent mode. | M |
| UI-04 | Progress window for each download, with a bar showing each part's progress, plus pause/resume/cancel. | S |
| UI-05 | Actions: pause, resume, restart, delete (with or without the file), open file, open containing folder, copy URL, properties. | M |
| UI-06 | Tray icon (StatusNotifierItem/AppIndicator) showing total speed; closing the window keeps the app running in the tray. | M |
| UI-07 | Batch picker for "Download all links": list with checkboxes, filters by extension/pattern, select all. | S |
| UI-08 | Desktop notifications (freedesktop) on finish and on error, with an "Open" action. | M |
| UI-09 | Follows the system light/dark theme; works under both Wayland and X11. | M |
| UI-10 | Keyboard shortcuts (Ctrl+N new, Space pause/resume, Del delete, Ctrl+F search). | S |
| UI-11 | Clipboard watching: offer to download when a matching URL is copied (off by default). | C |
| UI-12 | Text can be translated (gettext or similar); English at launch. | S |

### 4.6 Settings

| ID | Requirement | Pri |
|---|---|---|
| SET-01 | Default folder plus a folder per category, mapped from file extensions. | M |
| SET-02 | Connections per download, simultaneous downloads, global speed limit. | M |
| SET-03 | Start at login (XDG autostart). | M |
| SET-04 | What to do when the file already exists: rename automatically / overwrite / ask. | M |
| SET-05 | Proxy settings. | S |
| SET-06 | Browser integration page: shows which browsers have the host installed, with a button to install/repair it. | M |
| SET-07 | Import/export settings and the download list (JSON). | C |

---

## 5. Non-functional requirements

### 5.1 Performance

- NFR-P1. Able to fill a 1 Gbit/s link on a capable server.
- NFR-P2. Idle memory ≤ 80 MB; ≤ 150 MB with 10 active downloads.
- NFR-P3. CPU < 5% of one core at 100 MB/s total.
- NFR-P4. UI stays responsive (< 100 ms to respond) with 10,000 items in the list.
- NFR-P5. Time from clicking a link in the browser to the dialog appearing: < 500 ms when the app is running, < 2 s from a cold start.

### 5.2 Reliability

- NFR-R1. No corrupt finished files: a file is only renamed from `.part` after every byte has been received (and the checksum matches, if one was given).
- NFR-R2. Killing the app (`kill -9`) mid-download loses at most 2 s of progress.
- NFR-R3. Database writes are transactional (SQLite WAL mode).

### 5.3 Security and privacy

- NFR-S1. The IPC socket can only be reached by the same user (0600, in `$XDG_RUNTIME_DIR`).
- NFR-S2. Cookies are kept only for the life of a download and are deleted from the database when it finishes or is deleted. They are never logged.
- NFR-S3. File names from servers are cleaned: no path separators, no `..`, no control characters; downloads can never be written outside the chosen folder.
- NFR-S4. TLS certificates are always verified; there is no "ignore certificate" option in v1.0.
- NFR-S5. No telemetry. An update check (off by default) is the only outgoing connection the app makes on its own.

### 5.4 Compatibility

- NFR-C1. Supported distributions: Ubuntu 22.04+, Debian 12+, Fedora 39+, Arch (rolling), Linux Mint 21+.
- NFR-C2. Desktop environments: GNOME, KDE Plasma, XFCE, Cinnamon; Wayland and X11.
- NFR-C3. CPU architectures: x86_64 (required), aarch64 (should have).

### 5.5 Packaging and distribution

| Format | Pri | Notes |
|---|---|---|
| `.deb` and `.rpm` | M | Install native host manifests system-wide (`/etc/opt/chrome/native-messaging-hosts/`, `/etc/chromium/native-messaging-hosts/`, etc.). |
| AppImage | M | On first run, write per-user host manifests to `~/.config/<browser>/NativeMessagingHosts/`. |
| AUR package | S | |
| Flatpak | C | Native messaging from sandboxed browsers needs extra work (host wrapper with `flatpak-spawn`); plan separately. |
| Chrome Web Store listing for the extension | M | |

### 5.6 Maintainability

- NFR-M1. Unit tests cover ≥ 70% of the download engine code.
- NFR-M2. Integration tests run against a local test server that can simulate: no range support, dropped connections, slow responses, changing ETag, 429 with `Retry-After`, redirects, `Content-Disposition` variations.
- NFR-M3. CI builds every package format on every merge; the extension is linted and tested with Playwright (Chromium) to check capture end to end.
- NFR-M4. Logs go to `~/.local/state/linuxdm/` and rotate (5 × 5 MB).

---

## 6. Recommended technology stack

| Layer | Choice | Reason |
|---|---|---|
| **Core engine** | **Rust** + `tokio` + `reqwest`/`hyper` | Fast, low memory, safe concurrency with no data races, a single binary with no runtime to install. |
| **Persistence** | SQLite (`rusqlite` or `sqlx`) | Crash-safe, no server needed. |
| **UI** | **Tauri 2** (Rust backend, web front end in Svelte/React) — *or* GTK4 + libadwaita via `gtk4-rs` | Tauri: fast to build a modern UI, and the extension team already knows web tech. GTK4: the most native look on GNOME, smaller memory use. |
| **IPC** | JSON-RPC over a Unix domain socket | Simple and only reachable by the same user. |
| **System integration** | `zbus` (D-Bus): notifications, logind, NetworkManager; `ksni`/`tray-icon` for the tray | |
| **Extension** | TypeScript, Manifest V3, Vite build | Type-safe, one code base for Chromium and Firefox. |

**Alternatives that were considered**

- **Go** (+ Wails or Fyne for UI): easier to learn, excellent for concurrent networking, single binary. Desktop UI options and the native feel are weaker than with Rust/Tauri or GTK. A good choice if the team already knows Go.
- **C++ / Qt 6**: proven (used by existing download managers), excellent UI, but slower to develop and easier to introduce memory-safety bugs.
- **Python** (+ aiohttp, PyQt/GTK): quickest to prototype, but higher memory use, harder to package, and slower at high speeds. Fine for a prototype, not ideal for the product.
- **Electron**: rejected because of memory use (≥ 150 MB idle breaks NFR-P2).

---

## 7. Data model (summary)

**downloads**: `id`, `url`, `final_url`, `referrer`, `file_name`, `save_dir`, `size` (nullable), `downloaded`, `status` (queued/downloading/paused/finished/error), `resumable`, `etag`, `last_modified`, `connections`, `speed_limit`, `queue_id`, `category`, `checksum_type`, `checksum`, `error`, `created_at`, `finished_at`.

**segments**: `download_id`, `index`, `start`, `end`, `done`, `updated_at`.

**download_secrets** (deleted when the download finishes): `download_id`, `cookies`, `headers_json`, `auth`.

**queues**: `id`, `name`, `max_parallel`, `speed_limit`, `schedule_json`, `on_complete`.

**settings**: key/value.

---

## 8. Milestones

| Milestone | Scope | Duration (estimate, 1–2 developers) |
|---|---|---|
| **M0 Prototype** | Engine able to split, resume and retry; command line only; test server. | 2 weeks |
| **M1 Core** | SQLite persistence, queue, speed limits, IPC socket, CLI. | 3 weeks |
| **M2 Browser integration** | MV3 extension, native host shim, host install for each browser, fallback behaviour. | 2 weeks |
| **M3 UI** | Main window, New-download dialog, tray, notifications, settings. | 4 weeks |
| **M4 Advanced** | Dynamic segmentation, scheduler, batch picker, refresh address, sleep/network handling. | 3 weeks |
| **M5 Release** | Packaging (deb/rpm/AppImage/AUR), Web Store listing, docs, beta testing. | 2 weeks |
| **Total** | | **≈ 16 weeks** |

---

## 9. Acceptance criteria (v1.0)

1. Clicking a link to a 1 GB file in Chrome, Chromium and Brave hands it to LinuxDM in every case, and the browser's own download does not start.
2. With the app not installed or not running, the same click downloads normally in the browser (no lost downloads).
3. A file behind a login (cookie session) downloads correctly.
4. On a server limited to 1 MB/s per connection, 8 connections reach ≥ 6 MB/s.
5. Pulling the network cable for 60 s mid-download, then reconnecting: the download resumes by itself and the finished file's SHA-256 matches the original.
6. `kill -9` on the app at 50%, then restarting: the download resumes from ≥ 49%.
7. A malicious `Content-Disposition: filename="../../.bashrc"` saves as `.bashrc` inside the download folder and nowhere else.
8. All **M** requirements in section 4 are done and pass their tests.

---

## 10. Risks and mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Chrome changes to MV3 or the downloads API | Capture breaks | Keep the extension thin; follow Chromium release notes; automated Playwright tests on Chrome beta. |
| Some sites tie download links to the browser session (IP/TLS fingerprint, short-lived tokens) | Downloads fail with 403 | Send all cookies and headers; "refresh address" feature; fall back to the browser on 403 at the very start. |
| Opening many connections gets the user's IP rate-limited by some servers | Slower or blocked downloads | Per-domain connection cap; back off automatically on 429/503. |
| Sandboxed browsers (Flatpak/Snap) can't reach native hosts | Integration doesn't work | Document it; detect it in the settings page; plan Flatpak support for later. |
| Chrome Web Store review delays | Late launch | Submit early (M2); offer unpacked/CRX install for beta testers. |

---

## Appendix A — IPC message schema (v1)

**Extension → host: `add_download`**

```json
{
  "v": 1,
  "type": "add_download",
  "id": "c0f1…",               
  "url": "https://example.com/file.iso",
  "finalUrl": "https://cdn.example.com/file.iso?sig=…",
  "referrer": "https://example.com/downloads",
  "pageUrl": "https://example.com/downloads",
  "pageTitle": "Downloads – Example",
  "filename": "file.iso",
  "fileSize": 1073741824,
  "mime": "application/x-iso9660-image",
  "cookies": "session=abc; csrftoken=xyz",
  "userAgent": "Mozilla/5.0 …",
  "headers": { "Accept-Language": "en-US" },
  "silent": false
}
```

**Extension → host: `add_batch`**: `{ "v": 1, "type": "add_batch", "pageUrl": "…", "items": [ { "url": "…", "text": "link text" } ], "cookiesByOrigin": { "https://example.com": "…" }, "userAgent": "…" }`

**Extension → host: `ping`**: `{ "v": 1, "type": "ping" }`

**Host → extension (reply)**

```json
{ "v": 1, "ok": true, "appVersion": "1.0.0", "downloadId": 42 }
```

```json
{ "v": 1, "ok": false, "error": "APP_START_FAILED", "message": "Could not start LinuxDM" }
```

Error codes: `BAD_REQUEST`, `UNSUPPORTED_VERSION`, `APP_START_FAILED`, `APP_TIMEOUT`, `INTERNAL`.

## Appendix B — Native host manifest

```json
{
  "name": "com.linuxdm.host",
  "description": "LinuxDM browser integration",
  "path": "/usr/bin/linuxdm-host",
  "type": "stdio",
  "allowed_origins": ["chrome-extension://<published-extension-id>/"]
}
```

Install locations (system-wide / per-user):

| Browser | System-wide | Per-user |
|---|---|---|
| Google Chrome | `/etc/opt/chrome/native-messaging-hosts/` | `~/.config/google-chrome/NativeMessagingHosts/` |
| Chromium | `/etc/chromium/native-messaging-hosts/` | `~/.config/chromium/NativeMessagingHosts/` |
| Brave | `/etc/opt/chrome/native-messaging-hosts/` | `~/.config/BraveSoftware/Brave-Browser/NativeMessagingHosts/` |
| Microsoft Edge | `/etc/opt/edge/native-messaging-hosts/` | `~/.config/microsoft-edge/NativeMessagingHosts/` |
| Vivaldi | `/etc/opt/chrome/native-messaging-hosts/` | `~/.config/vivaldi/NativeMessagingHosts/` |
| Firefox (later) | `/usr/lib/mozilla/native-messaging-hosts/` | `~/.mozilla/native-messaging-hosts/` |

## Appendix C — Glossary

- **Native Messaging**: the browser feature that lets an extension exchange messages with a program installed on the computer.
- **Segmented download**: downloading different byte ranges of one file over several connections at the same time, using HTTP `Range` requests.
- **Dynamic segmentation**: splitting the largest remaining part again when a connection finishes early, so every connection keeps working until the end.
- **Refresh address**: giving an existing partial download a new, valid URL so it can continue after the old link expired.
