# LinuxDM — Multi-Connection Download Manager for Linux

LinuxDM is a native Linux download manager with browser integration, inspired by Internet Download Manager (IDM). It splits downloads across multiple concurrent connections with **dynamic segmentation**, persists progress crash-safely in SQLite WAL mode, and pairs with a thin Manifest V3 browser extension over Chromium Native Messaging and a local `0600` Unix domain socket.

---

## Architecture

```
┌──────────────────────┐    Native Messaging     ┌──────────────────────┐   Unix socket (0600)  ┌──────────────────────────┐
│  Browser extension   │  (4-byte LE + JSON)     │  linuxdm-host (shim) │  ($XDG_RUNTIME_DIR)   │  LinuxDM app (daemon+UI) │
│  - captures links    │ ──────────────────────▶ │  - relays messages   │ ────────────────────▶ │  - dynamic seg engine    │
│  - collects cookies, │ ◀────────────────────── │  - auto-starts app   │ ◀──────────────────── │  - queues & scheduler    │
│    referrer, UA      │       ack / status      │    if not running    │                       │  - SQLite WAL + tray UI  │
└──────────────────────┘                         └──────────────────────┘                       └──────────────────────────┘
```

### Repository Layout

| Path | Description |
|---|---|
| `crates/linuxdm-core` | Rust download engine (HTTP/1.1 & HTTP/2, dynamic segmentation, `fallocate` + positional `pwrite`, resume & ETag check, retries & 429 `Retry-After`, token-bucket speed limits, MD5/SHA-1/SHA-256 verification, SQLite WAL persistence with automatic secret cleanup, queues & scheduler, Unix socket IPC, D-Bus notifications/logind/NetworkManager, browser host installer) |
| `crates/linuxdm-host` | Thin Native Messaging host relay binary (`linuxdm-host`) with automatic background app launch & 5 s retry |
| `crates/linuxdm-cli` | CLI & headless daemon (`linuxdm daemon`, `add`, `list`, `pause`, `resume`, `delete`, `ping`, `install-host`, `browser-status`, `--native-host`) |
| `app/` | Tauri 2 + React + TypeScript native desktop app (`linuxdm-app`) with `ksni` StatusNotifierItem tray, virtualized sortable table, live per-segment progress inspector, batch link picker, refresh-address dialog, queue scheduler, and browser integration manager |
| `extension/` | Manifest V3 TypeScript/Vite browser extension for Chrome, Chromium, Brave, Edge, Vivaldi, and Opera (plus Firefox manifest support) |
| `packaging/` | Packaging scripts & manifests for `.deb`, `.rpm`, AppImage, and Arch AUR |

---

## Prerequisites (Linux)

- Rust toolchain (1.80+) & Cargo
- Node.js 20+ & npm
- System libraries for Tauri 2:
  - Debian / Ubuntu: `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libdbus-1-dev librsvg2-dev libssl-dev`
  - Fedora: `sudo dnf install webkit2gtk4.1-devel gtk3-devel dbus-devel librsvg2-devel openssl-devel`
  - Arch: `sudo pacman -S webkit2gtk-4.1 gtk3 dbus librsvg openssl`

---

## Building from Source

### 1. Build Desktop App Frontend & Rust Workspace
```bash
cd app
npm install
npm run build
cd ..
cargo build --release --workspace
```

### 2. Build Browser Extension (Manifest V3)
```bash
cd extension
npm install
npm test
npm run build
```
The loadable unpacked extension is built into `extension/dist/`.
Load it via `chrome://extensions` → Enable **Developer mode** → **Load unpacked** → select `extension/dist`.

### 3. Install Native Messaging Host Manifests
Run from the desktop app (**Settings → Browser Integration → Install / Repair**) or via CLI:
```bash
cargo run -p linuxdm-cli -- install-host --extension-id <your-extension-id>
```

---

## Running

- **Desktop App (standalone release binary with embedded UI):**
  ```bash
  ./target/release/linuxdm-app
  ```
  *(For debug dev mode, run `cd app && npm run dev` in one terminal, then `./target/debug/linuxdm-app` in another.)*
- **Headless Daemon & CLI:**
  ```bash
  ./target/release/linuxdm daemon
  ./target/release/linuxdm add https://example.com/file.iso -n 8
  ./target/release/linuxdm list
  ./target/release/linuxdm ping
  ```

---

## Streaming Video (HLS / DASH)

LinuxDM downloads videos that sites stream as **HLS** (`.m3u8`) or **DASH** (`.mpd`), and lets you pick the quality when the stream offers several.

- **In the browser:** while a video plays, the extension watches the page's network requests for stream manifests and large video/audio files. A **⬇ Download video** button appears over the player, the toolbar badge shows how many were found, and the popup lists them. Each stream lists its qualities (e.g. `1080p60 ≈ 1.2 GiB`, `720p`, `Audio only`); click one to send it to LinuxDM. Right-clicking a streaming player (`blob:` source) → *Download with LinuxDM* opens the same list. Both can be turned off in the extension options.
- **In the app:** paste a `.m3u8`/`.mpd` URL into *New Download* and press *Check* to choose a quality.
- **From the CLI:**
  ```bash
  linuxdm streams 'https://example.com/video/master.m3u8'        # list qualities
  linuxdm add -q 720 'https://example.com/video/master.m3u8'     # best ≤ 720p; also: best, worst, audio, 1080p60
  ```

