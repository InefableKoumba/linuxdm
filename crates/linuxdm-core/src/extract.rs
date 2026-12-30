//! Web-page video extraction through `yt-dlp` (optional dependency).
//!
//! Sites such as YouTube don't publish plain HLS/DASH manifests; finding their media URLs
//! means following site-specific player logic that changes often. LinuxDM leaves that part to
//! `yt-dlp`, which the user installs and keeps up to date, and only asks it for the list of
//! formats (`yt-dlp -J`). The chosen formats are then downloaded by LinuxDM's own engine:
//! byte-range chunks over several parallel connections, with pause/resume and speed limits,
//! merged with ffmpeg.
//!
//! Media URLs from yt-dlp expire after a few hours, so a page download re-extracts them every
//! time it starts or resumes; finished chunks on disk stay valid.

use crate::error::{LinuxDmError, Result};
use crate::models::{
    AppSettings, DownloadSecrets, ProxyConfig, ProxyMode, StreamInfo, StreamKind, StreamSpec,
    StreamVariant,
};
use crate::probe::{build_http_client, probe_url};
use crate::stream::{
    detect_stream_kind, find_ffmpeg, is_hls_master, parse_hls_media, pick_variant, probe_stream,
    Chunk, Track, TrackSource,
};
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};
use url::Url;

/// Chunk size for direct files when yt-dlp doesn't suggest one. Large single requests to
/// some CDNs (YouTube's included) get throttled; ~10 MiB requests are served at full speed.
const DEFAULT_CHUNK_BYTES: u64 = 10 * 1024 * 1024;
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(120);
const YTDLP_VERSION_TIMEOUT: Duration = Duration::from_secs(15);
const YOUTUBE_FAST_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_YOUTUBE_HTML_BYTES: usize = 4 * 1024 * 1024;
const MAX_YTDLP_BINARY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_YTDLP_BUNDLE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_YTDLP_EXTRACTED_BYTES: u64 = 512 * 1024 * 1024;
const MAX_YTDLP_BUNDLE_FILES: usize = 20_000;
const EXTRACTION_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const EXTRACTION_CACHE_MAX_ENTRIES: usize = 64;
const YTDLP_RELEASES_LATEST_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest";
const YTDLP_LATEST_DOWNLOAD_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const YOUTUBE_FAST_PROBE_UA: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

static YTDLP_INSTALL_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YtdlpStatus {
    pub available: bool,
    pub managed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    pub js_runtime: Option<String>,
    pub ffmpeg_available: bool,
}

/// Directory where LinuxDM stores self-managed helper binaries (`yt-dlp`, optional `ffmpeg`):
/// `~/.local/share/linuxdm/bin` on Linux/macOS or `%LOCALAPPDATA%\linuxdm\bin` on Windows.
pub fn managed_bin_dir() -> PathBuf {
    dirs::data_local_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/share")))
        .unwrap_or_else(std::env::temp_dir)
        .join("linuxdm")
        .join("bin")
}

/// Path where LinuxDM stores its legacy single-file managed `yt-dlp` binary.
pub fn managed_ytdlp_path() -> PathBuf {
    managed_bin_dir().join(format!("yt-dlp{}", std::env::consts::EXE_SUFFIX))
}

/// Directory where LinuxDM extracts the fast `--onedir` `yt-dlp` bundle (avoids PyInstaller
/// `--onefile` temporary-directory extraction on every invocation).
pub fn managed_ytdlp_bundle_dir() -> PathBuf {
    managed_bin_dir().join("yt-dlp-bundle")
}

/// Release single-file asset name on GitHub for the current OS & CPU architecture.
pub fn ytdlp_asset_name() -> &'static str {
    #[cfg(windows)]
    {
        match std::env::consts::ARCH {
            "x86" => "yt-dlp_x86.exe",
            "aarch64" => "yt-dlp_arm64.exe",
            _ => "yt-dlp.exe",
        }
    }
    #[cfg(target_os = "macos")]
    {
        "yt-dlp_macos"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        match std::env::consts::ARCH {
            "x86_64" => "yt-dlp_linux",
            "aarch64" => "yt-dlp_linux_aarch64",
            "arm" => "yt-dlp_linux_armv7l",
            _ => "yt-dlp",
        }
    }
}

/// Release `--onedir` zip bundle asset name on GitHub for the current OS & CPU architecture.
pub fn ytdlp_bundle_asset_name() -> Option<&'static str> {
    #[cfg(windows)]
    {
        Some(match std::env::consts::ARCH {
            "x86" => "yt-dlp_win_x86.zip",
            "aarch64" => "yt-dlp_win_arm64.zip",
            _ => "yt-dlp_win.zip",
        })
    }
    #[cfg(target_os = "macos")]
    {
        Some("yt-dlp_macos.zip")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        match std::env::consts::ARCH {
            "x86_64" => Some("yt-dlp_linux.zip"),
            "aarch64" => Some("yt-dlp_linux_aarch64.zip"),
            "arm" => Some("yt-dlp_linux_armv7l.zip"),
            _ => None,
        }
    }
}

fn find_bundle_executable(bundle_dir: &Path) -> Option<PathBuf> {
    if !bundle_dir.is_dir() {
        return None;
    }
    let primary = bundle_dir.join(ytdlp_asset_name());
    if primary.is_file() {
        return Some(primary);
    }
    let generic = bundle_dir.join(format!("yt-dlp{}", std::env::consts::EXE_SUFFIX));
    if generic.is_file() {
        return Some(generic);
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(bundle_dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| {
                        let lower = name.to_ascii_lowercase();
                        lower.starts_with("yt-dlp")
                            && !lower.ends_with(".zip")
                            && !lower.ends_with(".sha256")
                            && (!cfg!(windows) || lower.ends_with(".exe"))
                    })
        })
        .collect();
    entries.sort();
    entries.into_iter().next()
}

fn is_managed_ytdlp_path(path: &Path) -> bool {
    *path == managed_ytdlp_path() || path.starts_with(managed_ytdlp_bundle_dir())
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let bin_name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(&bin_name))
        .find(|p| p.is_file())
}

/// Locate yt-dlp: `$LINUXDM_YTDLP`, else fast managed `--onedir` bundle, else legacy managed
/// single-file binary, else `PATH`, else common user paths.
pub fn find_ytdlp() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LINUXDM_YTDLP").map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    if let Some(bundled) = find_bundle_executable(&managed_ytdlp_bundle_dir()) {
        return Some(bundled);
    }
    let managed = managed_ytdlp_path();
    if managed.is_file() {
        return Some(managed);
    }
    if let Some(found) = find_in_path("yt-dlp") {
        return Some(found);
    }
    #[cfg(unix)]
    if let Some(home) = dirs::home_dir() {
        let local_bin = home.join(".local/bin/yt-dlp");
        if local_bin.is_file() {
            return Some(local_bin);
        }
    }
    #[cfg(windows)]
    {
        if let Some(local) = dirs::data_local_dir() {
            let winget = local.join("Microsoft").join("WinGet").join("Links").join("yt-dlp.exe");
            if winget.is_file() {
                return Some(winget);
            }
        }
        if let Some(home) = dirs::home_dir() {
            let scoop = home.join("scoop").join("shims").join("yt-dlp.exe");
            if scoop.is_file() {
                return Some(scoop);
            }
        }
    }
    None
}

fn parse_semver_dir(name: &str) -> (u32, u32, u32) {
    let clean = name.trim_start_matches('v');
    let mut parts = clean.split('.').map(|s| s.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn find_newest_versioned_bin(root: &Path, suffix: &[&str]) -> Option<PathBuf> {
    let mut entries: Vec<(String, PathBuf)> = std::fs::read_dir(root)
        .ok()?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let mut candidate = e.path();
            for part in suffix {
                candidate.push(part);
            }
            candidate.is_file().then_some((name, candidate))
        })
        .collect();
    entries.sort_by_key(|a| std::cmp::Reverse(parse_semver_dir(&a.0)));
    entries.into_iter().next().map(|(_, p)| p)
}

/// Locate a supported JavaScript runtime (`deno`, `node`, `bun`, `quickjs`) so `yt-dlp` can solve
/// YouTube's JS challenges even when launched from a desktop session with a minimal `PATH`.
pub fn find_js_runtime() -> Option<(&'static str, PathBuf)> {
    let home = dirs::home_dir();
    let suffix = std::env::consts::EXE_SUFFIX;
    let exe = |name: &str| format!("{name}{suffix}");

    // 1. Deno (yt-dlp's primary recommended runtime)
    if let Some(p) = find_in_path("deno") {
        return Some(("deno", p));
    }
    if let Some(ref h) = home {
        for p in [
            h.join(".deno").join("bin").join(exe("deno")),
            h.join(".local").join("bin").join(exe("deno")),
        ] {
            if p.is_file() {
                return Some(("deno", p));
            }
        }
        #[cfg(windows)]
        {
            let scoop = h.join("scoop").join("shims").join("deno.exe");
            if scoop.is_file() {
                return Some(("deno", scoop));
            }
        }
    }
    #[cfg(unix)]
    for sys in ["/usr/local/bin/deno", "/usr/bin/deno"] {
        let p = PathBuf::from(sys);
        if p.is_file() {
            return Some(("deno", p));
        }
    }
    #[cfg(windows)]
    if let Some(local) = dirs::data_local_dir() {
        let winget = local.join("Microsoft").join("WinGet").join("Links").join("deno.exe");
        if winget.is_file() {
            return Some(("deno", winget));
        }
    }

    // 2. Node.js (must be passed explicitly via `--js-runtimes node:<path>`)
    if let Some(p) = find_in_path("node") {
        return Some(("node", p));
    }
    if let Some(ref h) = home {
        if let Some(p) = find_newest_versioned_bin(&h.join(".nvm/versions/node"), &["bin", &exe("node")]) {
            return Some(("node", p));
        }
        if let Some(p) = find_newest_versioned_bin(&h.join(".fnm/node-versions"), &["installation", "bin", &exe("node")]) {
            return Some(("node", p));
        }
        let volta = h.join(".volta").join("bin").join(exe("node"));
        if volta.is_file() {
            return Some(("node", volta));
        }
        #[cfg(windows)]
        {
            let scoop = h.join("scoop").join("shims").join("node.exe");
            if scoop.is_file() {
                return Some(("node", scoop));
            }
        }
    }
    #[cfg(unix)]
    for sys in ["/usr/local/bin/node", "/usr/bin/node"] {
        let p = PathBuf::from(sys);
        if p.is_file() {
            return Some(("node", p));
        }
    }
    #[cfg(windows)]
    {
        if let Some(roaming) = dirs::data_dir() {
            if let Some(p) = find_newest_versioned_bin(&roaming.join("nvm"), &["node.exe"]) {
                return Some(("node", p));
            }
        }
        for sys in [
            r"C:\Program Files\nodejs\node.exe",
            r"C:\Program Files (x86)\nodejs\node.exe",
        ] {
            let p = PathBuf::from(sys);
            if p.is_file() {
                return Some(("node", p));
            }
        }
    }

    // 3. Bun
    if let Some(p) = find_in_path("bun") {
        return Some(("bun", p));
    }
    if let Some(ref h) = home {
        for p in [
            h.join(".bun").join("bin").join(exe("bun")),
            h.join(".local").join("bin").join(exe("bun")),
        ] {
            if p.is_file() {
                return Some(("bun", p));
            }
        }
    }

    // 4. QuickJS
    if let Some(p) = find_in_path("qjs") {
        return Some(("quickjs", p));
    }
    #[cfg(unix)]
    for sys in ["/usr/local/bin/qjs", "/usr/bin/qjs"] {
        let p = PathBuf::from(sys);
        if p.is_file() {
            return Some(("quickjs", p));
        }
    }

    None
}

