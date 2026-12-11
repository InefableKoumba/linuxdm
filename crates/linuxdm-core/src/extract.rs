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
use crate::probe::probe_url;
use crate::stream::{detect_stream_kind, find_ffmpeg, is_hls_master, parse_hls_media, probe_stream, Chunk, Track};
use reqwest::Client;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::Duration;
use tracing::{debug, warn};
use url::Url;

/// Chunk size for direct files when yt-dlp doesn't suggest one. Large single requests to
/// some CDNs (YouTube's included) get throttled; ~10 MiB requests are served at full speed.
const DEFAULT_CHUNK_BYTES: u64 = 10 * 1024 * 1024;
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(120);

/// Locate yt-dlp: `$LINUXDM_YTDLP`, else `yt-dlp` on `PATH`.
pub fn find_ytdlp() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LINUXDM_YTDLP").map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join("yt-dlp"))
        .find(|p| p.is_file())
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
        let dir = crate::ipc::default_socket_path()
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!(
            "cookies-{}-{}.txt",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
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

    let mut cmd = tokio::process::Command::new(&bin);
    cmd.args(["-J", "--no-playlist", "--no-progress"]);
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
                let mut proxy = Url::parse(p.trim()).map_err(|e| LinuxDmError::InvalidUrl(format!("Invalid proxy URL: {e}")))?;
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
    cmd.arg("--").arg(page_url);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    debug!(host = parsed.host_str().unwrap_or(""), "Running yt-dlp extraction");
    let output = tokio::time::timeout(EXTRACT_TIMEOUT, cmd.output())
        .await
        .map_err(|_| LinuxDmError::Unsupported("yt-dlp took too long to read the page".into()))??;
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
    if detect_stream_kind(url, None).is_some() {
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
}