How it works: the manifest is parsed in `crates/linuxdm-core/src/stream.rs`; the chosen rendition's media chunks are fetched over several parallel connections (with the page's cookies, referrer and request headers, retries, and speed limits), then joined. Separate video and audio tracks are merged with **`ffmpeg`** (`-c copy`, no re-encoding) into MP4, falling back to MKV for codecs MP4 can't hold. Without ffmpeg, single-track streams still download (as `.ts`/`.mp4`); qualities with separate audio ask you to install it. Pausing keeps finished chunks, so resume continues where it stopped.

### Video sites (YouTube and others) — optional yt-dlp

Sites such as YouTube don't publish standard HLS/DASH manifests, and the way to find their media URLs changes often. If **[yt-dlp](https://github.com/yt-dlp/yt-dlp)** is installed (e.g. `pipx install yt-dlp`, or your package manager; keep it updated with `yt-dlp -U`), LinuxDM uses it **only to list a page's formats** (`yt-dlp -J`). The download itself is LinuxDM's: the chosen video and audio are fetched in ~10 MiB byte-range chunks over several parallel connections (with pause/resume, speed limits and queues) and merged with ffmpeg. Media URLs expire after a few hours, so every start/resume re-extracts them; finished chunks are kept.

- Extension: over any large video player the **⬇ Download video** button gets a *This page* entry listing the qualities (e.g. `2160p60`, `1080p`, `Audio only`, with exact sizes). The popup has *Find videos on this page*.
- App: paste the page URL into *New Download* → *Check*.
- CLI: `linuxdm streams '<page url>'`, `linuxdm add -q 1080 '<page url>'`.

The browser's cookies for the page are handed to yt-dlp through a private temporary file (mode 0600, deleted right after), never on the command line, and are not sent to the media servers. Set `LINUXDM_YTDLP=/path/to/yt-dlp` to use a specific binary. YouTube needs yt-dlp's JavaScript challenge solver (a JS runtime such as Deno) — see yt-dlp's documentation. Downloading may be against a site's terms of service; that is the user's responsibility.

Supported: HLS master/media playlists (TS and fMP4, byte ranges, clear-key AES-128), DASH `SegmentTemplate` (number or timeline), `SegmentList` and single-file representations, multi-period MPDs.
Not supported: live streams (only finished/VOD streams), and **DRM-protected media** (Widevine, FairPlay, PlayReady, CENC), which LinuxDM detects and refuses. Sites that don't use standard HLS/DASH manifests need yt-dlp (below).

---

## Testing

```bash
# Rust core unit & local-HTTP-server integration tests (AC-3..AC-7, ENG-04..16, IPC)
# stream_tests generates real HLS/DASH media with ffmpeg (skipped if ffmpeg is missing)
cargo test --workspace -- --nocapture

# Browser extension unit tests & typecheck
cd extension && npm test && npm run lint
```

---

## Packaging

- **Debian / Ubuntu (`.deb`):** `bash packaging/deb/build-deb.sh 1.0.0`
- **AppImage:** `bash packaging/appimage/build-appimage.sh`
- **RPM:** `packaging/rpm/linuxdm.spec`
- **Arch AUR:** `packaging/aur/PKGBUILD`
- **Windows (`.exe` NSIS installer & portable `.zip`):**
  1. Install [Rust (MSVC toolchain)](https://rustup.rs/), [Node.js 20+](https://nodejs.org/) (or [Bun](https://bun.sh/)), and optionally Tauri CLI (`cargo install tauri-cli --version ^2`).
  2. Run from PowerShell:
     ```powershell
     pwsh -ExecutionPolicy Bypass -File packaging/windows/build-windows.ps1
     ```
     Or build just the release binaries directly:
     ```powershell
     cd app; npm install; npm run build; cd ..
     cd extension; npm install; npm run build; cd ..
     cargo build --release --workspace
     ```
  3. On Windows, LinuxDM uses local-only Windows Named Pipes (`\\.\pipe\linuxdm-ipc-<user>`), native Tauri tray icons, Windows Registry native-messaging host registration (`HKCU\Software\...\NativeMessagingHosts`), and one-click managed `yt-dlp.exe` (`%LOCALAPPDATA%\linuxdm\bin\yt-dlp.exe`) for YouTube & 1,000+ video sites. Install `ffmpeg` (e.g. `winget install Gyan.FFmpeg`) for 1080p/4K merging and Node.js or Deno for YouTube JS challenges.
  4. A GitHub Actions workflow is also included at `.github/workflows/build-windows.yml` to build Windows installers automatically on `windows-latest`.

---

## Security & Privacy Highlights

- IPC Unix socket resides in `$XDG_RUNTIME_DIR/linuxdm/ipc.sock` with mode `0600` (current user only).
- Captured cookies, custom headers, and HTTP auth credentials are stored in a dedicated `download_secrets` table and **deleted immediately** when a download finishes or is removed. Secrets are never logged or passed via CLI arguments.
- Server-supplied filenames (`Content-Disposition` / URLs) are strictly sanitized against path traversal (e.g., `../../.bashrc` is saved only as `.bashrc` inside the target download directory).
- TLS certificates are strictly verified; there is no option to disable certificate validation.
- Zero telemetry.