async fn read_ytdlp_version(bin: &Path) -> Option<String> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    let output = tokio::time::timeout(YTDLP_VERSION_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let ver = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!ver.is_empty()).then_some(ver)
}

/// Inspect current `yt-dlp`, JS runtime, and `ffmpeg` availability.
pub async fn ytdlp_status() -> YtdlpStatus {
    let path = find_ytdlp();
    let managed = path.as_ref().is_some_and(|p| is_managed_ytdlp_path(p));
    let version = match &path {
        Some(p) => read_ytdlp_version(p).await,
        None => None,
    };
    YtdlpStatus {
        available: path.is_some(),
        managed,
        path: path.map(|p| p.to_string_lossy().into_owned()),
        version,
        js_runtime: find_js_runtime().map(|(name, _)| name.to_string()),
        ffmpeg_available: find_ffmpeg().is_some(),
    }
}

fn parse_sha256sums(text: &str, asset: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(raw_name)) = (parts.next(), parts.next()) else {
            continue;
        };
        let name = raw_name.trim_start_matches('*');
        if name == asset && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

async fn resolve_ytdlp_release_base(client: &Client) -> String {
    let Ok(resp) = client
        .head(YTDLP_RELEASES_LATEST_URL)
        .header(reqwest::header::USER_AGENT, crate::probe::DEFAULT_USER_AGENT)
        .send()
        .await
    else {
        return YTDLP_LATEST_DOWNLOAD_BASE.to_string();
    };
    let final_url = resp.url().as_str();
    if let Some((_, tag)) = final_url.rsplit_once("/releases/tag/") {
        let tag = tag.trim_matches('/');
        if !tag.is_empty() && !tag.contains('/') {
            return format!("https://github.com/yt-dlp/yt-dlp/releases/download/{tag}");
        }
    }
    YTDLP_LATEST_DOWNLOAD_BASE.to_string()
}

/// Download, SHA2-256 verify, smoke-test, and atomically install `yt-dlp` from `base_url` to `dest`.
pub async fn install_ytdlp_from_base_url(
    client: &Client,
    base_url: &str,
    dest: &Path,
    asset: &str,
) -> Result<String> {
    let lock = YTDLP_INSTALL_LOCK.get_or_init(|| tokio::sync::Mutex::new(()));
    let _guard = lock.lock().await;

    let base = base_url.trim_end_matches('/');
    let sums_url = format!("{base}/SHA2-256SUMS");
    let bin_url = format!("{base}/{asset}");

    info!(asset, base, "Downloading yt-dlp checksums");
    let sums_resp = client
        .get(&sums_url)
        .header(reqwest::header::USER_AGENT, crate::probe::DEFAULT_USER_AGENT)
        .send()
        .await?
        .error_for_status()?;
    let sums_text = sums_resp.text().await?;
    let expected_sha = parse_sha256sums(&sums_text, asset).ok_or_else(|| {
        LinuxDmError::Internal(format!(
            "Could not find a valid SHA-256 checksum for '{asset}' in yt-dlp release checksums"
        ))
    })?;

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = dest.with_extension(format!(
        "part.{}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));

    info!(asset, "Downloading standalone yt-dlp binary");
    let bin_resp = client
        .get(&bin_url)
        .header(reqwest::header::USER_AGENT, crate::probe::DEFAULT_USER_AGENT)
        .send()
        .await?
        .error_for_status()?;
    if let Some(len) = bin_resp.content_length() {
        if len > MAX_YTDLP_BINARY_BYTES {
            return Err(LinuxDmError::Internal(format!(
                "Refusing oversized yt-dlp binary ({len} bytes)"
            )));
        }
    }

    let mut file = std::fs::File::create(&part)?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut stream = bin_resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                return Err(e.into());
            }
        };
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded > MAX_YTDLP_BINARY_BYTES {
            let _ = std::fs::remove_file(&part);
            return Err(LinuxDmError::Internal("yt-dlp download exceeded size limit".into()));
        }
        hasher.update(&chunk);
        if let Err(e) = file.write_all(&chunk) {
            let _ = std::fs::remove_file(&part);
            return Err(e.into());
        }
    }
    file.flush()?;
    drop(file);

    let actual_sha = hex::encode(hasher.finalize());
    if actual_sha != expected_sha {
        let _ = std::fs::remove_file(&part);
        return Err(LinuxDmError::ChecksumMismatch {
            algorithm: "sha256".into(),
            expected: expected_sha,
            actual: actual_sha,
        });
    }

    #[cfg(unix)]
    std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
    let Some(version) = read_ytdlp_version(&part).await else {
        let _ = std::fs::remove_file(&part);
        return Err(LinuxDmError::Internal(
            "Downloaded yt-dlp binary failed verification (`--version` did not succeed)".into(),
        ));
    };

    std::fs::rename(&part, dest)?;
    info!(version = %version, path = %dest.display(), "Installed managed yt-dlp");
    Ok(version)
}

fn extract_zip_bundle(zip_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| LinuxDmError::Internal(format!("Invalid yt-dlp bundle zip archive: {e}")))?;
    if archive.len() > MAX_YTDLP_BUNDLE_FILES {
        return Err(LinuxDmError::Internal(format!(
            "Refusing yt-dlp bundle with too many entries ({})",
            archive.len()
        )));
    }
    std::fs::create_dir_all(dest_dir)?;
    let mut extracted_bytes: u64 = 0;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| LinuxDmError::Internal(format!("Failed reading zip entry {i}: {e}")))?;
        let Some(rel_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            return Err(LinuxDmError::Internal(
                "Refusing yt-dlp bundle containing unsafe path traversal entry".into(),
            ));
        };
        let out_path = dest_dir.join(&rel_path);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out_file = std::fs::File::create(&out_path)?;
        let copied = std::io::copy(&mut entry, &mut out_file)?;
        extracted_bytes = extracted_bytes.saturating_add(copied);
        if extracted_bytes > MAX_YTDLP_EXTRACTED_BYTES {
            return Err(LinuxDmError::Internal(
                "yt-dlp bundle exceeded maximum extracted size limit".into(),
            ));
        }
        out_file.flush()?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            let perms = mode & 0o777;
            if perms != 0 {
                let _ = std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(perms));
            }
        }
    }
    Ok(())
}

/// Download, SHA2-256 verify, extract, smoke-test, and atomically install a `--onedir` `yt-dlp`
/// zip bundle from `base_url` into `bundle_dir`.
pub async fn install_ytdlp_bundle_from_base_url(
    client: &Client,
    base_url: &str,
    bundle_dir: &Path,
    asset: &str,
) -> Result<(PathBuf, String)> {
    let lock = YTDLP_INSTALL_LOCK.get_or_init(|| tokio::sync::Mutex::new(()));
    let _guard = lock.lock().await;

    let base = base_url.trim_end_matches('/');
    let sums_url = format!("{base}/SHA2-256SUMS");
    let zip_url = format!("{base}/{asset}");

    info!(asset, base, "Downloading yt-dlp checksums for onedir bundle");
    let sums_resp = client
        .get(&sums_url)
        .header(reqwest::header::USER_AGENT, crate::probe::DEFAULT_USER_AGENT)
        .send()
        .await?
        .error_for_status()?;
    let sums_text = sums_resp.text().await?;
    let expected_sha = parse_sha256sums(&sums_text, asset).ok_or_else(|| {
        LinuxDmError::Internal(format!(
            "Could not find a valid SHA-256 checksum for '{asset}' in yt-dlp release checksums"
        ))
    })?;

    let parent = bundle_dir
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&parent)?;
    let pid = std::process::id();
    let nonce = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let zip_part = parent.join(format!("yt-dlp-bundle.{pid}.{nonce}.zip.part"));
    let staging = parent.join(format!("yt-dlp-bundle.staging.{pid}.{nonce}"));

    info!(asset, "Downloading fast yt-dlp onedir bundle");
    let zip_resp = client
        .get(&zip_url)
        .header(reqwest::header::USER_AGENT, crate::probe::DEFAULT_USER_AGENT)
        .send()
        .await?
        .error_for_status()?;
    if let Some(len) = zip_resp.content_length() {
        if len > MAX_YTDLP_BUNDLE_BYTES {
            return Err(LinuxDmError::Internal(format!(
                "Refusing oversized yt-dlp bundle ({len} bytes)"
            )));
        }
    }

    let mut file = std::fs::File::create(&zip_part)?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut stream = zip_resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                let _ = std::fs::remove_file(&zip_part);
                return Err(e.into());
            }
        };
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded > MAX_YTDLP_BUNDLE_BYTES {
            let _ = std::fs::remove_file(&zip_part);
            return Err(LinuxDmError::Internal(
                "yt-dlp bundle download exceeded size limit".into(),
            ));
        }
        hasher.update(&chunk);
        if let Err(e) = file.write_all(&chunk) {
            let _ = std::fs::remove_file(&zip_part);
            return Err(e.into());
        }
    }
    file.flush()?;
    drop(file);

    let actual_sha = hex::encode(hasher.finalize());
    if actual_sha != expected_sha {
        let _ = std::fs::remove_file(&zip_part);
        return Err(LinuxDmError::ChecksumMismatch {
            algorithm: "sha256".into(),
            expected: expected_sha,
            actual: actual_sha,
        });
    }

    let zip_for_extract = zip_part.clone();
    let staging_for_extract = staging.clone();
    let extract_res = tokio::task::spawn_blocking(move || {
        extract_zip_bundle(&zip_for_extract, &staging_for_extract)
    })
    .await
    .map_err(|e| LinuxDmError::Internal(format!("Bundle extraction task failed: {e}")))?;
    let _ = std::fs::remove_file(&zip_part);
    if let Err(e) = extract_res {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }

    let Some(staged_exe) = find_bundle_executable(&staging) else {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(LinuxDmError::Internal(
            "Extracted yt-dlp bundle did not contain a yt-dlp executable".into(),
        ));
    };
    #[cfg(unix)]
    std::fs::set_permissions(&staged_exe, std::fs::Permissions::from_mode(0o755))?;
    let Some(version) = read_ytdlp_version(&staged_exe).await else {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(LinuxDmError::Internal(
            "Extracted yt-dlp bundle failed verification (`--version` did not succeed)".into(),
        ));
    };

    let exe_rel = staged_exe
        .strip_prefix(&staging)
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(ytdlp_asset_name()));

    let backup = parent.join(format!("yt-dlp-bundle.old.{pid}.{nonce}"));
    let had_existing = bundle_dir.exists();
    if had_existing {
        if let Err(e) = std::fs::rename(bundle_dir, &backup) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e.into());
        }
    }
    if let Err(e) = std::fs::rename(&staging, bundle_dir) {
        if had_existing {
            let _ = std::fs::rename(&backup, bundle_dir);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e.into());
    }
    if had_existing {
        let _ = std::fs::remove_dir_all(&backup);
    }

    let final_exe = bundle_dir.join(exe_rel);
    info!(version = %version, path = %final_exe.display(), "Installed managed yt-dlp onedir bundle");
    Ok((final_exe, version))
}

