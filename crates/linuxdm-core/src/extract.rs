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
    AppSettings, DownloadSecrets, ProxyMode, StreamInfo, StreamKind, StreamSpec, StreamVariant,
};
use crate::probe::{build_http_client, probe_url};
use crate::stream::{detect_stream_kind, find_ffmpeg, is_hls_master, parse_hls_media, probe_stream, Chunk, Track};
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use tracing::{debug, info, warn};
use url::Url;

/// Chunk size for direct files when yt-dlp doesn't suggest one. Large single requests to
/// some CDNs (YouTube's included) get throttled; ~10 MiB requests are served at full speed.
const DEFAULT_CHUNK_BYTES: u64 = 10 * 1024 * 1024;
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(120);
const YTDLP_VERSION_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_YTDLP_BINARY_BYTES: u64 = 128 * 1024 * 1024;
const YTDLP_RELEASES_LATEST_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest";
const YTDLP_LATEST_DOWNLOAD_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";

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

/// Path where LinuxDM stores its self-managed standalone `yt-dlp` binary.
pub fn managed_ytdlp_path() -> PathBuf {
    managed_bin_dir().join(format!("yt-dlp{}", std::env::consts::EXE_SUFFIX))
}

/// Release asset name on GitHub for the current OS & CPU architecture.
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

fn find_in_path(name: &str) -> Option<PathBuf> {
    let bin_name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(&bin_name))
        .find(|p| p.is_file())
}

/// Locate yt-dlp: `$LINUXDM_YTDLP`, else LinuxDM's managed binary, else `PATH`, else common user paths.
pub fn find_ytdlp() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LINUXDM_YTDLP").map(PathBuf::from) {
        return p.is_file().then_some(p);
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
    let managed = path.as_ref().is_some_and(|p| *p == managed_ytdlp_path());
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

/// Download (or update) LinuxDM's managed `yt-dlp` binary into `~/.local/share/linuxdm/bin/yt-dlp`.
pub async fn install_or_update_ytdlp(settings: &AppSettings) -> Result<YtdlpStatus> {
    let client = build_http_client(&settings.proxy)?;
    let base_url = resolve_ytdlp_release_base(&client).await;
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

/// Run `yt-dlp -J` for a page and return the parsed result.
pub async fn run_ytdlp(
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
    let run_once = |with_js: bool| {
        let mut cmd = tokio::process::Command::new(&bin);
        cmd.args(["-J", "--no-playlist", "--no-progress"]);
        if with_js {
            if let Some((rt_name, ref rt_path)) = js_runtime {
                cmd.arg("--js-runtimes")
                    .arg(format!("{rt_name}:{}", rt_path.display()));
            }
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

    debug!(host = parsed.host_str().unwrap_or(""), js_runtime = ?js_runtime.as_ref().map(|(n, _)| *n), "Running yt-dlp extraction");
    let mut output = tokio::time::timeout(EXTRACT_TIMEOUT, run_once(true).output())
        .await
        .map_err(|_| LinuxDmError::Unsupported("yt-dlp took too long to read the page".into()))??;

    // Fallback for older distro yt-dlp releases that don't support `--js-runtimes`.
    if !output.status.success() && js_runtime.is_some() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("no such option: --js-runtimes") {
            debug!("Retrying yt-dlp without --js-runtimes for legacy version");
            output = tokio::time::timeout(EXTRACT_TIMEOUT, run_once(false).output())
                .await
                .map_err(|_| LinuxDmError::Unsupported("yt-dlp took too long to read the page".into()))??;
        }
    }
    drop(cookie_file);

    if !output.status.success() {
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
    parse_ytdlp_json(&output.stdout)
}

/// List the qualities of a page through yt-dlp.
pub async fn probe_page(
    settings: &AppSettings,
    page_url: &str,
    secrets: Option<&DownloadSecrets>,
) -> Result<StreamInfo> {
    let (info, formats) = run_ytdlp(settings, page_url, secrets).await?;
    let ffmpeg = find_ffmpeg().is_some();
    let variants = page_variants(&formats, info.duration, ffmpeg);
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

/// List qualities for any URL: HLS/DASH manifests directly, other pages through yt-dlp
/// (when installed), falling back to manifest sniffing.
pub async fn probe_media(
    client: &Client,
    settings: &AppSettings,
    url: &str,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
) -> Result<StreamInfo> {
    probe_media_with_hint(client, settings, url, None, referrer, secrets).await
}

pub async fn probe_media_with_hint(
    client: &Client,
    settings: &AppSettings,
    url: &str,
    kind_hint: Option<StreamKind>,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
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
    match probe_page(settings, url, secrets).await {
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
    Ok(Track { name, chunks, headers })
}

/// Re-extract the page and build the chunk lists of the selected formats.
/// Fills in the best quality when the spec has none yet.
pub async fn resolve_page_tracks(
    client: &Client,
    settings: &AppSettings,
    page_url: &str,
    spec: &mut StreamSpec,
    secrets: Option<&DownloadSecrets>,
) -> Result<Vec<Track>> {
    let (info, formats) = run_ytdlp(settings, page_url, secrets).await?;
    if info.is_live.unwrap_or(false) || info.live_status.as_deref() == Some("is_live") {
        return Err(LinuxDmError::Unsupported(
            "Live streams cannot be downloaded yet; only finished videos are supported".into(),
        ));
    }
    if spec.video_id.is_none() && spec.audio_id.is_none() {
        let best = page_variants(&formats, info.duration, find_ffmpeg().is_some())
            .into_iter()
            .next()
            .ok_or_else(|| LinuxDmError::Unsupported("No downloadable formats found on this page".into()))?;
        spec.video_id = best.video_id;
        spec.audio_id = best.audio_id;
        spec.label = Some(best.label);
    }
    let find = |id: &str| {
        formats.iter().find(|f| f.format_id == id).ok_or_else(|| {
            LinuxDmError::Unsupported(format!("Quality '{id}' is no longer offered by the site"))
        })
    };
    let mut tracks = Vec::new();
    if let Some(id) = spec.video_id.clone() {
        tracks.push(format_track(client, find(&id)?, "video").await?);
    }
    if let Some(id) = spec.audio_id.clone() {
        tracks.push(format_track(client, find(&id)?, "audio").await?);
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
}