/// Download (or update) LinuxDM's managed `yt-dlp` into `~/.local/share/linuxdm/bin`.
/// Prefers the fast `--onedir` zip bundle (avoids per-run PyInstaller unpacking), falling back
/// to the standalone single-file binary if the bundle asset is unavailable.
pub async fn install_or_update_ytdlp(settings: &AppSettings) -> Result<YtdlpStatus> {
    let client = build_http_client(&settings.proxy)?;
    let base_url = resolve_ytdlp_release_base(&client).await;

    if let Some(zip_asset) = ytdlp_bundle_asset_name() {
        let bundle_dir = managed_ytdlp_bundle_dir();
        match install_ytdlp_bundle_from_base_url(&client, &base_url, &bundle_dir, zip_asset).await {
            Ok((exe, version)) => {
                // Clean up legacy single-file binary now that the faster bundle is active.
                let legacy = managed_ytdlp_path();
                if legacy.is_file() {
                    let _ = std::fs::remove_file(&legacy);
                }
                return Ok(YtdlpStatus {
                    available: true,
                    managed: true,
                    path: Some(exe.to_string_lossy().into_owned()),
                    version: Some(version),
                    js_runtime: find_js_runtime().map(|(name, _)| name.to_string()),
                    ffmpeg_available: find_ffmpeg().is_some(),
                });
            }
            Err(err @ LinuxDmError::ChecksumMismatch { .. }) => return Err(err),
            Err(err) => {
                warn!(error = %err, asset = zip_asset, "Fast yt-dlp onedir bundle install failed; falling back to single-file binary");
            }
        }
    }

    let dest = managed_ytdlp_path();
    let version = install_ytdlp_from_base_url(&client, &base_url, &dest, ytdlp_asset_name()).await?;
    Ok(YtdlpStatus {
        available: true,
        managed: true,
        path: Some(dest.to_string_lossy().into_owned()),
        version: Some(version),
        js_runtime: find_js_runtime().map(|(name, _)| name.to_string()),
        ffmpeg_available: find_ffmpeg().is_some(),
    })
}

// =====================================================================================
// yt-dlp JSON
// =====================================================================================

#[derive(Debug, Clone, Deserialize, Default)]
pub struct YtFragment {
    pub url: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct YtDownloaderOptions {
    pub http_chunk_size: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct YtFormat {
    #[serde(default)]
    pub format_id: String,
    pub url: Option<String>,
    pub protocol: Option<String>,
    pub ext: Option<String>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub tbr: Option<f64>,
    pub abr: Option<f64>,
    pub filesize: Option<u64>,
    pub filesize_approx: Option<f64>,
    pub language: Option<String>,
    pub format_note: Option<String>,
    #[serde(default)]
    pub http_headers: HashMap<String, String>,
    /// Cookies yt-dlp would send with this format: `name=value; Domain=...; ...`.
    pub cookies: Option<String>,
    pub fragments: Option<Vec<YtFragment>>,
    pub fragment_base_url: Option<String>,
    pub downloader_options: Option<YtDownloaderOptions>,
    /// `true`, `false` or `"maybe"`.
    pub has_drm: Option<serde_json::Value>,
}

impl YtFormat {
    fn has_video(&self) -> bool {
        self.vcodec.as_deref().is_some_and(|c| c != "none")
            || (self.vcodec.is_none() && self.height.is_some())
    }

    fn has_audio(&self) -> bool {
        match self.acodec.as_deref() {
            Some(c) => c != "none",
            // Unknown codecs on a video format usually mean a muxed file.
            None => self.vcodec.is_none(),
        }
    }

    fn is_drm(&self) -> bool {
        matches!(self.has_drm, Some(serde_json::Value::Bool(true)))
    }

    fn protocol(&self) -> &str {
        self.protocol.as_deref().unwrap_or("https")
    }

    /// Formats LinuxDM can download itself.
    fn is_supported(&self) -> bool {
        let usable_url = self.url.as_deref().is_some_and(|u| u.starts_with("http://") || u.starts_with("https://"));
        match self.protocol() {
            "http" | "https" => usable_url,
            "m3u8" | "m3u8_native" => usable_url,
            "http_dash_segments" | "http_dash_segments_generator" => {
                self.fragments.as_ref().is_some_and(|f| !f.is_empty())
            }
            _ => false,
        }
    }

    fn size(&self, duration: Option<f64>) -> Option<u64> {
        self.filesize
            .or(self.filesize_approx.map(|v| v as u64))
            .or_else(|| match (self.tbr, duration) {
                (Some(tbr), Some(d)) if d > 0.0 => Some((tbr * 1000.0 * d / 8.0) as u64),
                _ => None,
            })
    }

    fn bitrate(&self) -> f64 {
        self.tbr.or(self.abr).unwrap_or(0.0)
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct YtInfo {
    #[serde(rename = "_type")]
    pub kind: Option<String>,
    pub title: Option<String>,
    pub duration: Option<f64>,
    pub webpage_url: Option<String>,
    pub live_status: Option<String>,
    pub is_live: Option<bool>,
    pub formats: Option<Vec<YtFormat>>,
}

/// Parse `yt-dlp -J` output. Single-format results (no `formats` list) become one format.
pub fn parse_ytdlp_json(raw: &[u8]) -> Result<(YtInfo, Vec<YtFormat>)> {
    let info: YtInfo = serde_json::from_slice(raw)?;
    if info.kind.as_deref().is_some_and(|k| k == "playlist" || k == "multi_video") {
        return Err(LinuxDmError::Unsupported(
            "This page is a playlist; open a single video to download it".into(),
        ));
    }
    let formats = match &info.formats {
        Some(f) if !f.is_empty() => f.clone(),
        _ => {
            let mut single: YtFormat = serde_json::from_slice(raw)?;
            if single.format_id.is_empty() {
                single.format_id = "0".into();
            }
            vec![single]
        }
    };
    Ok((info, formats))
}

// =====================================================================================
// Quality list
// =====================================================================================

fn label_for(f: &YtFormat) -> String {
    match f.height {
        Some(h) => match f.fps {
            Some(fps) if fps > 31.0 => format!("{h}p{}", fps.round() as u32),
            _ => format!("{h}p"),
        },
        None => f.format_note.clone().unwrap_or_else(|| f.format_id.clone()),
    }
}

fn codec_short(c: Option<&str>) -> Option<&str> {
    c.filter(|c| *c != "none").map(|c| c.split('.').next().unwrap_or(c))
}

/// Build the quality list (best first) from yt-dlp formats.
pub fn page_variants(formats: &[YtFormat], duration: Option<f64>, ffmpeg: bool) -> Vec<StreamVariant> {
    let usable: Vec<&YtFormat> = formats.iter().filter(|f| f.is_supported() && !f.is_drm()).collect();
    let best_audio = usable
        .iter()
        .filter(|f| f.has_audio() && !f.has_video())
        .max_by(|a, b| a.bitrate().total_cmp(&b.bitrate()))
        .copied();

    // One entry per resolution/frame rate: the highest-bitrate format, preferring separate
    // video (+ best audio) when ffmpeg can merge it, else a file that already has sound.
    let mut by_res: HashMap<(u32, u32), &YtFormat> = HashMap::new();
    for f in usable.iter().filter(|f| f.has_video()) {
        let separate = !f.has_audio();
        if separate && (!ffmpeg || best_audio.is_none()) {
            continue;
        }
        let key = (f.height.unwrap_or(0), f.fps.map(|v| v.round() as u32).unwrap_or(0));
        let better = match by_res.get(&key) {
            None => true,
            Some(cur) => {
                let cur_sep = !cur.has_audio();
                (separate && !cur_sep) || (separate == cur_sep && f.bitrate() > cur.bitrate())
            }
        };
        if better {
            by_res.insert(key, f);
        }
    }

    let mut variants: Vec<StreamVariant> = by_res
        .values()
        .map(|f| {
            let audio = (!f.has_audio()).then_some(best_audio).flatten();
            let size = match (f.size(duration), audio.and_then(|a| a.size(duration))) {
                (Some(v), Some(a)) => Some(v + a),
                (Some(v), None) if audio.is_none() => Some(v),
                _ => None,
            };
            let mut codecs: Vec<&str> = Vec::new();
            codecs.extend(codec_short(f.vcodec.as_deref()));
            codecs.extend(codec_short(audio.map_or(f.acodec.as_deref(), |a| a.acodec.as_deref())));
            let bandwidth = (f.bitrate() + audio.map(|a| a.bitrate()).unwrap_or(0.0)) * 1000.0;
            StreamVariant {
                label: label_for(f),
                video_id: Some(f.format_id.clone()),
                audio_id: audio.map(|a| a.format_id.clone()),
                width: f.width,
                height: f.height,
                bandwidth: (bandwidth > 0.0).then_some(bandwidth as u64),
                frame_rate: f.fps,
                codecs: (!codecs.is_empty()).then(|| codecs.join(",")),
                audio_label: audio.and_then(|a| a.language.clone()),
                audio_only: false,
                estimated_size: size,
            }
        })
        .collect();

    if let Some(a) = best_audio {
        variants.push(StreamVariant {
            label: "Audio only".into(),
            video_id: None,
            audio_id: Some(a.format_id.clone()),
            width: None,
            height: None,
            bandwidth: (a.bitrate() > 0.0).then(|| (a.bitrate() * 1000.0) as u64),
            frame_rate: None,
            codecs: codec_short(a.acodec.as_deref()).map(String::from),
            audio_label: a.language.clone(),
            audio_only: true,
            estimated_size: a.size(duration),
        });
    }
    variants.sort_by(|a, b| {
        a.audio_only
            .cmp(&b.audio_only)
            .then(b.height.unwrap_or(0).cmp(&a.height.unwrap_or(0)))
            .then(b.frame_rate.unwrap_or(0.0).total_cmp(&a.frame_rate.unwrap_or(0.0)))
            .then(b.bandwidth.unwrap_or(0).cmp(&a.bandwidth.unwrap_or(0)))
    });
    variants
}

// =====================================================================================
// YouTube fast detection, direct HTML probe, and extraction cache
// =====================================================================================

fn is_valid_youtube_id(id: &str) -> bool {
    (6..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Extract the YouTube video ID from watch, shorts, live, embed, or `youtu.be` URLs.
pub fn youtube_video_id(raw_url: &str) -> Option<String> {
    let url = Url::parse(raw_url.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    match host {
        "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtube-nocookie.com" => {
            let path = url.path();
            if path == "/watch" {
                return url
                    .query_pairs()
                    .find(|(k, _)| k == "v")
                    .map(|(_, v)| v.into_owned())
                    .filter(|id| is_valid_youtube_id(id));
            }
            for prefix in ["/shorts/", "/live/", "/embed/", "/v/"] {
                if let Some(rest) = path.strip_prefix(prefix) {
                    let seg = rest.split('/').next().unwrap_or("");
                    if is_valid_youtube_id(seg) {
                        return Some(seg.to_string());
                    }
                }
            }
            None
        }
        "youtu.be" => {
            let seg = url.path().trim_start_matches('/').split('/').next().unwrap_or("");
            is_valid_youtube_id(seg).then(|| seg.to_string())
        }
        _ => None,
    }
}

pub fn is_youtube_url(raw_url: &str) -> bool {
    youtube_video_id(raw_url).is_some()
}

fn canonical_page_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(mut url) = Url::parse(trimmed) {
        url.set_fragment(None);
        return url.to_string();
    }
    trimmed.split('#').next().unwrap_or(trimmed).to_string()
}

fn proxy_fingerprint(proxy: &ProxyConfig) -> String {
    match proxy.mode {
        ProxyMode::System => "system".into(),
        ProxyMode::None => "none".into(),
        ProxyMode::Manual => format!(
            "manual:{}:{}:{}",
            proxy.url.as_deref().unwrap_or(""),
            proxy.username.as_deref().unwrap_or(""),
            proxy.password.as_deref().is_some_and(|p| !p.is_empty()),
        ),
    }
}

/// Cookies that identify the signed-in YouTube account. YouTube rotates others (`SIDCC`,
/// `__Secure-*PSIDTS`, ...) every few minutes or requests, so they must not affect caching.
const YOUTUBE_ACCOUNT_COOKIES: [&str; 10] = [
    "SID",
    "HSID",
    "SSID",
    "APISID",
    "SAPISID",
    "__Secure-1PSID",
    "__Secure-3PSID",
    "__Secure-1PAPISID",
    "__Secure-3PAPISID",
    "LOGIN_INFO",
];

/// Identify the browser session a page was extracted with, so accounts never share results.
/// YouTube uses only its account cookies; other sites use the whole cookie header.
fn cookies_fingerprint(page_url: &str, secrets: Option<&DownloadSecrets>) -> [u8; 32] {
    let cookies = secrets
        .and_then(|s| s.cookies.as_deref())
        .map(str::trim)
        .unwrap_or_default();
    let mut hasher = Sha256::new();
    if is_youtube_url(page_url) {
        let mut account: Vec<&str> = cookies
            .split(';')
            .map(str::trim)
            .filter(|pair| {
                pair.split_once('=')
                    .is_some_and(|(name, _)| YOUTUBE_ACCOUNT_COOKIES.contains(&name))
            })
            .collect();
        account.sort_unstable();
        hasher.update(account.join(";").as_bytes());
    } else {
        hasher.update(cookies.as_bytes());
    }
    hasher.finalize().into()
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    bin: PathBuf,
    url: String,
    proxy_key: String,
    cookies_hash: [u8; 32],
}

type ExtractionOutcome = std::result::Result<(YtInfo, Vec<YtFormat>), String>;
type InflightRx = tokio::sync::watch::Receiver<Option<ExtractionOutcome>>;

struct CachedExtraction {
    info: YtInfo,
    formats: Vec<YtFormat>,
    inserted_at: Instant,
}

#[derive(Default)]
struct CacheInner {
    entries: HashMap<CacheKey, CachedExtraction>,
    inflight: HashMap<CacheKey, InflightRx>,
}

/// Bounded in-memory TTL cache + in-flight request coalescer for `yt-dlp` page extractions.
///
/// Media URLs from sites such as YouTube stay valid for hours, so caching recent extractions
/// for 15 minutes eliminates duplicate `yt-dlp` runs across extension probe -> confirmation
/// modal -> download start while still refreshing expired links on later resumes.
pub struct ExtractionCache {
    inner: std::sync::Mutex<CacheInner>,
    ttl: Duration,
}

impl Default for ExtractionCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ExtractionCache {
    pub fn new() -> Self {
        Self::with_ttl(EXTRACTION_CACHE_TTL)
    }

    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            inner: std::sync::Mutex::new(CacheInner::default()),
            ttl,
        }
    }

    fn make_key(
        bin: PathBuf,
        settings: &AppSettings,
        page_url: &str,
        secrets: Option<&DownloadSecrets>,
    ) -> CacheKey {
        CacheKey {
            bin,
            url: canonical_page_url(page_url),
            proxy_key: proxy_fingerprint(&settings.proxy),
            cookies_hash: cookies_fingerprint(page_url, secrets),
        }
    }

    fn insert_locked(
        &self,
        guard: &mut CacheInner,
        key: CacheKey,
        info: YtInfo,
        formats: Vec<YtFormat>,
    ) {
        let ttl = self.ttl;
        guard.entries.retain(|_, v| v.inserted_at.elapsed() < ttl);
        if guard.entries.len() >= EXTRACTION_CACHE_MAX_ENTRIES && !guard.entries.contains_key(&key) {
            if let Some(oldest_key) = guard
                .entries
                .iter()
                .min_by_key(|(_, v)| v.inserted_at)
                .map(|(k, _)| k.clone())
            {
                guard.entries.remove(&oldest_key);
            }
        }
        guard.entries.insert(
            key,
            CachedExtraction {
                info,
                formats,
                inserted_at: Instant::now(),
            },
        );
    }

    /// Return an already-cached extraction without running `yt-dlp`, if present and fresh.
    pub fn peek_cached(
        &self,
        settings: &AppSettings,
        page_url: &str,
        secrets: Option<&DownloadSecrets>,
    ) -> Option<(YtInfo, Vec<YtFormat>)> {
        let bin = find_ytdlp()?;
        let key = Self::make_key(bin, settings, page_url, secrets);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.entries.get(&key) {
            if entry.inserted_at.elapsed() < self.ttl {
                return Some((entry.info.clone(), entry.formats.clone()));
            }
        }
        guard.entries.remove(&key);
        None
    }

    /// Return a cached extraction, await an identical in-flight extraction, or run `yt-dlp` once.
    pub async fn get_or_extract(
        self: &Arc<Self>,
        settings: &AppSettings,
        page_url: &str,
        secrets: Option<&DownloadSecrets>,
    ) -> Result<(YtInfo, Vec<YtFormat>)> {
        let bin = find_ytdlp().ok_or_else(|| {
            LinuxDmError::Unsupported(
                "Downloading from this site needs yt-dlp. Install it (e.g. `pipx install yt-dlp` or your package manager), then try again".into(),
            )
        })?;
        let key = Self::make_key(bin, settings, page_url, secrets);

        let mut rx = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.entries.get(&key) {
                if entry.inserted_at.elapsed() < self.ttl {
                    debug!(url = %key.url, "yt-dlp extraction cache hit");
                    return Ok((entry.info.clone(), entry.formats.clone()));
                }
                guard.entries.remove(&key);
            }
            if let Some(existing_rx) = guard.inflight.get(&key) {
                debug!(url = %key.url, "Joining in-flight yt-dlp extraction");
                existing_rx.clone()
            } else {
                let (tx, rx) = tokio::sync::watch::channel(None);
                guard.inflight.insert(key.clone(), rx.clone());

                let cache = self.clone();
                let key_task = key.clone();
                let settings_owned = settings.clone();
                let url_owned = page_url.to_string();
                let secrets_owned = secrets.cloned();

                tokio::spawn(async move {
                    let res =
                        run_ytdlp_uncached(&settings_owned, &url_owned, secrets_owned.as_ref())
                            .await;
                    let outcome = match res {
                        Ok(pair) => {
                            let mut g = cache.inner.lock().unwrap_or_else(|e| e.into_inner());
                            cache.insert_locked(&mut g, key_task.clone(), pair.0.clone(), pair.1.clone());
                            g.inflight.remove(&key_task);
                            Ok(pair)
                        }
                        Err(err) => {
                            let mut g = cache.inner.lock().unwrap_or_else(|e| e.into_inner());
                            g.inflight.remove(&key_task);
                            Err(err.to_string())
                        }
                    };
                    let _ = tx.send(Some(outcome));
                });

                rx
            }
        };

        loop {
            if let Some(res) = rx.borrow().clone() {
                return res.map_err(LinuxDmError::Unsupported);
            }
            if rx.changed().await.is_err() {
                return Err(LinuxDmError::Unsupported(
                    "yt-dlp extraction was cancelled".into(),
                ));
            }
        }
    }

    /// Start extracting `page_url` in the background if not already cached or in flight.
    pub fn warm_in_background(
        self: &Arc<Self>,
        settings: AppSettings,
        page_url: String,
        secrets: Option<DownloadSecrets>,
    ) {
        let Some(bin) = find_ytdlp() else {
            return;
        };
        if !Url::parse(page_url.trim())
            .ok()
            .is_some_and(|u| matches!(u.scheme(), "http" | "https"))
        {
            return;
        }
        let key = Self::make_key(bin, &settings, &page_url, secrets.as_ref());
        {
            let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard
                .entries
                .get(&key)
                .is_some_and(|e| e.inserted_at.elapsed() < self.ttl)
            {
                return;
            }
            if guard.inflight.contains_key(&key) {
                return;
            }
        }
        let cache = self.clone();
        tokio::spawn(async move {
            let _ = cache
                .get_or_extract(&settings, &page_url, secrets.as_ref())
                .await;
        });
    }

    /// Evict cached extractions for `page_url` (e.g. after a CDN HTTP 403/410 signals expiry).
    pub fn invalidate_url(&self, page_url: &str) {
        let canonical = canonical_page_url(page_url);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.retain(|k, _| k.url != canonical);
    }

    /// Evict all cached extractions (e.g. after upgrading `yt-dlp`).
    pub fn clear(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.clear();
    }
}

/// Extract the balanced JSON object literal assigned to `marker` (e.g. `ytInitialPlayerResponse = {...}`).
fn extract_assigned_json<'a>(html: &'a str, marker: &str) -> Option<&'a str> {
    let mut search_from = 0usize;
    while let Some(pos) = html[search_from..].find(marker) {
        let abs = search_from + pos + marker.len();
        search_from = abs;
        let rest = html[abs..].trim_start();
        let Some(after_eq) = rest.strip_prefix('=') else {
            continue;
        };
        let obj = after_eq.trim_start();
        if !obj.starts_with('{') {
            continue;
        }
        let bytes = obj.as_bytes();
        let mut depth: usize = 0;
        let mut in_string = false;
        let mut escaped = false;
        for (i, &b) in bytes.iter().enumerate() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_string = false;
                }
                continue;
            }
            match b {
                b'"' => in_string = true,
                b'{' => depth += 1,
                b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(&obj[..=i]);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn parse_youtube_mime_codecs(mime_type: &str) -> (Option<String>, Option<String>, Option<String>) {
    let base = mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let ext = base.split('/').nth(1).map(String::from);
    let codecs_raw = mime_type
        .split(';')
        .skip(1)
        .find_map(|part| {
            let trimmed = part.trim();
            let rest = trimmed
                .strip_prefix("codecs=")
                .or_else(|| trimmed.strip_prefix("CODECS="))?;
            Some(rest.trim_matches('"').trim_matches('\''))
        })
        .unwrap_or("");
    let codec_list: Vec<&str> = codecs_raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    if base.starts_with("video/") {
        let vcodec = codec_list.first().map(|s| (*s).to_string());
        let acodec = if codec_list.len() >= 2 {
            Some(codec_list[1].to_string())
        } else {
            Some("none".to_string())
        };
        (ext, vcodec, acodec)
    } else if base.starts_with("audio/") {
        let acodec = codec_list.first().map(|s| (*s).to_string());
        (ext, Some("none".to_string()), acodec)
    } else {
        (ext, None, None)
    }
}

/// Parse YouTube's embedded `ytInitialPlayerResponse` JSON into a LinuxDM [`StreamInfo`].
/// Used for sub-second quality listing before `yt-dlp` finishes resolving download URLs.
pub fn parse_youtube_player_response(
    raw_json: &str,
    page_url: &str,
    ffmpeg: bool,
) -> Option<StreamInfo> {
    let root: serde_json::Value = serde_json::from_str(raw_json).ok()?;
    let playability = root
        .get("playabilityStatus")
        .and_then(|p| p.get("status"))
        .and_then(|s| s.as_str());
    if playability != Some("OK") {
        return None;
    }

    let details = root.get("videoDetails")?;
    let title = details
        .get("title")
        .and_then(|v| v.as_str())
        .map(String::from);
    let duration = details
        .get("lengthSeconds")
        .and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| v.as_f64())
        })
        .filter(|d| *d > 0.0);
    let is_live = details
        .get("isLive")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        || root
            .pointer("/microformat/playerMicroformatRenderer/liveBroadcastDetails/isLiveNow")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

    let sd = root.get("streamingData")?;
    let mut raw_entries: Vec<(&serde_json::Value, bool)> = Vec::new();
    if let Some(arr) = sd.get("formats").and_then(|v| v.as_array()) {
        raw_entries.extend(arr.iter().map(|v| (v, true)));
    }
    if let Some(arr) = sd.get("adaptiveFormats").and_then(|v| v.as_array()) {
        raw_entries.extend(arr.iter().map(|v| (v, false)));
    }
    if raw_entries.is_empty() && !is_live {
        return None;
    }

    let has_default_audio_track = raw_entries.iter().any(|(v, _)| {
        v.get("audioTrack")
            .and_then(|a| a.get("audioIsDefault"))
            .and_then(|b| b.as_bool())
            .unwrap_or(false)
    });
    let has_non_drc_audio = raw_entries.iter().any(|(v, _)| {
        let is_audio = v
            .get("mimeType")
            .and_then(|m| m.as_str())
            .is_some_and(|m| m.to_ascii_lowercase().starts_with("audio/"));
        let is_drc = v.get("isDrc").and_then(|b| b.as_bool()).unwrap_or(false)
            || v.get("xtags")
                .and_then(|x| x.as_str())
                .is_some_and(|x| x.contains("drc=1"));
        is_audio && !is_drc
    });

    let mut formats = Vec::with_capacity(raw_entries.len());
    for (entry, is_muxed) in raw_entries {
        let Some(itag) = entry.get("itag").and_then(|v| v.as_u64()) else {
            continue;
        };
        let mime_type = entry
            .get("mimeType")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let (ext, vcodec, mut acodec) = parse_youtube_mime_codecs(mime_type);
        if is_muxed && acodec.as_deref() == Some("none") {
            acodec = None;
        }
        let is_audio_only = vcodec.as_deref() == Some("none") && acodec.as_deref() != Some("none");
        if is_audio_only {
            if has_default_audio_track {
                if let Some(track) = entry.get("audioTrack") {
                    if !track
                        .get("audioIsDefault")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false)
                    {
                        continue;
                    }
                }
            }
            if has_non_drc_audio {
                let is_drc = entry.get("isDrc").and_then(|b| b.as_bool()).unwrap_or(false)
                    || entry
                        .get("xtags")
                        .and_then(|x| x.as_str())
                        .is_some_and(|x| x.contains("drc=1"));
                if is_drc {
                    continue;
                }
            }
        }

        let width = entry
            .get("width")
            .and_then(|v| v.as_u64())
            .and_then(|v| u32::try_from(v).ok());
        let height = entry
            .get("height")
            .and_then(|v| v.as_u64())
            .and_then(|v| u32::try_from(v).ok());
        let fps = entry.get("fps").and_then(|v| v.as_f64());
        let bitrate_bps = entry
            .get("averageBitrate")
            .or_else(|| entry.get("bitrate"))
            .and_then(|v| v.as_f64());
        let tbr = bitrate_bps.map(|b| b / 1000.0);
        let filesize = entry.get("contentLength").and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .or_else(|| v.as_u64())
        });
        let language = entry.get("audioTrack").and_then(|t| {
            t.get("displayName")
                .or_else(|| t.get("id"))
                .and_then(|s| s.as_str())
                .map(String::from)
        });
        let has_drm = entry
            .get("drmFamilies")
            .and_then(|v| v.as_array())
            .is_some_and(|arr| !arr.is_empty());

        formats.push(YtFormat {
            format_id: itag.to_string(),
            // Placeholder URL used solely for `page_variants` listing; actual downloads always
            // resolve real signed CDN URLs via `yt-dlp`.
            url: Some("https://www.youtube.com/watch".into()),
            protocol: Some("https".into()),
            ext,
            vcodec,
            acodec,
            width,
            height,
            fps,
            tbr,
            abr: is_audio_only.then_some(tbr).flatten(),
            filesize,
            filesize_approx: None,
            language,
            format_note: entry
                .get("qualityLabel")
                .and_then(|v| v.as_str())
                .map(String::from),
            http_headers: HashMap::new(),
            cookies: None,
            fragments: None,
            fragment_base_url: None,
            downloader_options: None,
            has_drm: has_drm.then_some(serde_json::Value::Bool(true)),
        });
    }

    let variants = page_variants(&formats, duration, ffmpeg);
    let all_drm = !formats.is_empty() && formats.iter().all(|f| f.is_drm());
    if !is_live && !all_drm {
        if variants.is_empty() {
            return None;
        }
        // Without ffmpeg, desktop web HTML often omits muxed format 18; let yt-dlp find it.
        if !ffmpeg && variants.iter().all(|v| v.audio_only) {
            return None;
        }
    }

    Some(StreamInfo {
        kind: StreamKind::Page,
        manifest_url: canonical_page_url(page_url),
        title,
        duration_secs: duration,
        is_live,
        drm_protected: all_drm,
        ffmpeg_available: ffmpeg,
        variants,
    })
}

async fn probe_youtube_fast(
    client: &Client,
    page_url: &str,
    video_id: &str,
    secrets: Option<&DownloadSecrets>,
) -> Option<StreamInfo> {
    let fetch_url = format!(
        "https://www.youtube.com/watch?v={video_id}&hl=en&bpctr=9999999999&has_verified=1"
    );
    let ua = secrets
        .and_then(|s| s.user_agent.as_deref())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(YOUTUBE_FAST_PROBE_UA);
    let mut req = client
        .get(&fetch_url)
        .header(reqwest::header::USER_AGENT, ua)
        .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
        .header(reqwest::header::ACCEPT_ENCODING, "gzip");
    if let Some(cookies) = secrets
        .and_then(|s| s.cookies.as_deref())
        .filter(|c| !c.trim().is_empty())
    {
        req = req.header(reqwest::header::COOKIE, cookies);
    }

    let resp = tokio::time::timeout(YOUTUBE_FAST_PROBE_TIMEOUT, req.send())
        .await
        .ok()?
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }

    let is_gzip = resp
        .headers()
        .get(reqwest::header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|enc| enc.to_ascii_lowercase().contains("gzip"));

    let mut buf = Vec::with_capacity(256 * 1024);
    let mut stream = resp.bytes_stream();
    let read_res = tokio::time::timeout(YOUTUBE_FAST_PROBE_TIMEOUT, async {
        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.ok()?;
            buf.extend_from_slice(&chunk);
            if buf.len() > MAX_YOUTUBE_HTML_BYTES {
                break;
            }
        }
        Some(())
    })
    .await
    .ok()
    .flatten();
    read_res?;

    let decoded = if is_gzip {
        use std::io::Read;
        let mut out = Vec::with_capacity(buf.len().saturating_mul(4).min(MAX_YOUTUBE_HTML_BYTES));
        let mut decoder = flate2::read::GzDecoder::new(buf.as_slice()).take(MAX_YOUTUBE_HTML_BYTES as u64);
        decoder.read_to_end(&mut out).ok()?;
        out
    } else {
        buf
    };

    let html = String::from_utf8_lossy(&decoded);
    let raw_json = extract_assigned_json(&html, "ytInitialPlayerResponse")?;
    let info = parse_youtube_player_response(raw_json, page_url, find_ffmpeg().is_some())?;
    debug!(
        video_id,
        variants = info.variants.len(),
        "Fast YouTube HTML probe succeeded"
    );
    Some(info)
}

// =====================================================================================
// Running yt-dlp
// =====================================================================================

/// Netscape cookie file holding the browser's cookies for the page, readable only by us
/// (IPC-06: cookies never go on a command line). Removed when dropped.
struct CookieFile(PathBuf);

impl CookieFile {
    fn create(page_url: &str, cookie_header: &str) -> Result<Self> {
        let url = Url::parse(page_url).map_err(|e| LinuxDmError::InvalidUrl(e.to_string()))?;
        let host = url.host_str().unwrap_or_default();
        let domain = format!(".{}", host.strip_prefix("www.").unwrap_or(host));
        let secure = if url.scheme() == "https" { "TRUE" } else { "FALSE" };
        let expires = chrono::Utc::now().timestamp() + 86_400;
        let mut body = String::from("# Netscape HTTP Cookie File\n");
        for pair in cookie_header.split(';') {
            let Some((name, value)) = pair.trim().split_once('=') else { continue };
            if name.is_empty() || name.contains(['\t', '\n']) || value.contains(['\t', '\n']) {
                continue;
            }
            body.push_str(&format!("{domain}\tTRUE\t/\t{secure}\t{expires}\t{name}\t{value}\n"));
        }
        let dir = {
            #[cfg(unix)]
            {
                crate::ipc::default_socket_path()
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(std::env::temp_dir)
            }
            #[cfg(not(unix))]
            {
                dirs::data_local_dir()
                    .map(|d| d.join("linuxdm").join("tmp"))
                    .unwrap_or_else(std::env::temp_dir)
            }
        };
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!(
            "cookies-{}-{}.txt",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        opts.mode(0o600);
        let mut f = opts.open(&path)?;
        f.write_all(body.as_bytes())?;
        Ok(Self(path))
    }
}

impl Drop for CookieFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Run `yt-dlp -J` for a page without consulting any cache.
pub async fn run_ytdlp(
    settings: &AppSettings,
    page_url: &str,
    secrets: Option<&DownloadSecrets>,
) -> Result<(YtInfo, Vec<YtFormat>)> {
    run_ytdlp_uncached(settings, page_url, secrets).await
}

async fn run_ytdlp_uncached(
    settings: &AppSettings,
    page_url: &str,
    secrets: Option<&DownloadSecrets>,
) -> Result<(YtInfo, Vec<YtFormat>)> {
    let bin = find_ytdlp().ok_or_else(|| {
        LinuxDmError::Unsupported(
            "Downloading from this site needs yt-dlp. Install it (e.g. `pipx install yt-dlp` or your package manager), then try again".into(),
        )
    })?;
    let parsed = Url::parse(page_url).map_err(|e| LinuxDmError::InvalidUrl(e.to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(LinuxDmError::InvalidUrl("Only http(s) pages are supported".into()));
    }

    let cookie_file = secrets
        .and_then(|s| s.cookies.as_deref())
        .filter(|c| !c.trim().is_empty())
        .map(|c| CookieFile::create(page_url, c))
        .transpose()?;

    let js_runtime = find_js_runtime();
    let fast_youtube = is_youtube_url(page_url);
    let run_once = |with_js: bool, skip_yt_manifests: bool| {
        let mut cmd = tokio::process::Command::new(&bin);
        cmd.args(["-J", "--no-playlist", "--no-progress"]);
        if with_js {
            if let Some((rt_name, ref rt_path)) = js_runtime {
                cmd.arg("--js-runtimes")
                    .arg(format!("{rt_name}:{}", rt_path.display()));
            }
        }
        if skip_yt_manifests {
            // Skip redundant HLS/DASH playlist fetches and translated subtitles on YouTube:
            // direct HTTPS adaptive formats already cover 144p..2160p60 and save ~1.8-2.0s.
            cmd.args(["--extractor-args", "youtube:skip=hls,dash,translated_subs"]);
        }
        if let Some(cf) = &cookie_file {
            cmd.arg("--cookies").arg(&cf.0);
        }
        // Proxy through the environment so credentials stay off the command line.
        match settings.proxy.mode {
            ProxyMode::System => {}
            ProxyMode::None => {
                cmd.args(["--proxy", ""]);
            }
            ProxyMode::Manual => {
                if let Some(p) = settings.proxy.url.as_deref().filter(|p| !p.trim().is_empty()) {
                    if let Ok(mut proxy) = Url::parse(p.trim()) {
                        if let (Some(u), Some(pw)) = (&settings.proxy.username, &settings.proxy.password) {
                            if !u.is_empty() {
                                let _ = proxy.set_username(u);
                                let _ = proxy.set_password(Some(pw));
                            }
                        }
                        for var in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
                            cmd.env(var, proxy.as_str());
                        }
                    }
                }
            }
        }
        cmd.arg("--").arg(page_url);
        #[cfg(windows)]
        {
            cmd.creation_flags(0x0800_0000);
        }
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        cmd
    };

    // Validate manual proxy URL up front so invalid proxy config surfaces cleanly.
    if matches!(settings.proxy.mode, ProxyMode::Manual) {
        if let Some(p) = settings.proxy.url.as_deref().filter(|p| !p.trim().is_empty()) {
            let _ = Url::parse(p.trim())
                .map_err(|e| LinuxDmError::InvalidUrl(format!("Invalid proxy URL: {e}")))?;
        }
    }

    let mut use_js = true;
    let mut used_fast_yt = fast_youtube;
    debug!(
        host = parsed.host_str().unwrap_or(""),
        js_runtime = ?js_runtime.as_ref().map(|(n, _)| *n),
        fast_youtube,
        "Running yt-dlp extraction"
    );
    let mut output = tokio::time::timeout(EXTRACT_TIMEOUT, run_once(use_js, used_fast_yt).output())
        .await
        .map_err(|_| LinuxDmError::Unsupported("yt-dlp took too long to read the page".into()))??;

    // Fallback for older distro yt-dlp releases that don't support `--js-runtimes`.
    if !output.status.success() && js_runtime.is_some() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("no such option: --js-runtimes") {
            debug!("Retrying yt-dlp without --js-runtimes for legacy version");
            use_js = false;
            output = tokio::time::timeout(EXTRACT_TIMEOUT, run_once(use_js, used_fast_yt).output())
                .await
                .map_err(|_| LinuxDmError::Unsupported("yt-dlp took too long to read the page".into()))??;
        }
    }

    // If fast YouTube skip flags failed (e.g. HLS-only stream or live edge case), retry with full defaults.
    if !output.status.success() && used_fast_yt {
        debug!("Retrying YouTube yt-dlp extraction without skip=hls,dash extractor args");
        used_fast_yt = false;
        output = tokio::time::timeout(EXTRACT_TIMEOUT, run_once(use_js, false).output())
            .await
            .map_err(|_| LinuxDmError::Unsupported("yt-dlp took too long to read the page".into()))??;
    }

    if !output.status.success() {
        drop(cookie_file);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr
            .lines()
            .rev()
            .find(|l| l.starts_with("ERROR:"))
            .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
            .unwrap_or("yt-dlp failed")
            .trim_start_matches("ERROR:")
            .trim()
            .to_string();
        warn!(error = %msg, "yt-dlp extraction failed");
        return Err(LinuxDmError::Unsupported(format!("yt-dlp: {msg}")));
    }

    let parsed_result = parse_ytdlp_json(&output.stdout)?;
    if used_fast_yt {
        let (ref info, ref formats) = parsed_result;
        let is_live =
            info.is_live.unwrap_or(false) || info.live_status.as_deref() == Some("is_live");
        let all_drm = !formats.is_empty() && formats.iter().all(|f| f.is_drm());
        let has_usable = formats.iter().any(|f| f.is_supported() && !f.is_drm());
        if !is_live && !all_drm && !has_usable {
            debug!("Fast YouTube extraction returned no direct formats; retrying with full defaults");
            let retry_out = tokio::time::timeout(EXTRACT_TIMEOUT, run_once(use_js, false).output())
                .await
                .map_err(|_| {
                    LinuxDmError::Unsupported("yt-dlp took too long to read the page".into())
                })??;
            drop(cookie_file);
            if retry_out.status.success() {
                return parse_ytdlp_json(&retry_out.stdout);
            }
            return Ok(parsed_result);
        }
    }
    drop(cookie_file);
    Ok(parsed_result)
}

fn stream_info_from_ytdlp(info: &YtInfo, formats: &[YtFormat], page_url: &str) -> Result<StreamInfo> {
    let ffmpeg = find_ffmpeg().is_some();
    let variants = page_variants(formats, info.duration, ffmpeg);
    let all_drm = !formats.is_empty() && formats.iter().all(|f| f.is_drm());
    if variants.is_empty() && !all_drm {
        return Err(LinuxDmError::Unsupported(
            "No downloadable formats found on this page".into(),
        ));
    }
    Ok(StreamInfo {
        kind: StreamKind::Page,
        manifest_url: info.webpage_url.clone().unwrap_or_else(|| page_url.to_string()),
        title: info.title.clone(),
        duration_secs: info.duration,
        is_live: info.is_live.unwrap_or(false) || info.live_status.as_deref() == Some("is_live"),
        drm_protected: all_drm,
        ffmpeg_available: ffmpeg,
        variants,
    })
}

/// List the qualities of a page through yt-dlp.
pub async fn probe_page(
    settings: &AppSettings,
    page_url: &str,
    secrets: Option<&DownloadSecrets>,
) -> Result<StreamInfo> {
    let (info, formats) = run_ytdlp(settings, page_url, secrets).await?;
    stream_info_from_ytdlp(&info, &formats, page_url)
}

/// List the qualities of a page, consulting `cache` and using a direct fast HTML probe on
/// YouTube (while warming `yt-dlp` in the background) when `yt-dlp` is installed.
pub async fn probe_page_cached(
    client: Option<&Client>,
    settings: &AppSettings,
    page_url: &str,
    secrets: Option<&DownloadSecrets>,
    cache: Option<&Arc<ExtractionCache>>,
) -> Result<StreamInfo> {
    if find_ytdlp().is_none() {
        return Err(LinuxDmError::Unsupported(
            "Downloading from this site needs yt-dlp. Install it (e.g. `pipx install yt-dlp` or your package manager), then try again".into(),
        ));
    }

    if let Some(c) = cache {
        if let Some((info, formats)) = c.peek_cached(settings, page_url, secrets) {
            return stream_info_from_ytdlp(&info, &formats, page_url);
        }
    }

    // Fast path for YouTube: parse the watch page's embedded `ytInitialPlayerResponse` (~1s)
    // and warm `yt-dlp` in the background so download start is near-instant too.
    if std::env::var_os("LINUXDM_YTDLP").is_none() {
        if let (Some(http), Some(video_id)) = (client, youtube_video_id(page_url)) {
            if let Some(fast_info) = probe_youtube_fast(http, page_url, &video_id, secrets).await {
                if !fast_info.is_live && !fast_info.drm_protected {
                    if let Some(c) = cache {
                        c.warm_in_background(
                            settings.clone(),
                            page_url.to_string(),
                            secrets.cloned(),
                        );
                    }
                }
                return Ok(fast_info);
            }
        }
    }

    let (info, formats) = match cache {
        Some(c) => c.get_or_extract(settings, page_url, secrets).await?,
        None => run_ytdlp(settings, page_url, secrets).await?,
    };
    stream_info_from_ytdlp(&info, &formats, page_url)
}

/// List qualities for any URL: HLS/DASH manifests directly, other pages through yt-dlp
/// (when installed), falling back to manifest sniffing.
pub async fn probe_media(
    client: &Client,
    settings: &AppSettings,
    url: &str,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
) -> Result<StreamInfo> {
    probe_media_cached(client, settings, url, None, referrer, secrets, None).await
}

pub async fn probe_media_with_hint(
    client: &Client,
    settings: &AppSettings,
    url: &str,
    kind_hint: Option<StreamKind>,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
) -> Result<StreamInfo> {
    probe_media_cached(client, settings, url, kind_hint, referrer, secrets, None).await
}

pub async fn probe_media_cached(
    client: &Client,
    settings: &AppSettings,
    url: &str,
    kind_hint: Option<StreamKind>,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
    cache: Option<&Arc<ExtractionCache>>,
) -> Result<StreamInfo> {
    if matches!(kind_hint, Some(StreamKind::Hls | StreamKind::Dash))
        || detect_stream_kind(url, None).is_some()
    {
        return probe_stream(client, url, referrer, secrets).await;
    }
    if find_ytdlp().is_none() {
        return probe_stream(client, url, referrer, secrets).await.map_err(|_| {
            LinuxDmError::Unsupported(
                "LinuxDM can't read a video from this page by itself. Install yt-dlp to download videos from sites like this".into(),
            )
        });
    }
    match probe_page_cached(Some(client), settings, url, secrets, cache).await {
        Ok(info) => Ok(info),
        Err(page_err) => match probe_stream(client, url, referrer, secrets).await {
            Ok(info) => Ok(info),
            Err(_) => Err(page_err),
        },
    }
}

// =====================================================================================
// Download tracks
// =====================================================================================

/// `name=value; Domain=..; Path=..` lists -> a Cookie header value.
fn cookie_header_from_ytdlp(raw: &str) -> Option<String> {
    const ATTRS: [&str; 8] = ["domain", "path", "expires", "max-age", "secure", "httponly", "samesite", "comment"];
    let pairs: Vec<String> = raw
        .split(';')
        .filter_map(|p| {
            let (k, v) = p.trim().split_once('=')?;
            (!ATTRS.contains(&k.trim().to_ascii_lowercase().as_str())).then(|| format!("{}={}", k.trim(), v.trim()))
        })
        .collect();
    (!pairs.is_empty()).then(|| pairs.join("; "))
}

async fn format_track(client: &Client, f: &YtFormat, name: &'static str) -> Result<Track> {
    let mut headers = f.http_headers.clone();
    if let Some(c) = f.cookies.as_deref().and_then(cookie_header_from_ytdlp) {
        headers.insert("Cookie".into(), c);
    }
    let fetch_secrets = DownloadSecrets { headers: headers.clone(), ..Default::default() };

    let chunks = match f.protocol() {
        "m3u8" | "m3u8_native" => {
            let url = f.url.as_deref().unwrap_or_default();
            let mut req = client.get(url);
            for (k, v) in &headers {
                req = req.header(k.as_str(), v.as_str());
            }
            let resp = req.send().await?.error_for_status()?;
            let final_url = resp.url().to_string();
            let text = resp.text().await?;
            if is_hls_master(&text) {
                return Err(LinuxDmError::Unsupported("Unexpected HLS master playlist for a single format".into()));
            }
            let pl = parse_hls_media(&text, &final_url)?;
            if pl.drm {
                return Err(LinuxDmError::Unsupported("This format is DRM-protected".into()));
            }
            pl.chunks
        }
        "http_dash_segments" | "http_dash_segments_generator" => {
            let base = f.fragment_base_url.as_deref().or(f.url.as_deref());
            f.fragments
                .iter()
                .flatten()
                .map(|frag| {
                    let url = match (&frag.url, &frag.path, base) {
                        (Some(u), _, _) => u.clone(),
                        (None, Some(p), Some(b)) => Url::parse(b)
                            .and_then(|b| b.join(p))
                            .map(|u| u.to_string())
                            .map_err(|e| LinuxDmError::InvalidUrl(e.to_string()))?,
                        _ => return Err(LinuxDmError::Unsupported("Fragment without URL".into())),
                    };
                    Ok(Chunk { url, range: None, key: None, is_init: false })
                })
                .collect::<Result<Vec<_>>>()?
        }
        _ => {
            let url = f.url.clone().unwrap_or_default();
            // Probe for size and range support when yt-dlp doesn't know the size.
            let (size, ranges) = match f.filesize {
                Some(s) => (Some(s), true),
                None => match probe_url(client, &url, None, Some(&fetch_secrets)).await {
                    Ok(p) => (p.size, p.resumable),
                    Err(e) => {
                        warn!(error = %e, "Could not probe media format; downloading in one piece");
                        (None, false)
                    }
                },
            };
            let chunk = f
                .downloader_options
                .as_ref()
                .and_then(|o| o.http_chunk_size)
                .filter(|c| *c >= 256 * 1024)
                .unwrap_or(DEFAULT_CHUNK_BYTES);
            match size {
                Some(total) if ranges && total > 0 => (0..total.div_ceil(chunk))
                    .map(|i| {
                        let off = i * chunk;
                        Chunk { url: url.clone(), range: Some((off, chunk.min(total - off))), key: None, is_init: false }
                    })
                    .collect(),
                _ => vec![Chunk { url, range: None, key: None, is_init: false }],
            }
        }
    };
    let source = Some(TrackSource::new(&f.format_id, f.language.as_deref(), &chunks));
    Ok(Track { name, chunks, headers, source })
}

fn resolve_format_for_track<'a>(
    formats: &'a [YtFormat],
    id: &str,
    want_video: bool,
    want_audio: bool,
    fallback_label: Option<&str>,
    duration: Option<f64>,
    ffmpeg: bool,
) -> Result<&'a YtFormat> {
    // 1. Exact format_id match.
    if let Some(exact) = formats
        .iter()
        .find(|f| f.format_id == id && f.is_supported() && !f.is_drm())
    {
        return Ok(exact);
    }

    // 2. Base itag prefix match (e.g. YouTube itag "399" -> "399-sr" or "251" -> "251-drc").
    let base_id = id.split('-').next().unwrap_or(id);
    if let Some(prefix_match) = formats
        .iter()
        .filter(|f| {
            f.is_supported()
                && !f.is_drm()
                && f.format_id.split('-').next() == Some(base_id)
                && (!want_video || f.has_video())
                && (want_video || !want_audio || (f.has_audio() && !f.has_video()))
        })
        .max_by(|a, b| {
            let a_drc = a.format_id.ends_with("-drc");
            let b_drc = b.format_id.ends_with("-drc");
            b_drc
                .cmp(&a_drc)
                .then(a.bitrate().total_cmp(&b.bitrate()))
        })
    {
        return Ok(prefix_match);
    }

    // 3. Quality-label fallback (e.g. browser web client HDR itag -> yt-dlp same resolution/fps).
    if let Some(label) = fallback_label.filter(|l| !l.trim().is_empty()) {
        let variants = page_variants(formats, duration, ffmpeg);
        if let Some(v) = pick_variant(&variants, label) {
            let picked_id = if want_video {
                v.video_id.as_deref()
            } else {
                v.audio_id.as_deref()
            };
            if let Some(pid) = picked_id {
                if let Some(found) = formats
                    .iter()
                    .find(|f| f.format_id == pid && f.is_supported() && !f.is_drm())
                {
                    return Ok(found);
                }
            }
        }
    }

    // 4. For audio tracks, gracefully pick the highest-bitrate supported audio-only track.
    if want_audio && !want_video {
        if let Some(best_audio) = formats
            .iter()
            .filter(|f| f.is_supported() && !f.is_drm() && f.has_audio() && !f.has_video())
            .max_by(|a, b| a.bitrate().total_cmp(&b.bitrate()))
        {
            return Ok(best_audio);
        }
    }

    Err(LinuxDmError::Unsupported(format!(
        "Quality '{id}' is no longer offered by the site"
    )))
}

/// Re-extract the page (or reuse a fresh cached extraction) and build the chunk lists of the
/// selected formats. Fills in the best quality when the spec has none yet, and records the
/// formats actually used so a later resume asks for the same ones.
pub async fn resolve_page_tracks(
    client: &Client,
    settings: &AppSettings,
    page_url: &str,
    spec: &mut StreamSpec,
    secrets: Option<&DownloadSecrets>,
) -> Result<Vec<Track>> {
    resolve_page_tracks_cached(client, settings, page_url, spec, secrets, None).await
}

pub async fn resolve_page_tracks_cached(
    client: &Client,
    settings: &AppSettings,
    page_url: &str,
    spec: &mut StreamSpec,
    secrets: Option<&DownloadSecrets>,
    cache: Option<&Arc<ExtractionCache>>,
) -> Result<Vec<Track>> {
    let (info, formats) = match cache {
        Some(c) => c.get_or_extract(settings, page_url, secrets).await?,
        None => run_ytdlp(settings, page_url, secrets).await?,
    };
    if info.is_live.unwrap_or(false) || info.live_status.as_deref() == Some("is_live") {
        return Err(LinuxDmError::Unsupported(
            "Live streams cannot be downloaded yet; only finished videos are supported".into(),
        ));
    }
    let ffmpeg = find_ffmpeg().is_some();
    if spec.video_id.is_none() && spec.audio_id.is_none() {
        let best = page_variants(&formats, info.duration, ffmpeg)
            .into_iter()
            .next()
            .ok_or_else(|| LinuxDmError::Unsupported("No downloadable formats found on this page".into()))?;
        spec.video_id = best.video_id;
        spec.audio_id = best.audio_id;
        spec.label = Some(best.label);
    }
    let label = spec.label.clone();
    let label = label.as_deref();
    let mut tracks = Vec::new();
    let mut video_has_audio = false;
    if let Some(id) = spec.video_id.clone() {
        let vf = resolve_format_for_track(&formats, &id, true, false, label, info.duration, ffmpeg)?;
        video_has_audio = vf.has_audio();
        spec.video_id = Some(vf.format_id.clone());
        tracks.push(format_track(client, vf, "video").await?);
    }
    if let Some(id) = spec.audio_id.clone() {
        if !video_has_audio {
            let af =
                resolve_format_for_track(&formats, &id, false, true, label, info.duration, ffmpeg)?;
            spec.audio_id = Some(af.format_id.clone());
            tracks.push(format_track(client, af, "audio").await?);
        }
    }
    Ok(tracks)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "title": "Test", "duration": 100, "webpage_url": "https://video.example/watch?v=1",
      "formats": [
        {"format_id": "sb0", "protocol": "mhtml", "vcodec": "none", "acodec": "none", "url": "https://x/sb"},
        {"format_id": "140", "url": "https://cdn/a140", "protocol": "https", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 129, "tbr": 129, "filesize": 1000},
        {"format_id": "251", "url": "https://cdn/a251", "protocol": "https", "vcodec": "none", "acodec": "opus", "abr": 135, "tbr": 135, "filesize": 1100},
        {"format_id": "18", "url": "https://cdn/v18", "protocol": "https", "vcodec": "avc1.42001E", "acodec": "mp4a.40.2", "height": 360, "width": 640, "fps": 30, "tbr": 500},
        {"format_id": "137", "url": "https://cdn/v137", "protocol": "https", "vcodec": "avc1.640028", "acodec": "none", "height": 1080, "width": 1920, "fps": 30, "tbr": 4000, "filesize": 50000},
        {"format_id": "248", "url": "https://cdn/v248", "protocol": "https", "vcodec": "vp9", "acodec": "none", "height": 1080, "width": 1920, "fps": 30, "tbr": 2500, "filesize": 30000},
        {"format_id": "299", "url": "https://cdn/v299", "protocol": "https", "vcodec": "avc1.64002a", "acodec": "none", "height": 1080, "width": 1920, "fps": 60, "tbr": 6000, "filesize": 70000},
        {"format_id": "drm", "url": "https://cdn/drm", "protocol": "https", "vcodec": "avc1", "acodec": "none", "height": 2160, "has_drm": true}
      ]
    }"#;

    #[test]
    fn builds_quality_list_with_ffmpeg() {
        let (info, formats) = parse_ytdlp_json(SAMPLE.as_bytes()).unwrap();
        let v = page_variants(&formats, info.duration, true);
        let labels: Vec<_> = v.iter().map(|v| v.label.as_str()).collect();
        assert_eq!(labels, ["1080p60", "1080p", "360p", "Audio only"]);
        assert_eq!(v[1].video_id.as_deref(), Some("137"), "highest bitrate per resolution");
        assert_eq!(v[1].audio_id.as_deref(), Some("251"), "best audio paired");
        assert_eq!(v[1].estimated_size, Some(51_100));
        assert_eq!(v[2].audio_id, None, "muxed format needs no audio track");
        assert_eq!(v[3].audio_id.as_deref(), Some("251"));
    }

    #[test]
    fn without_ffmpeg_only_files_with_sound() {
        let (info, formats) = parse_ytdlp_json(SAMPLE.as_bytes()).unwrap();
        let v = page_variants(&formats, info.duration, false);
        let labels: Vec<_> = v.iter().map(|v| v.label.as_str()).collect();
        assert_eq!(labels, ["360p", "Audio only"]);
    }

    #[test]
    fn single_format_and_playlist_results() {
        let (_, f) = parse_ytdlp_json(br#"{"title":"x","url":"https://cdn/x.mp4","ext":"mp4","protocol":"https"}"#).unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].format_id, "0");
        assert!(parse_ytdlp_json(br#"{"_type":"playlist","entries":[]}"#).is_err());
    }

    #[test]
    fn ytdlp_cookie_strings() {
        assert_eq!(
            cookie_header_from_ytdlp("a=1; Domain=.x.com; Path=/; Secure; b=2; Expires=123").as_deref(),
            Some("a=1; b=2")
        );
    }

    #[test]
    fn parses_sha256sums_lines() {
        let valid_hash = "a".repeat(64);
        let other_hash = "b".repeat(64);
        let sums = format!(
            "\n{other_hash}  yt-dlp_macos\n{valid_hash} *yt-dlp_linux\nshort_hash yt-dlp_linux_aarch64\n"
        );
        assert_eq!(parse_sha256sums(&sums, "yt-dlp_linux").as_deref(), Some(valid_hash.as_str()));
        assert_eq!(parse_sha256sums(&sums, "yt-dlp_macos").as_deref(), Some(other_hash.as_str()));
        assert_eq!(parse_sha256sums(&sums, "yt-dlp_linux_aarch64"), None);
        assert_eq!(parse_sha256sums(&sums, "missing"), None);
    }

    #[test]
    fn semver_dir_ordering_prefers_newest_node() {
        assert!(parse_semver_dir("v22.16.0") > parse_semver_dir("v20.9.1"));
        assert!(parse_semver_dir("v22.16.0") > parse_semver_dir("v18.20.4"));
        assert!(parse_semver_dir("v22.16.0") > parse_semver_dir("v22.4.9"));
    }

    #[test]
    fn youtube_cookie_fingerprint_ignores_rotating_cookies_only() {
        let fp = |url: &str, cookies: &str| {
            let secrets = DownloadSecrets { cookies: Some(cookies.into()), ..Default::default() };
            cookies_fingerprint(url, Some(&secrets))
        };
        let yt = "https://www.youtube.com/watch?v=YE7VzlLtp-4";
        let base = fp(yt, "SID=alice; SIDCC=1; __Secure-1PSIDTS=a; LOGIN_INFO=x");
        // Rotated values and a different cookie order are still the same session.
        assert_eq!(base, fp(yt, "LOGIN_INFO=x; __Secure-1PSIDTS=b; SIDCC=2; SID=alice; YSC=n"));
        // Another account, and being signed out, are not.
        assert_ne!(base, fp(yt, "SID=bob; SIDCC=1; __Secure-1PSIDTS=a; LOGIN_INFO=x"));
        assert_ne!(base, fp(yt, "SIDCC=1"));
        assert_eq!(fp(yt, "SIDCC=1"), cookies_fingerprint(yt, None));
        // Other sites: any cookie may matter.
        let other = "https://video.example/watch";
        assert_ne!(fp(other, "SID=alice; SIDCC=1"), fp(other, "SID=alice; SIDCC=2"));
    }

    #[test]
    fn extracts_youtube_video_ids() {
        assert_eq!(
            youtube_video_id("https://www.youtube.com/watch?v=YE7VzlLtp-4&t=12s").as_deref(),
            Some("YE7VzlLtp-4")
        );
        assert_eq!(
            youtube_video_id("https://youtu.be/LXb3EKWsInQ?si=abc").as_deref(),
            Some("LXb3EKWsInQ")
        );
        assert_eq!(
            youtube_video_id("https://m.youtube.com/shorts/abcDEF_1234").as_deref(),
            Some("abcDEF_1234")
        );
        assert_eq!(
            youtube_video_id("https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(youtube_video_id("https://www.youtube.com/playlist?list=PL123"), None);
        assert_eq!(youtube_video_id("https://example.com/watch?v=YE7VzlLtp-4"), None);
    }

    #[test]
    fn parses_youtube_initial_player_response_html() {
        let html = r#"<html><script>var ytInitialPlayerResponse = {"playabilityStatus":{"status":"OK"},"videoDetails":{"title":"Sample {Braces} \"Quoted\"","lengthSeconds":"120","isLive":false},"streamingData":{"adaptiveFormats":[{"itag":248,"mimeType":"video/webm; codecs=\"vp9\"","width":1920,"height":1080,"fps":30,"bitrate":3000000,"averageBitrate":2800000,"contentLength":"42000000"},{"itag":399,"mimeType":"video/mp4; codecs=\"av01.0.08M.08\"","width":1920,"height":1080,"fps":60,"bitrate":4500000,"contentLength":"60000000"},{"itag":251,"mimeType":"audio/webm; codecs=\"opus\"","bitrate":140000,"contentLength":"2100000","audioTrack":{"displayName":"English","audioIsDefault":true}},{"itag":251,"mimeType":"audio/webm; codecs=\"opus\"","bitrate":160000,"contentLength":"2200000","audioTrack":{"displayName":"Spanish (dubbed)","audioIsDefault":false}}]}};var other=1;</script></html>"#;
        let json = extract_assigned_json(html, "ytInitialPlayerResponse").unwrap();
        let info = parse_youtube_player_response(
            json,
            "https://www.youtube.com/watch?v=YE7VzlLtp-4#t=5",
            true,
        )
        .unwrap();
        assert_eq!(info.title.as_deref(), Some("Sample {Braces} \"Quoted\""));
        assert_eq!(info.duration_secs, Some(120.0));
        assert!(!info.is_live && !info.drm_protected);
        assert_eq!(info.manifest_url, "https://www.youtube.com/watch?v=YE7VzlLtp-4");
        let labels: Vec<_> = info.variants.iter().map(|v| v.label.as_str()).collect();
        assert_eq!(labels, ["1080p60", "1080p", "Audio only"]);
        assert_eq!(info.variants[0].video_id.as_deref(), Some("399"));
        assert_eq!(info.variants[0].audio_id.as_deref(), Some("251"));
        assert_eq!(info.variants[0].audio_label.as_deref(), Some("English"));
        assert_eq!(info.variants[0].estimated_size, Some(62_100_000));
    }

    #[test]
    fn resolves_formats_with_prefix_and_label_fallbacks() {
        let formats = vec![
            YtFormat {
                format_id: "399-sr".into(),
                url: Some("https://cdn/399".into()),
                protocol: Some("https".into()),
                vcodec: Some("av01".into()),
                acodec: Some("none".into()),
                height: Some(1080),
                width: Some(1920),
                fps: Some(60.0),
                tbr: Some(4500.0),
                ..Default::default()
            },
            YtFormat {
                format_id: "251-drc".into(),
                url: Some("https://cdn/251drc".into()),
                protocol: Some("https".into()),
                vcodec: Some("none".into()),
                acodec: Some("opus".into()),
                tbr: Some(140.0),
                ..Default::default()
            },
            YtFormat {
                format_id: "251-1".into(),
                url: Some("https://cdn/251".into()),
                protocol: Some("https".into()),
                vcodec: Some("none".into()),
                acodec: Some("opus".into()),
                tbr: Some(135.0),
                ..Default::default()
            },
        ];
        // Base-itag prefix match maps "399" -> "399-sr"
        let vf = resolve_format_for_track(&formats, "399", true, false, Some("1080p60"), Some(100.0), true).unwrap();
        assert_eq!(vf.format_id, "399-sr");
        // Prefers non-drc audio variant "251-1" over "251-drc"
        let af = resolve_format_for_track(&formats, "251", false, true, Some("1080p60"), Some(100.0), true).unwrap();
        assert_eq!(af.format_id, "251-1");
        // Label fallback maps an unavailable HDR itag "335" to the matching 1080p60 format
        let vf2 = resolve_format_for_track(&formats, "335", true, false, Some("1080p60"), Some(100.0), true).unwrap();
        assert_eq!(vf2.format_id, "399-sr");
    }
}
