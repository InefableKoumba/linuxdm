//! HLS / DASH stream downloads (ENG-16).
//!
//! A stream download fetches a manifest (`.m3u8` or `.mpd`), lets the user choose one of the
//! qualities it offers, downloads that rendition's media chunks over several connections, and
//! joins them into one file. Separate audio and video tracks are merged with `ffmpeg`
//! (an optional dependency); single-track streams are joined without it.
//!
//! Resume works per chunk: each finished chunk is renamed into a hidden work directory next to
//! the destination, and a resumed download skips chunks that are already there.
//!
//! Clear-key AES-128 HLS encryption is supported, because the key is served openly to any
//! player. DRM-protected streams (FairPlay, Widevine, PlayReady, CENC) are refused.

use crate::engine::{
    backoff_duration, check_control, control_error, is_retryable_status, sleep_interruptible,
    wait_for_stop, RunDownloadContext,
};
use crate::error::{LinuxDmError, Result};
use crate::filename::{resolve_filename_conflict, safe_destination_path, sanitize_filename};
use crate::models::{
    Download, DownloadSecrets, DownloadStatus, ProgressSnapshot, StreamInfo, StreamKind,
    StreamSpec, StreamVariant,
};
use crate::probe::apply_request_context;
use chrono::Utc;
use futures_util::StreamExt;
use reqwest::header::{CONTENT_TYPE, RANGE};
use reqwest::Client;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tracing::{info, warn};
use url::Url;

/// Upper bound on parallel chunk connections for one stream.
const MAX_STREAM_CONNECTIONS: u32 = 16;
/// Manifests larger than this are rejected (a 10-hour 1-second-segment playlist is ~3 MB).
const MAX_MANIFEST_BYTES: usize = 32 * 1024 * 1024;

// =====================================================================================
// Detection
// =====================================================================================

/// Guess whether a URL / MIME type points at a streaming manifest.
pub fn detect_stream_kind(url: &str, mime: Option<&str>) -> Option<StreamKind> {
    if let Some(m) = mime {
        let m = m.to_ascii_lowercase();
        if m.contains("mpegurl") {
            return Some(StreamKind::Hls);
        }
        if m.contains("dash+xml") {
            return Some(StreamKind::Dash);
        }
    }
    let path = Url::parse(url)
        .map(|u| u.path().to_ascii_lowercase())
        .unwrap_or_else(|_| url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase());
    if path.ends_with(".m3u8") || path.ends_with(".m3u") {
        Some(StreamKind::Hls)
    } else if path.ends_with(".mpd") {
        Some(StreamKind::Dash)
    } else {
        None
    }
}

fn detect_kind_from_body(body: &str) -> Option<StreamKind> {
    let head = body.trim_start_matches('\u{feff}').trim_start();
    if head.starts_with("#EXTM3U") {
        Some(StreamKind::Hls)
    } else if head.starts_with('<') && body.contains("<MPD") {
        Some(StreamKind::Dash)
    } else {
        None
    }
}

/// Locate the `ffmpeg` binary (`$LINUXDM_FFMPEG`, managed bin dir, app sibling, `PATH`, or common Windows paths).
pub fn find_ffmpeg() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LINUXDM_FFMPEG").map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    let bin_name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    let managed = crate::extract::managed_bin_dir().join(&bin_name);
    if managed.is_file() {
        return Some(managed);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(sibling) = exe.parent().map(|d| d.join(&bin_name)) {
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        if let Some(found) = std::env::split_paths(&path)
            .map(|dir| dir.join(&bin_name))
            .find(|p| p.is_file())
        {
            return Some(found);
        }
    }
    #[cfg(windows)]
    {
        if let Some(local) = dirs::data_local_dir() {
            let winget = local.join("Microsoft").join("WinGet").join("Links").join(&bin_name);
            if winget.is_file() {
                return Some(winget);
            }
        }
        if let Some(home) = dirs::home_dir() {
            let scoop = home.join("scoop").join("shims").join(&bin_name);
            if scoop.is_file() {
                return Some(scoop);
            }
        }
        for sys in [r"C:\ProgramData\chocolatey\bin\ffmpeg.exe", r"C:\ffmpeg\bin\ffmpeg.exe"] {
            let p = PathBuf::from(sys);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

// =====================================================================================
// Shared helpers
// =====================================================================================

fn resolve_url(base: &str, reference: &str) -> Result<String> {
    let base = Url::parse(base).map_err(|e| LinuxDmError::InvalidUrl(format!("{base}: {e}")))?;
    let joined = base
        .join(reference.trim())
        .map_err(|e| LinuxDmError::InvalidUrl(format!("{reference}: {e}")))?;
    if !matches!(joined.scheme(), "http" | "https") {
        return Err(LinuxDmError::InvalidUrl(format!(
            "Unsupported URL scheme in manifest: {}",
            joined.scheme()
        )));
    }
    Ok(joined.to_string())
}

async fn fetch_text(
    client: &Client,
    url: &str,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
) -> Result<(String, Option<String>, String)> {
    let resp = apply_request_context(client.get(url), referrer, secrets)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(LinuxDmError::HttpStatus {
            status: status.as_u16(),
            message: format!(
                "{} while fetching stream manifest",
                status.canonical_reason().unwrap_or("HTTP error")
            ),
        });
    }
    let final_url = resp.url().to_string();
    let mime = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let bytes = resp.bytes().await?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(LinuxDmError::Unsupported("Stream manifest is too large".into()));
    }
    Ok((final_url, mime, String::from_utf8_lossy(&bytes).into_owned()))
}

/// One piece of media to fetch: a whole URL or a byte range of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    pub url: String,
    /// `(offset, length)`
    pub range: Option<(u64, u64)>,
    pub key: Option<ChunkKey>,
    pub is_init: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChunkKey {
    pub key_url: String,
    pub iv: [u8; 16],
}

/// The chunks of one media track, in playback order.
#[derive(Debug, Clone)]
pub struct Track {
    pub name: &'static str,
    pub chunks: Vec<Chunk>,
    /// Extra request headers for this track's chunks (from yt-dlp's `http_headers`).
    pub headers: HashMap<String, String>,
    /// Which yt-dlp format the chunks belong to. `None` for HLS/DASH manifests.
    pub source: Option<TrackSource>,
}

/// Identity of the media behind a page track. The format can change between extractions, and
/// chunks of different formats must never be joined into one file.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackSource {
    pub format_id: String,
    /// Format id, language and chunk layout; equal fingerprints mean interchangeable chunks.
    pub fingerprint: String,
}

impl TrackSource {
    pub fn new(format_id: &str, language: Option<&str>, chunks: &[Chunk]) -> Self {
        let chunk_len = chunks.first().and_then(|c| c.range).map_or(0, |(_, len)| len);
        let total = chunks.last().and_then(|c| c.range).map_or(0, |(off, len)| off + len);
        Self {
            format_id: format_id.to_string(),
            fingerprint: format!(
                "{format_id}\n{}\n{}\n{chunk_len}\n{total}\n",
                language.unwrap_or(""),
                chunks.len()
            ),
        }
    }
}

fn variant_label(height: Option<u32>, frame_rate: Option<f64>, bandwidth: Option<u64>) -> String {
    match (height, bandwidth) {
        (Some(h), _) => match frame_rate {
            Some(f) if f > 31.0 => format!("{h}p{}", f.round() as u32),
            _ => format!("{h}p"),
        },
        (None, Some(bw)) => format!("{} kbps", bw / 1000),
        (None, None) => "Original".to_string(),
    }
}

fn sort_variants(variants: &mut [StreamVariant]) {
    variants.sort_by(|a, b| {
        a.audio_only
            .cmp(&b.audio_only)
            .then(b.height.unwrap_or(0).cmp(&a.height.unwrap_or(0)))
            .then(b.bandwidth.unwrap_or(0).cmp(&a.bandwidth.unwrap_or(0)))
    });
}

fn estimate_size(bandwidth: Option<u64>, duration: Option<f64>) -> Option<u64> {
    match (bandwidth, duration) {
        (Some(bw), Some(d)) if d > 0.0 => Some((bw as f64 * d / 8.0) as u64),
        _ => None,
    }
}

// =====================================================================================
// HLS
// =====================================================================================

/// Parse an HLS attribute list (`KEY=VALUE,KEY="quoted, value"`).
pub fn parse_attributes(input: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut chars = input.chars().peekable();
    loop {
        while matches!(chars.peek(), Some(c) if *c == ',' || c.is_whitespace()) {
            chars.next();
        }
        let mut key = String::new();
        while let Some(&c) = chars.peek() {
            if c == '=' || c == ',' {
                break;
            }
            key.push(c);
            chars.next();
        }
        if key.is_empty() {
            break;
        }
        let mut value = String::new();
        if chars.peek() == Some(&'=') {
            chars.next();
            if chars.peek() == Some(&'"') {
                chars.next();
                for c in chars.by_ref() {
                    if c == '"' {
                        break;
                    }
                    value.push(c);
                }
            } else {
                while let Some(&c) = chars.peek() {
                    if c == ',' {
                        break;
                    }
                    value.push(c);
                    chars.next();
                }
            }
        }
        out.insert(key.trim().to_ascii_uppercase(), value.trim().to_string());
    }
    out
}

#[derive(Debug, Clone)]
pub struct HlsVariantStream {
    pub uri: String,
    pub bandwidth: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f64>,
    pub codecs: Option<String>,
    pub audio_group: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HlsRendition {
    pub media_type: String,
    pub group_id: String,
    pub name: Option<String>,
    pub language: Option<String>,
    pub default: bool,
    pub uri: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct HlsMaster {
    pub variants: Vec<HlsVariantStream>,
    pub renditions: Vec<HlsRendition>,
    pub drm: bool,
}

fn is_drm_key(attrs: &HashMap<String, String>) -> bool {
    let method = attrs.get("METHOD").map(|s| s.to_ascii_uppercase()).unwrap_or_default();
    let keyformat = attrs.get("KEYFORMAT").map(|s| s.to_ascii_lowercase());
    match method.as_str() {
        "NONE" | "" => false,
        "AES-128" => !matches!(keyformat.as_deref(), None | Some("identity")),
        _ => true, // SAMPLE-AES, SAMPLE-AES-CTR, ISO-23001-7 ...
    }
}

pub fn is_hls_master(text: &str) -> bool {
    text.contains("#EXT-X-STREAM-INF")
}

pub fn parse_hls_master(text: &str, base_url: &str) -> Result<HlsMaster> {
    let mut master = HlsMaster::default();
    let mut pending: Option<HashMap<String, String>> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending = Some(parse_attributes(rest));
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let a = parse_attributes(rest);
            master.renditions.push(HlsRendition {
                media_type: a.get("TYPE").cloned().unwrap_or_default().to_ascii_uppercase(),
                group_id: a.get("GROUP-ID").cloned().unwrap_or_default(),
                name: a.get("NAME").cloned(),
                language: a.get("LANGUAGE").cloned(),
                default: a.get("DEFAULT").is_some_and(|v| v.eq_ignore_ascii_case("YES")),
                uri: a.get("URI").map(|u| resolve_url(base_url, u)).transpose()?,
            });
        } else if let Some(rest) = line.strip_prefix("#EXT-X-SESSION-KEY:") {
            if is_drm_key(&parse_attributes(rest)) {
                master.drm = true;
            }
        } else if line.starts_with('#') {
            continue;
        } else if let Some(a) = pending.take() {
            let (width, height) = a
                .get("RESOLUTION")
                .and_then(|r| r.split_once(['x', 'X']))
                .map(|(w, h)| (w.trim().parse().ok(), h.trim().parse().ok()))
                .unwrap_or((None, None));
            let bandwidth = a
                .get("AVERAGE-BANDWIDTH")
                .or_else(|| a.get("BANDWIDTH"))
                .and_then(|v| v.parse().ok());
            master.variants.push(HlsVariantStream {
                uri: resolve_url(base_url, line)?,
                bandwidth,
                width,
                height,
                frame_rate: a.get("FRAME-RATE").and_then(|v| v.parse().ok()),
                codecs: a.get("CODECS").cloned(),
                audio_group: a.get("AUDIO").cloned(),
            });
        }
    }
    Ok(master)
}

#[derive(Debug, Clone, Default)]
pub struct HlsMediaPlaylist {
    pub chunks: Vec<Chunk>,
    pub ended: bool,
    pub duration_secs: f64,
    pub drm: bool,
}

fn parse_byterange(spec: &str, last_end: Option<u64>) -> Option<(u64, u64)> {
    let (len, off) = match spec.split_once('@') {
        Some((l, o)) => (l.trim().parse().ok()?, o.trim().parse().ok()?),
        None => (spec.trim().parse().ok()?, last_end.unwrap_or(0)),
    };
    Some((off, len))
}

fn parse_iv(hex_iv: &str) -> Option<[u8; 16]> {
    let s = hex_iv.trim();
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    let bytes = hex::decode(format!("{s:0>32}")).ok()?;
    bytes.try_into().ok()
}

fn sequence_iv(seq: u64) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[8..].copy_from_slice(&seq.to_be_bytes());
    iv
}

pub fn parse_hls_media(text: &str, base_url: &str) -> Result<HlsMediaPlaylist> {
    let mut pl = HlsMediaPlaylist::default();
    let mut media_sequence: u64 = 0;
    let mut seq_offset: u64 = 0;
    // (key url, explicit iv)
    let mut current_key: Option<(String, Option<[u8; 16]>)> = None;
    let mut current_map: Option<Chunk> = None;
    let mut emitted_map: Option<Chunk> = None;
    let mut pending_range: Option<String> = None;
    let mut pending_duration = 0.0f64;
    let mut last_range_end: HashMap<String, u64> = HashMap::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            media_sequence = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("#EXTINF:") {
            pending_duration = v.split(',').next().and_then(|d| d.trim().parse().ok()).unwrap_or(0.0);
        } else if let Some(v) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            pending_range = Some(v.trim().to_string());
        } else if line == "#EXT-X-ENDLIST" {
            pl.ended = true;
        } else if let Some(v) = line.strip_prefix("#EXT-X-PLAYLIST-TYPE:") {
            if v.trim().eq_ignore_ascii_case("VOD") {
                pl.ended = true;
            }
        } else if let Some(v) = line.strip_prefix("#EXT-X-KEY:") {
            let a = parse_attributes(v);
            if is_drm_key(&a) {
                pl.drm = true;
            }
            let method = a.get("METHOD").map(|s| s.to_ascii_uppercase()).unwrap_or_default();
            current_key = if method == "AES-128" {
                let uri = a.get("URI").ok_or_else(|| {
                    LinuxDmError::Unsupported("Encrypted HLS stream has no key URI".into())
                })?;
                Some((resolve_url(base_url, uri)?, a.get("IV").and_then(|iv| parse_iv(iv))))
            } else {
                None
            };
        } else if let Some(v) = line.strip_prefix("#EXT-X-MAP:") {
            let a = parse_attributes(v);
            let Some(uri) = a.get("URI") else { continue };
            let url = resolve_url(base_url, uri)?;
            let range = a.get("BYTERANGE").and_then(|r| parse_byterange(r, Some(0)));
            current_map = Some(Chunk {
                url,
                range,
                key: current_key.as_ref().map(|(k, iv)| ChunkKey {
                    key_url: k.clone(),
                    iv: iv.unwrap_or_else(|| sequence_iv(media_sequence + seq_offset)),
                }),
                is_init: true,
            });
        } else if line.starts_with('#') {
            continue;
        } else {
            let url = resolve_url(base_url, line)?;
            if current_map.is_some() && current_map != emitted_map {
                pl.chunks.push(current_map.clone().unwrap());
                emitted_map = current_map.clone();
            }
            let range = pending_range
                .take()
                .and_then(|r| parse_byterange(&r, last_range_end.get(&url).copied()));
            if let Some((off, len)) = range {
                last_range_end.insert(url.clone(), off + len);
            }
            let seq = media_sequence + seq_offset;
            pl.chunks.push(Chunk {
                url,
                range,
                key: current_key.as_ref().map(|(k, iv)| ChunkKey {
                    key_url: k.clone(),
                    iv: iv.unwrap_or_else(|| sequence_iv(seq)),
                }),
                is_init: false,
            });
            pl.duration_secs += pending_duration;
            pending_duration = 0.0;
            seq_offset += 1;
        }
    }
    Ok(pl)
}

fn hls_audio_for_group<'a>(master: &'a HlsMaster, group: &str) -> Option<(usize, &'a HlsRendition)> {
    let in_group: Vec<(usize, &HlsRendition)> = master
        .renditions
        .iter()
        .enumerate()
        .filter(|(_, r)| r.media_type == "AUDIO" && r.group_id == group)
        .collect();
    in_group
        .iter()
        .find(|(_, r)| r.default)
        .or_else(|| in_group.first())
        .copied()
}

fn rendition_label(r: &HlsRendition) -> Option<String> {
    r.name.clone().or_else(|| r.language.clone())
}

fn hls_variants(master: &HlsMaster, duration: Option<f64>) -> Vec<StreamVariant> {
    let mut seen = std::collections::HashSet::new();
    let mut variants = Vec::new();
    for (idx, v) in master.variants.iter().enumerate() {
        let audio = v
            .audio_group
            .as_deref()
            .and_then(|g| hls_audio_for_group(master, g));
        let audio_id = audio.and_then(|(i, r)| r.uri.as_ref().map(|_| format!("a{i}")));
        let audio_only = v.height.is_none()
            && v.codecs.as_deref().is_some_and(|c| {
                c.split(',').all(|c| {
                    let c = c.trim();
                    c.starts_with("mp4a") || c.starts_with("ac-3") || c.starts_with("ec-3") || c.starts_with("opus")
                })
            });
        // An audio-only variant stream is itself the audio track.
        let (video_id, audio_id) = if audio_only {
            (None, Some(format!("v{idx}")))
        } else {
            (Some(format!("v{idx}")), audio_id)
        };
        let key = (v.height, v.bandwidth, v.codecs.clone(), audio_id.clone(), audio_only);
        if !seen.insert(key) {
            continue;
        }
        variants.push(StreamVariant {
            label: if audio_only {
                "Audio only".into()
            } else {
                variant_label(v.height, v.frame_rate, v.bandwidth)
            },
            video_id,
            audio_id,
            width: v.width,
            height: v.height,
            bandwidth: v.bandwidth,
            frame_rate: v.frame_rate,
            codecs: v.codecs.clone(),
            audio_label: audio.and_then(|(_, r)| rendition_label(r)),
            audio_only,
            estimated_size: estimate_size(v.bandwidth, duration),
        });
    }
    // Offer a pure audio download when audio lives in its own rendition.
    let has_audio_only = variants.iter().any(|v| v.audio_only);
    if !has_audio_only {
        if let Some((i, r)) = master
            .renditions
            .iter()
            .enumerate()
            .find(|(_, r)| r.media_type == "AUDIO" && r.uri.is_some() && r.default)
            .or_else(|| {
                master
                    .renditions
                    .iter()
                    .enumerate()
                    .find(|(_, r)| r.media_type == "AUDIO" && r.uri.is_some())
            })
        {
            variants.push(StreamVariant {
                label: "Audio only".into(),
                video_id: None,
                audio_id: Some(format!("a{i}")),
                width: None,
                height: None,
                bandwidth: None,
                frame_rate: None,
                codecs: None,
                audio_label: rendition_label(r),
                audio_only: true,
                estimated_size: None,
            });
        }
    }
    sort_variants(&mut variants);
    variants
}

fn parse_track_index(id: &str, prefix: char) -> Option<usize> {
    id.strip_prefix(prefix)?.parse().ok()
}

// =====================================================================================
// DASH
// =====================================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashContent {
    Video,
    Audio,
    Other,
}

#[derive(Debug, Clone)]
pub struct DashRepresentation {
    pub id: String,
    pub content: DashContent,
    pub bandwidth: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f64>,
    pub codecs: Option<String>,
    pub language: Option<String>,
    pub chunks: Vec<Chunk>,
}

#[derive(Debug, Clone, Default)]
pub struct DashManifest {
    pub periods: Vec<Vec<DashRepresentation>>,
    pub is_live: bool,
    pub drm: bool,
    pub duration_secs: Option<f64>,
}

/// Parse an ISO-8601 duration such as `PT1H2M3.5S` or `P1DT2H` into seconds.
pub fn parse_iso_duration(s: &str) -> Option<f64> {
    let s = s.trim();
    let rest = s.strip_prefix('P')?;
    let (date, time) = rest.split_once('T').unwrap_or((rest, ""));
    let mut total = 0.0;
    let mut num = String::new();
    for c in date.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
        } else {
            let v: f64 = num.parse().ok()?;
            num.clear();
            total += match c {
                'Y' => v * 365.0 * 86400.0,
                'M' => v * 30.0 * 86400.0,
                'W' => v * 7.0 * 86400.0,
                'D' => v * 86400.0,
                _ => return None,
            };
        }
    }
    for c in time.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
        } else {
            let v: f64 = num.parse().ok()?;
            num.clear();
            total += match c {
                'H' => v * 3600.0,
                'M' => v * 60.0,
                'S' => v,
                _ => return None,
            };
        }
    }
    Some(total)
}

#[derive(Debug, Clone, Default)]
struct TemplateAttrs {
    media: Option<String>,
    initialization: Option<String>,
    start_number: Option<u64>,
    timescale: Option<u64>,
    duration: Option<u64>,
    presentation_time_offset: Option<u64>,
    /// (t, d, r)
    timeline: Option<Vec<(Option<u64>, u64, i64)>>,
}

impl TemplateAttrs {
    fn from_node(node: roxmltree::Node<'_, '_>) -> Self {
        let num = |k: &str| node.attribute(k).and_then(|v| v.trim().parse::<u64>().ok());
        let timeline = child(node, "SegmentTimeline").map(|tl| {
            tl.children()
                .filter(|n| n.tag_name().name() == "S")
                .map(|s| {
                    (
                        s.attribute("t").and_then(|v| v.parse().ok()),
                        s.attribute("d").and_then(|v| v.parse().ok()).unwrap_or(0),
                        s.attribute("r").and_then(|v| v.parse().ok()).unwrap_or(0),
                    )
                })
                .collect()
        });
        Self {
            media: node.attribute("media").map(String::from),
            initialization: node.attribute("initialization").map(String::from),
            start_number: num("startNumber"),
            timescale: num("timescale"),
            duration: num("duration"),
            presentation_time_offset: num("presentationTimeOffset"),
            timeline,
        }
    }

    fn merged(&self, child: &TemplateAttrs) -> TemplateAttrs {
        TemplateAttrs {
            media: child.media.clone().or_else(|| self.media.clone()),
            initialization: child.initialization.clone().or_else(|| self.initialization.clone()),
            start_number: child.start_number.or(self.start_number),
            timescale: child.timescale.or(self.timescale),
            duration: child.duration.or(self.duration),
            presentation_time_offset: child.presentation_time_offset.or(self.presentation_time_offset),
            timeline: child.timeline.clone().or_else(|| self.timeline.clone()),
        }
    }
}

fn child<'a, 'input>(node: roxmltree::Node<'a, 'input>, name: &str) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|n| n.tag_name().name() == name)
}

fn children<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> {
    node.children().filter(move |n| n.tag_name().name() == name)
}

fn with_base_url(base: &str, node: roxmltree::Node<'_, '_>) -> Result<String> {
    match child(node, "BaseURL").and_then(|b| b.text()).map(str::trim).filter(|t| !t.is_empty()) {
        Some(rel) => resolve_url(base, rel),
        None => Ok(base.to_string()),
    }
}

/// Expand `$RepresentationID$`, `$Number%05d$`, `$Bandwidth$`, `$Time$` and `$$`.
pub fn fill_template(tpl: &str, rep_id: &str, number: u64, bandwidth: u64, time: u64) -> String {
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut rest = tpl;
    while let Some(start) = rest.find('$') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('$') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let token = &after[..end];
        rest = &after[end + 1..];
        if token.is_empty() {
            out.push('$');
            continue;
        }
        let (name, fmt) = token.split_once('%').unwrap_or((token, ""));
        let width: usize = fmt
            .trim_end_matches(['d', 'i', 'u'])
            .trim_start_matches('0')
            .parse()
            .unwrap_or(0);
        let value = match name {
            "RepresentationID" => {
                out.push_str(rep_id);
                continue;
            }
            "Number" => number,
            "Bandwidth" => bandwidth,
            "Time" => time,
            _ => {
                out.push('$');
                out.push_str(token);
                out.push('$');
                continue;
            }
        };
        out.push_str(&format!("{value:0width$}"));
    }
    out.push_str(rest);
    out
}

fn has_content_protection(node: roxmltree::Node<'_, '_>) -> bool {
    children(node, "ContentProtection").next().is_some()
}

fn content_of(mime: Option<&str>, content_type: Option<&str>, codecs: Option<&str>) -> DashContent {
    let probe = content_type.or(mime).unwrap_or("").to_ascii_lowercase();
    if probe.starts_with("video") {
        return DashContent::Video;
    }
    if probe.starts_with("audio") {
        return DashContent::Audio;
    }
    if let Some(c) = codecs {
        let c = c.to_ascii_lowercase();
        if ["avc", "hvc", "hev", "vp0", "vp8", "vp9", "av01"].iter().any(|p| c.starts_with(p)) {
            return DashContent::Video;
        }
        if ["mp4a", "opus", "vorbis", "ac-3", "ec-3", "flac"].iter().any(|p| c.starts_with(p)) {
            return DashContent::Audio;
        }
    }
    DashContent::Other
}

pub fn parse_dash(text: &str, manifest_url: &str) -> Result<DashManifest> {
    let doc = roxmltree::Document::parse(text)
        .map_err(|e| LinuxDmError::Unsupported(format!("Invalid DASH manifest: {e}")))?;
    let mpd = doc.root_element();
    if mpd.tag_name().name() != "MPD" {
        return Err(LinuxDmError::Unsupported("Not a DASH manifest".into()));
    }
    let mut manifest = DashManifest {
        is_live: mpd.attribute("type") == Some("dynamic"),
        duration_secs: mpd.attribute("mediaPresentationDuration").and_then(parse_iso_duration),
        ..Default::default()
    };
    let mpd_base = with_base_url(manifest_url, mpd)?;

    let periods: Vec<_> = children(mpd, "Period").collect();
    let starts: Vec<Option<f64>> = periods
        .iter()
        .map(|p| p.attribute("start").and_then(parse_iso_duration))
        .collect();

    for (pi, period) in periods.iter().enumerate() {
        let period_duration = period
            .attribute("duration")
            .and_then(parse_iso_duration)
            .or_else(|| match (starts[pi], starts.get(pi + 1).copied().flatten()) {
                (Some(s), Some(next)) => Some(next - s),
                _ => None,
            })
            .or_else(|| {
                let total = manifest.duration_secs?;
                Some(total - starts[pi].unwrap_or(0.0))
            });
        let period_base = with_base_url(&mpd_base, *period)?;
        let period_tpl = child(*period, "SegmentTemplate").map(TemplateAttrs::from_node).unwrap_or_default();
        let mut reps_out = Vec::new();

        for aset in children(*period, "AdaptationSet") {
            let aset_drm = has_content_protection(aset);
            let aset_base = with_base_url(&period_base, aset)?;
            let aset_tpl = period_tpl.merged(
                &child(aset, "SegmentTemplate").map(TemplateAttrs::from_node).unwrap_or_default(),
            );
            let aset_list = child(aset, "SegmentList");
            for rep in children(aset, "Representation") {
                let attr = |k: &str| rep.attribute(k).or_else(|| aset.attribute(k));
                let codecs = attr("codecs").map(String::from);
                let content = content_of(attr("mimeType"), aset.attribute("contentType"), codecs.as_deref());
                if content == DashContent::Other {
                    continue;
                }
                if aset_drm || has_content_protection(rep) {
                    manifest.drm = true;
                }
                let id = rep.attribute("id").unwrap_or("").to_string();
                let bandwidth: Option<u64> = rep.attribute("bandwidth").and_then(|v| v.parse().ok());
                let rep_base = with_base_url(&aset_base, rep)?;
                let tpl_node = child(rep, "SegmentTemplate");
                let list_node = child(rep, "SegmentList").or(aset_list);

                let chunks = if tpl_node.is_some() || aset_tpl.media.is_some() {
                    let tpl = aset_tpl.merged(&tpl_node.map(TemplateAttrs::from_node).unwrap_or_default());
                    dash_template_chunks(&tpl, &rep_base, &id, bandwidth.unwrap_or(0), period_duration)?
                } else if let Some(list) = list_node {
                    dash_list_chunks(list, &rep_base)?
                } else {
                    // SegmentBase / plain BaseURL: the representation is one file.
                    vec![Chunk { url: rep_base.clone(), range: None, key: None, is_init: false }]
                };

                reps_out.push(DashRepresentation {
                    id,
                    content,
                    bandwidth,
                    width: attr("width").and_then(|v| v.parse().ok()),
                    height: attr("height").and_then(|v| v.parse().ok()),
                    frame_rate: attr("frameRate").and_then(parse_frame_rate),
                    codecs,
                    language: aset.attribute("lang").map(String::from),
                    chunks,
                });
            }
        }
        manifest.periods.push(reps_out);
    }
    Ok(manifest)
}

fn parse_frame_rate(s: &str) -> Option<f64> {
    match s.split_once('/') {
        Some((n, d)) => {
            let d: f64 = d.trim().parse().ok()?;
            (d > 0.0).then(|| n.trim().parse::<f64>().ok().map(|n| n / d)).flatten()
        }
        None => s.trim().parse().ok(),
    }
}

fn parse_range_attr(s: &str) -> Option<(u64, u64)> {
    let (a, b) = s.split_once('-')?;
    let start: u64 = a.trim().parse().ok()?;
    let end: u64 = b.trim().parse().ok()?;
    (end >= start).then_some((start, end - start + 1))
}

fn dash_template_chunks(
    tpl: &TemplateAttrs,
    base: &str,
    rep_id: &str,
    bandwidth: u64,
    period_duration: Option<f64>,
) -> Result<Vec<Chunk>> {
    let mut chunks = Vec::new();
    if let Some(init) = &tpl.initialization {
        chunks.push(Chunk {
            url: resolve_url(base, &fill_template(init, rep_id, 0, bandwidth, 0))?,
            range: None,
            key: None,
            is_init: true,
        });
    }
    let Some(media) = &tpl.media else {
        return Ok(chunks);
    };
    let timescale = tpl.timescale.unwrap_or(1).max(1);
    let start_number = tpl.start_number.unwrap_or(1);
    let mut push = |number: u64, time: u64| -> Result<()> {
        chunks.push(Chunk {
            url: resolve_url(base, &fill_template(media, rep_id, number, bandwidth, time))?,
            range: None,
            key: None,
            is_init: false,
        });
        Ok(())
    };

    if let Some(timeline) = &tpl.timeline {
        let pto = tpl.presentation_time_offset.unwrap_or(0);
        let period_end = period_duration.map(|d| pto + (d * timescale as f64) as u64);
        let mut t: u64 = 0;
        let mut number = start_number;
        for (i, &(st, d, r)) in timeline.iter().enumerate() {
            if let Some(st) = st {
                t = st;
            }
            if d == 0 {
                continue;
            }
            let count = if r >= 0 {
                r as u64 + 1
            } else {
                let end = timeline
                    .get(i + 1)
                    .and_then(|n| n.0)
                    .or(period_end)
                    .ok_or_else(|| LinuxDmError::Unsupported("Open-ended DASH timeline (live stream)".into()))?;
                end.saturating_sub(t).div_ceil(d)
            };
            for _ in 0..count {
                push(number, t)?;
                t += d;
                number += 1;
            }
        }
    } else if let Some(dur) = tpl.duration.filter(|d| *d > 0) {
        let total = period_duration
            .ok_or_else(|| LinuxDmError::Unsupported("DASH manifest has no duration (live stream)".into()))?;
        let count = ((total * timescale as f64) / dur as f64).ceil() as u64;
        for i in 0..count {
            push(start_number + i, i * dur)?;
        }
    } else {
        push(start_number, 0)?;
    }
    Ok(chunks)
}

fn dash_list_chunks(list: roxmltree::Node<'_, '_>, base: &str) -> Result<Vec<Chunk>> {
    let mut chunks = Vec::new();
    if let Some(init) = child(list, "Initialization") {
        chunks.push(Chunk {
            url: match init.attribute("sourceURL") {
                Some(u) => resolve_url(base, u)?,
                None => base.to_string(),
            },
            range: init.attribute("range").and_then(parse_range_attr),
            key: None,
            is_init: true,
        });
    }
    for seg in children(list, "SegmentURL") {
        chunks.push(Chunk {
            url: match seg.attribute("media") {
                Some(u) => resolve_url(base, u)?,
                None => base.to_string(),
            },
            range: seg.attribute("mediaRange").and_then(parse_range_attr),
            key: None,
            is_init: false,
        });
    }
    Ok(chunks)
}

fn best_rep(reps: &[DashRepresentation], content: DashContent) -> Option<&DashRepresentation> {
    reps.iter()
        .filter(|r| r.content == content)
        .max_by_key(|r| (r.height.unwrap_or(0), r.bandwidth.unwrap_or(0)))
}

fn dash_variants(m: &DashManifest) -> Vec<StreamVariant> {
    let Some(first) = m.periods.first() else {
        return Vec::new();
    };
    let audio = best_rep(first, DashContent::Audio);
    let mut variants: Vec<StreamVariant> = first
        .iter()
        .filter(|r| r.content == DashContent::Video)
        .map(|v| {
            let bw = match (v.bandwidth, audio.and_then(|a| a.bandwidth)) {
                (Some(a), Some(b)) => Some(a + b),
                (a, b) => a.or(b),
            };
            StreamVariant {
                label: variant_label(v.height, v.frame_rate, v.bandwidth),
                video_id: Some(v.id.clone()),
                audio_id: audio.map(|a| a.id.clone()),
                width: v.width,
                height: v.height,
                bandwidth: bw,
                frame_rate: v.frame_rate,
                codecs: match (&v.codecs, audio.and_then(|a| a.codecs.as_ref())) {
                    (Some(a), Some(b)) => Some(format!("{a},{b}")),
                    (a, b) => a.clone().or(b.cloned()),
                },
                audio_label: audio.and_then(|a| a.language.clone()),
                audio_only: false,
                estimated_size: estimate_size(bw, m.duration_secs),
            }
        })
        .collect();
    if let Some(a) = audio {
        variants.push(StreamVariant {
            label: "Audio only".into(),
            video_id: None,
            audio_id: Some(a.id.clone()),
            width: None,
            height: None,
            bandwidth: a.bandwidth,
            frame_rate: None,
            codecs: a.codecs.clone(),
            audio_label: a.language.clone(),
            audio_only: true,
            estimated_size: estimate_size(a.bandwidth, m.duration_secs),
        });
    }
    // The same resolution is often offered in several codecs; keep each distinct one.
    sort_variants(&mut variants);
    variants
}

/// Collect the chunks of `rep_id` across all periods. In periods where the id is missing,
/// fall back to the representation of the same kind closest in height and bandwidth.
fn dash_track(m: &DashManifest, rep_id: &str, name: &'static str) -> Result<Track> {
    let reference = m
        .periods
        .iter()
        .flatten()
        .find(|r| r.id == rep_id)
        .ok_or_else(|| LinuxDmError::Unsupported(format!("Quality '{rep_id}' is no longer offered by the stream")))?;
    let mut chunks = Vec::new();
    for period in &m.periods {
        let rep = period.iter().find(|r| r.id == rep_id).or_else(|| {
            period
                .iter()
                .filter(|r| r.content == reference.content)
                .min_by_key(|r| {
                    (
                        r.height.unwrap_or(0).abs_diff(reference.height.unwrap_or(0)),
                        r.bandwidth.unwrap_or(0).abs_diff(reference.bandwidth.unwrap_or(0)),
                    )
                })
        });
        if let Some(rep) = rep {
            // Repeated identical init segments across periods are only needed once.
            for c in &rep.chunks {
                if c.is_init && chunks.contains(c) {
                    continue;
                }
                chunks.push(c.clone());
            }
        }
    }
    Ok(Track { name, chunks, headers: HashMap::new(), source: None })
}

// =====================================================================================
// Probe
// =====================================================================================

/// Fetch a manifest and list the qualities it offers (best first).
pub async fn probe_stream(
    client: &Client,
    url: &str,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
) -> Result<StreamInfo> {
    let (final_url, mime, body) = fetch_text(client, url, referrer, secrets).await?;
    let kind = detect_kind_from_body(&body)
        .or_else(|| detect_stream_kind(&final_url, mime.as_deref()))
        .ok_or_else(|| LinuxDmError::Unsupported("The URL is not an HLS or DASH manifest".into()))?;
    let ffmpeg_available = find_ffmpeg().is_some();

    match kind {
        StreamKind::Hls if is_hls_master(&body) => {
            let master = parse_hls_master(&body, &final_url)?;
            // Read one media playlist for duration, live and DRM status.
            let mut duration = None;
            let mut is_live = false;
            let mut drm = master.drm;
            let best = master
                .variants
                .iter()
                .max_by_key(|v| (v.height.unwrap_or(0), v.bandwidth.unwrap_or(0)));
            if let Some(best) = best {
                if let Ok((media_url, _, text)) = fetch_text(client, &best.uri, referrer, secrets).await {
                    if let Ok(pl) = parse_hls_media(&text, &media_url) {
                        duration = Some(pl.duration_secs);
                        is_live = !pl.ended;
                        drm |= pl.drm;
                    }
                }
            }
            Ok(StreamInfo {
                kind,
                title: None,
                manifest_url: final_url,
                duration_secs: duration,
                is_live,
                drm_protected: drm,
                ffmpeg_available,
                variants: hls_variants(&master, duration),
            })
        }
        StreamKind::Hls => {
            let pl = parse_hls_media(&body, &final_url)?;
            Ok(StreamInfo {
                kind,
                title: None,
                manifest_url: final_url,
                duration_secs: Some(pl.duration_secs),
                is_live: !pl.ended,
                drm_protected: pl.drm,
                ffmpeg_available,
                variants: vec![StreamVariant {
                    label: "Original".into(),
                    video_id: None,
                    audio_id: None,
                    width: None,
                    height: None,
                    bandwidth: None,
                    frame_rate: None,
                    codecs: None,
                    audio_label: None,
                    audio_only: false,
                    estimated_size: None,
                }],
            })
        }
        StreamKind::Page => Err(LinuxDmError::Unsupported("Not a manifest".into())),
        StreamKind::Dash => {
            let m = parse_dash(&body, &final_url)?;
            Ok(StreamInfo {
                kind,
                title: None,
                manifest_url: final_url,
                duration_secs: m.duration_secs,
                is_live: m.is_live,
                drm_protected: m.drm,
                ffmpeg_available,
                variants: dash_variants(&m),
            })
        }
    }
}

/// Choose a variant by a user-typed quality: `best`, `worst`, `audio`, an exact label
/// (`720p`, `1080p60`) or a height (`720` = the best variant no taller than 720 lines).
pub fn pick_variant<'a>(variants: &'a [StreamVariant], quality: &str) -> Option<&'a StreamVariant> {
    let q = quality.trim().to_ascii_lowercase();
    let video = || variants.iter().filter(|v| !v.audio_only);
    match q.as_str() {
        "" | "best" => variants.first(),
        "worst" => video().next_back().or(variants.last()),
        "audio" | "audio-only" | "audio only" => variants.iter().find(|v| v.audio_only),
        _ => {
            if let Some(v) = variants.iter().find(|v| v.label.eq_ignore_ascii_case(&q)) {
                return Some(v);
            }
            let max_h: u32 = q.trim_end_matches('p').parse().ok()?;
            video()
                .filter(|v| v.height.is_some_and(|h| h <= max_h))
                .max_by_key(|v| (v.height, v.bandwidth))
                .or_else(|| video().min_by_key(|v| v.height))
        }
    }
}

/// Resolve the tracks to download. Fills in the best quality when the spec has none yet.
async fn resolve_tracks(
    client: &Client,
    manifest_url: &str,
    spec: &mut StreamSpec,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
) -> Result<Vec<Track>> {
    let (final_url, _, body) = fetch_text(client, manifest_url, referrer, secrets).await?;
    let live_err = || LinuxDmError::Unsupported("Live streams cannot be downloaded yet; only finished (VOD) streams are supported".into());
    let drm_err = || LinuxDmError::Unsupported("This stream is DRM-protected; LinuxDM does not download DRM-protected media".into());

    let kind = detect_kind_from_body(&body).unwrap_or(spec.kind);
    spec.kind = kind;

    match kind {
        StreamKind::Page => Err(LinuxDmError::Internal("page streams are resolved by the extractor".into())),
        StreamKind::Hls => {
            if !is_hls_master(&body) {
                let pl = parse_hls_media(&body, &final_url)?;
                if pl.drm {
                    return Err(drm_err());
                }
                if !pl.ended {
                    return Err(live_err());
                }
                return Ok(vec![Track { name: "video", chunks: pl.chunks, headers: HashMap::new(), source: None }]);
            }
            let master = parse_hls_master(&body, &final_url)?;
            if master.drm {
                return Err(drm_err());
            }
            if spec.video_id.is_none() && spec.audio_id.is_none() {
                let best = hls_variants(&master, None)
                    .into_iter()
                    .next()
                    .ok_or_else(|| LinuxDmError::Unsupported("The HLS playlist offers no streams".into()))?;
                spec.video_id = best.video_id;
                spec.audio_id = best.audio_id;
                spec.label = Some(best.label);
            }
            let mut urls: Vec<(&'static str, String)> = Vec::new();
            if let Some(id) = &spec.video_id {
                let v = parse_track_index(id, 'v')
                    .and_then(|i| master.variants.get(i))
                    .ok_or_else(|| LinuxDmError::Unsupported(format!("Quality '{id}' is no longer offered by the stream")))?;
                urls.push(("video", v.uri.clone()));
            }
            if let Some(id) = &spec.audio_id {
                let a = parse_track_index(id, 'a')
                    .and_then(|i| master.renditions.get(i))
                    .and_then(|r| r.uri.clone())
                    .or_else(|| parse_track_index(id, 'v').and_then(|i| master.variants.get(i)).map(|v| v.uri.clone()))
                    .ok_or_else(|| LinuxDmError::Unsupported(format!("Audio track '{id}' is no longer offered by the stream")))?;
                urls.push(("audio", a));
            }
            let mut tracks = Vec::new();
            for (name, url) in urls {
                let (media_url, _, text) = fetch_text(client, &url, referrer, secrets).await?;
                let pl = parse_hls_media(&text, &media_url)?;
                if pl.drm {
                    return Err(drm_err());
                }
                if !pl.ended {
                    return Err(live_err());
                }
                tracks.push(Track { name, chunks: pl.chunks, headers: HashMap::new(), source: None });
            }
            Ok(tracks)
        }
        StreamKind::Dash => {
            let m = parse_dash(&body, &final_url)?;
            if m.drm {
                return Err(drm_err());
            }
            if m.is_live {
                return Err(live_err());
            }
            if spec.video_id.is_none() && spec.audio_id.is_none() {
                let best = dash_variants(&m)
                    .into_iter()
                    .next()
                    .ok_or_else(|| LinuxDmError::Unsupported("The DASH manifest offers no audio or video".into()))?;
                spec.video_id = best.video_id;
                spec.audio_id = best.audio_id;
                spec.label = Some(best.label);
            }
            let mut tracks = Vec::new();
            if let Some(id) = &spec.video_id {
                tracks.push(dash_track(&m, id, "video")?);
            }
            if let Some(id) = &spec.audio_id {
                tracks.push(dash_track(&m, id, "audio")?);
            }
            Ok(tracks)
        }
    }
}

// =====================================================================================
// Download
// =====================================================================================

struct Job {
    track: usize,
    index: usize,
}

struct Shared<'a> {
    client: &'a Client,
    referrer: Option<&'a str>,
    secrets: Option<&'a DownloadSecrets>,
    ctx: &'a RunDownloadContext,
    work_dir: &'a Path,
    tracks: &'a [Track],
    jobs: Vec<Job>,
    next_job: AtomicUsize,
    bytes: AtomicU64,
    chunks_done: AtomicUsize,
    active: AtomicUsize,
    stop: AtomicBool,
    keys: tokio::sync::Mutex<HashMap<String, [u8; 16]>>,
    first_error: Mutex<Option<LinuxDmError>>,
}

fn chunk_path(work_dir: &Path, track: &Track, index: usize) -> PathBuf {
    work_dir.join(format!("{}_{index:06}.bin", track.name))
}

/// Make sure chunks already in `work_dir` belong to the format `track` now uses, deleting them
/// if not. `requested_id` is the format id saved before this extraction; it vouches for chunks
/// written by versions that didn't record their source.
fn discard_stale_chunks(work_dir: &Path, track: &Track, requested_id: Option<&str>) -> Result<()> {
    let Some(source) = &track.source else { return Ok(()) };
    let marker = work_dir.join(format!("{}.source", track.name));
    let same = match std::fs::read_to_string(&marker) {
        Ok(saved) => saved == source.fingerprint,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            requested_id == Some(source.format_id.as_str())
        }
        Err(_) => false,
    };
    if !same {
        let prefix = format!("{}_", track.name);
        let mut removed = 0usize;
        for entry in std::fs::read_dir(work_dir).map_err(io_err)? {
            let entry = entry.map_err(io_err)?;
            if entry.file_name().to_string_lossy().starts_with(&prefix) {
                std::fs::remove_file(entry.path()).map_err(io_err)?;
                removed += 1;
            }
        }
        if removed > 0 {
            warn!(track = track.name, format = %source.format_id, removed, "Format changed since the last run; downloading this track again");
        }
    }
    // Written only after stale chunks are gone, so a crash in between can't vouch for them.
    std::fs::write(&marker, &source.fingerprint).map_err(io_err)
}

fn io_err(e: std::io::Error) -> LinuxDmError {
    if crate::error::is_disk_full_io(&e) {
        LinuxDmError::DiskFull
    } else {
        LinuxDmError::Io(e)
    }
}

async fn fetch_key(shared: &Shared<'_>, key_url: &str) -> Result<[u8; 16]> {
    let mut keys = shared.keys.lock().await;
    if let Some(k) = keys.get(key_url) {
        return Ok(*k);
    }
    let resp = apply_request_context(shared.client.get(key_url), shared.referrer, shared.secrets)
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(LinuxDmError::HttpStatus {
            status: resp.status().as_u16(),
            message: "Could not fetch the stream decryption key".into(),
        });
    }
    let body = resp.bytes().await?;
    let key: [u8; 16] = body
        .as_ref()
        .try_into()
        .map_err(|_| LinuxDmError::Unsupported("Stream key is not a 16-byte AES-128 key".into()))?;
    keys.insert(key_url.to_string(), key);
    Ok(key)
}

fn decrypt_aes128(data: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Result<Vec<u8>> {
    use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
    cbc::Decryptor::<aes::Aes128>::new(key.into(), iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(data)
        .map_err(|_| LinuxDmError::Unsupported("Failed to decrypt AES-128 stream segment (wrong key?)".into()))
}

/// Download one chunk to `<path>.tmp`, then rename it into place. Returns bytes written.
async fn fetch_chunk_once(
    shared: &Shared<'_>,
    track: &Track,
    chunk: &Chunk,
    dest: &Path,
    attempt_bytes: &mut u64,
) -> Result<()> {
    let mut req = apply_request_context(shared.client.get(&chunk.url), shared.referrer, shared.secrets);
    for (k, v) in &track.headers {
        if let (Ok(name), Ok(val)) = (
            reqwest::header::HeaderName::from_bytes(k.as_bytes()),
            reqwest::header::HeaderValue::from_str(v),
        ) {
            req = req.header(name, val);
        }
    }
    if let Some((off, len)) = chunk.range {
        req = req.header(RANGE, format!("bytes={}-{}", off, off + len.saturating_sub(1)));
    }
    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(LinuxDmError::HttpStatus {
            status: status.as_u16(),
            message: format!("{} for stream segment", status.canonical_reason().unwrap_or("HTTP error")),
        });
    }
    if chunk.range.is_some() && status != reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(LinuxDmError::Unsupported("Server ignored the byte range of a stream segment".into()));
    }

    let tmp = dest.with_extension("tmp");
    let mut file = std::fs::File::create(&tmp).map_err(io_err)?;
    let mut body = resp.bytes_stream();
    let ctrl = shared.ctx.control_rx.clone();
    loop {
        let next = tokio::select! {
            item = body.next() => item,
            _ = wait_for_stop(ctrl.clone()) => return Err(control_error(&ctrl)),
        };
        let Some(piece) = next else { break };
        let piece = piece?;
        // Speed limits (ENG-09); a pause must not wait for a throttled sleep to finish.
        tokio::select! {
            _ = async {
                shared.ctx.global_limiter.acquire(piece.len()).await;
                shared.ctx.queue_limiter.acquire(piece.len()).await;
                shared.ctx.download_limiter.acquire(piece.len()).await;
            } => {}
            _ = wait_for_stop(ctrl.clone()) => return Err(control_error(&ctrl)),
        }
        file.write_all(&piece).map_err(io_err)?;
        *attempt_bytes += piece.len() as u64;
        shared.bytes.fetch_add(piece.len() as u64, Ordering::Relaxed);
        if shared.stop.load(Ordering::Relaxed) {
            return Err(LinuxDmError::Cancelled);
        }
    }
    file.flush().map_err(io_err)?;
    drop(file);

    if let Some(key) = &chunk.key {
        let k = fetch_key(shared, &key.key_url).await?;
        let enc = std::fs::read(&tmp)?;
        let plain = decrypt_aes128(&enc, &k, &key.iv)?;
        std::fs::write(&tmp, &plain).map_err(io_err)?;
    }
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

async fn fetch_chunk(shared: &Shared<'_>, track: &Track, chunk: &Chunk, dest: &Path) -> Result<()> {
    let max_attempts = shared.ctx.settings.max_retries_per_segment.max(1);
    let mut attempt = 0;
    loop {
        attempt += 1;
        let mut attempt_bytes = 0u64;
        let result = fetch_chunk_once(shared, track, chunk, dest, &mut attempt_bytes).await;
        let Err(err) = result else { return Ok(()) };
        // Bytes of a failed attempt don't count towards progress.
        shared.bytes.fetch_sub(attempt_bytes, Ordering::Relaxed);
        let _ = std::fs::remove_file(dest.with_extension("tmp"));

        let retryable = match &err {
            LinuxDmError::Network(_) => true,
            LinuxDmError::HttpStatus { status, .. } => reqwest::StatusCode::from_u16(*status)
                .map(is_retryable_status)
                .unwrap_or(false),
            _ => false,
        };
        if !retryable || attempt >= max_attempts {
            return Err(err);
        }
        let delay = backoff_duration(attempt, shared.ctx.settings.max_retry_backoff_secs, None);
        warn!(attempt, url_host = %Url::parse(&chunk.url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default(), "Retrying stream segment");
        sleep_interruptible(delay, &shared.ctx.control_rx).await?;
    }
}

async fn worker(shared: &Shared<'_>) {
    loop {
        if shared.stop.load(Ordering::Relaxed) {
            return;
        }
        if let Err(e) = check_control(&shared.ctx.control_rx) {
            record(shared, e);
            return;
        }
        let i = shared.next_job.fetch_add(1, Ordering::Relaxed);
        let Some(job) = shared.jobs.get(i) else { return };
        let track = &shared.tracks[job.track];
        let dest = chunk_path(shared.work_dir, track, job.index);
        shared.active.fetch_add(1, Ordering::Relaxed);
        let res = fetch_chunk(shared, track, &track.chunks[job.index], &dest).await;
        shared.active.fetch_sub(1, Ordering::Relaxed);
        match res {
            Ok(()) => {
                shared.chunks_done.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => {
                record(shared, e);
                return;
            }
        }
    }
}

fn record(shared: &Shared<'_>, err: LinuxDmError) {
    let mut slot = shared.first_error.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(err);
    }
    shared.stop.store(true, Ordering::Relaxed);
}

/// Maximum leading wrapper/decoy image size (e.g. full-resolution JPEG/PNG) scanned per chunk
/// when locating an embedded MPEG-TS stream.
const MAX_DECOY_HEADER_SCAN: usize = 4 * 1024 * 1024;
/// Minimum consecutive 188-byte-aligned MPEG-TS sync bytes (`0x47`) required to avoid false
/// positives inside compressed decoy image payloads.
const MIN_TS_SYNC_PACKETS: usize = 6;
const TS_PACKET_SIZE: usize = 188;

/// Media container of a joined track, sniffed from its first bytes.
fn sniff_extension(path: &Path) -> &'static str {
    let mut head = [0u8; 576];
    let n = std::fs::File::open(path)
        .and_then(|mut f| read_up_to(&mut f, &mut head))
        .unwrap_or(0);
    let head = &head[..n];
    if is_native_mpegts_head(head) {
        "ts"
    } else if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        "webm"
    } else if head.starts_with(b"ID3")
        || (head.len() >= 2 && head[0] == 0xFF && (head[1] & 0xF0) == 0xF0)
    {
        "aac"
    } else {
        "mp4"
    }
}

fn read_up_to(reader: &mut impl std::io::Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

fn is_native_mpegts_head(buf: &[u8]) -> bool {
    if buf.first() != Some(&0x47) || buf.starts_with(b"GIF8") {
        return false;
    }
    let checks = ((buf.len().saturating_sub(1)) / TS_PACKET_SIZE + 1).min(3);
    (0..checks).all(|k| buf[k * TS_PACKET_SIZE] == 0x47)
}

fn is_known_non_ts_container(buf: &[u8]) -> bool {
    let is_iso_bmff_media = buf.len() >= 8
        && match &buf[4..8] {
            b"styp" | b"moof" | b"moov" | b"sidx" | b"emsg" => true,
            // Exclude still-image ISO BMFF brands (AVIF/HEIF) in case a CDN uses them as decoys.
            b"ftyp" => {
                buf.len() < 12
                    || !matches!(&buf[8..12], b"avif" | b"avis" | b"heic" | b"heix" | b"mif1" | b"msf1")
            }
            _ => false,
        };
    buf.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) // EBML / WebM / Matroska
        || buf.starts_with(b"ID3")
        || (buf.len() >= 2 && buf[0] == 0xFF && (buf[1] & 0xF0) == 0xF0) // ADTS AAC
        || is_iso_bmff_media
}

fn has_ts_sync_run(buf: &[u8], offset: usize, packets: usize) -> bool {
    if packets == 0 || offset >= buf.len() || buf[offset..].starts_with(b"GIF8") {
        return false;
    }
    // Reject solid runs of 0x47 (e.g. uncompressed padding / image data); valid TS headers cannot
    // have byte 3 == 0x47 because adaptation_field_control == 0b00 is reserved.
    if buf.get(offset..offset + 8).is_some_and(|w| w.iter().all(|&b| b == 0x47)) {
        return false;
    }
    let Some(last) = offset.checked_add((packets - 1) * TS_PACKET_SIZE) else {
        return false;
    };
    last < buf.len() && (0..packets).all(|k| buf[offset + k * TS_PACKET_SIZE] == 0x47)
}

/// If a CDN prepended a fake image/wrapper header (e.g. JPEG, PNG, GIF, WebP) before MPEG-TS
/// packets, locate the start offset of the 188-byte-aligned MPEG-TS stream.
///
/// `total_chunk_len` is the full byte length of the segment file on disk; when provided, offsets
/// where `(total_chunk_len - offset) % 188 == 0` are strongly preferred so random `0x47` runs
/// inside decoy JPEG/PNG scan data are never mistaken for the TS start.
fn mpegts_payload_offset(buf: &[u8], total_chunk_len: Option<u64>) -> usize {
    if is_native_mpegts_head(buf) || is_known_non_ts_container(buf) {
        return 0;
    }
    if buf.len() < TS_PACKET_SIZE * 2 + 1 {
        return 0;
    }

    // Pass 1: Prefer an offset whose remaining chunk length is an exact multiple of 188 bytes.
    // Stepping by TS_PACKET_SIZE visits only aligned candidates (188x faster on large decoys).
    if let Some(total_len) = total_chunk_len.filter(|&len| len >= buf.len() as u64) {
        let at_eof = buf.len() as u64 == total_len;
        let max_i = buf
            .len()
            .saturating_sub(2 * TS_PACKET_SIZE + 1)
            .min(MAX_DECOY_HEADER_SCAN);
        let rem = (total_len % TS_PACKET_SIZE as u64) as usize;
        let mut i = if rem == 0 { TS_PACKET_SIZE } else { rem };
        while i <= max_i {
            let syncs_fit = (buf.len() - 1 - i) / TS_PACKET_SIZE + 1;
            let req = if syncs_fit >= MIN_TS_SYNC_PACKETS {
                MIN_TS_SYNC_PACKETS
            } else if at_eof && syncs_fit >= 3 {
                syncs_fit
            } else {
                break;
            };
            if buf[i] == 0x47 && has_ts_sync_run(buf, i, req) {
                return i;
            }
            i += TS_PACKET_SIZE;
        }
    }

    // Pass 2: Fallback (e.g. trailing padding after TS payload) requiring strict consecutive syncs.
    let avail_packets = buf.len() / TS_PACKET_SIZE;
    let strict_packets = avail_packets.clamp(3, MIN_TS_SYNC_PACKETS);
    let max_start = buf
        .len()
        .saturating_sub((strict_packets - 1) * TS_PACKET_SIZE + 1)
        .min(MAX_DECOY_HEADER_SCAN);
    for i in 1..=max_start {
        if buf[i] == 0x47 && has_ts_sync_run(buf, i, strict_packets) {
            return i;
        }
    }
    0
}

fn join_track(work_dir: &Path, track: &Track) -> Result<PathBuf> {
    let out = work_dir.join(format!("{}.joined", track.name));
    let mut file = std::fs::File::create(&out).map_err(io_err)?;
    let mut fast_probe = [0u8; 4096];
    let mut deep_probe: Vec<u8> = Vec::new();

    for i in 0..track.chunks.len() {
        let path = chunk_path(work_dir, track, i);
        let total_len = std::fs::metadata(&path).ok().map(|m| m.len());
        let mut part = std::fs::File::open(&path)?;
        let n = read_up_to(&mut part, &mut fast_probe)?;
        let head = &fast_probe[..n];

        if is_native_mpegts_head(head) || is_known_non_ts_container(head) {
            file.write_all(head).map_err(io_err)?;
            std::io::copy(&mut part, &mut file).map_err(io_err)?;
            continue;
        }

        // Non-native header (e.g. decoy JPEG/PNG/GIF): check fast 4 KiB window first, then
        // expand up to MAX_DECOY_HEADER_SCAN so full-resolution decoy images are stripped cleanly.
        let mut skip = mpegts_payload_offset(head, total_len);
        if skip > 0 {
            file.write_all(&head[skip..]).map_err(io_err)?;
            std::io::copy(&mut part, &mut file).map_err(io_err)?;
            continue;
        }

        // Read up to MAX_DECOY_HEADER_SCAN + enough tail for sync verification.
        let want = (MAX_DECOY_HEADER_SCAN + MIN_TS_SYNC_PACKETS * TS_PACKET_SIZE)
            .min(total_len.and_then(|l| usize::try_from(l).ok()).unwrap_or(usize::MAX));
        if want > n {
            deep_probe.clear();
            deep_probe.reserve(want);
            deep_probe.extend_from_slice(head);
            deep_probe.resize(want, 0);
            let extra = read_up_to(&mut part, &mut deep_probe[n..])?;
            deep_probe.truncate(n + extra);
            skip = mpegts_payload_offset(&deep_probe, total_len);
            if skip < deep_probe.len() {
                file.write_all(&deep_probe[skip..]).map_err(io_err)?;
            }
        } else {
            file.write_all(head).map_err(io_err)?;
        }
        std::io::copy(&mut part, &mut file).map_err(io_err)?;
    }
    file.flush().map_err(io_err)?;
    Ok(out)
}

/// Remux / merge with ffmpeg. Tries MP4 first, then Matroska for codecs MP4 can't hold.
async fn ffmpeg_merge(
    ffmpeg: &Path,
    inputs: &[PathBuf],
    out_dir: &Path,
    stem: &str,
    audio_only: bool,
) -> Result<(PathBuf, &'static str)> {
    let mut last_err = String::new();
    let attempts: [(&str, &'static str); 2] = if audio_only {
        [("mp4", "m4a"), ("matroska", "mka")]
    } else {
        [("mp4", "mp4"), ("matroska", "mkv")]
    };
    for (format, ext) in attempts {
        let out = out_dir.join(format!("{stem}.{ext}.part"));
        let mut cmd = tokio::process::Command::new(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
        for input in inputs {
            if sniff_extension(input) == "ts" {
                cmd.args(["-f", "mpegts"]);
            }
            cmd.arg("-i").arg(input);
        }
        if inputs.len() == 2 {
            cmd.args(["-map", "0:v:0", "-map", "1:a:0"]);
        } else if audio_only {
            cmd.args(["-map", "0:a?", "-vn"]);
        } else {
            cmd.args(["-map", "0:v?", "-map", "0:a?"]);
        }
        cmd.args(["-c", "copy", "-sn", "-dn"]);
        if format == "mp4" {
            cmd.args(["-movflags", "+faststart"]);
        }
        cmd.args(["-f", format]).arg(&out);
        #[cfg(windows)]
        {
            cmd.creation_flags(0x0800_0000);
        }
        cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
        let output = cmd.output().await?;
        if output.status.success() {
            return Ok((out, ext));
        }
        let _ = std::fs::remove_file(&out);
        last_err = String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or("").to_string();
        warn!(format, error = %last_err, "ffmpeg merge attempt failed");
    }
    Err(LinuxDmError::Internal(format!("ffmpeg could not merge the stream: {last_err}")))
}

/// File name for a new stream download: "<title> [<quality>].mp4".
pub fn stream_file_name(
    requested: Option<&str>,
    page_title: Option<&str>,
    manifest_url: &str,
    spec: &StreamSpec,
) -> String {
    let audio_only = spec.video_id.is_none() && spec.audio_id.is_some();
    let ext = if audio_only { "m4a" } else { "mp4" };
    let base = requested
        .or(page_title)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| crate::filename::filename_from_url(manifest_url));
    let lower = base.to_ascii_lowercase();
    let mut stem = if [".m3u8", ".m3u", ".mpd", ".mp4", ".m4a", ".ts", ".mkv"].iter().any(|e| lower.ends_with(e)) {
        file_stem_of(&base)
    } else {
        base
    };
    if matches!(stem.as_str(), "" | "download" | "index" | "master" | "playlist" | "manifest") {
        stem = "video".into();
    }
    if let Some(label) = spec.label.as_deref().filter(|l| !l.is_empty() && !audio_only) {
        if !stem.contains(label) {
            stem = format!("{stem} [{label}]");
        }
    }
    sanitize_filename(&format!("{stem}.{ext}"))
}

fn file_stem_of(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 5 => stem.to_string(),
        _ => name.to_string(),
    }
}

/// Run an HLS/DASH stream download (called from [`crate::engine::run_download`]).
pub async fn run_stream_download(
    mut dl: Download,
    secrets: Option<DownloadSecrets>,
    client: &Client,
    ctx: &RunDownloadContext,
) -> Result<Download> {
    let download_id = dl.id;
    let mut spec = dl
        .stream
        .clone()
        .ok_or_else(|| LinuxDmError::Internal("Not a stream download".into()))?;
    let manifest_url = dl.url.clone();
    let referrer = dl.referrer.clone();

    // Page downloads (yt-dlp) get fresh media URLs and their own request headers; the page's
    // cookies and referrer belong to the page, not to the media CDN.
    let is_page = spec.kind == StreamKind::Page;
    let tracks = if is_page {
        crate::extract::resolve_page_tracks_cached(
            client,
            &ctx.settings,
            &manifest_url,
            &mut spec,
            secrets.as_ref(),
            Some(&ctx.extraction_cache),
        )
        .await?
    } else {
        resolve_tracks(client, &manifest_url, &mut spec, referrer.as_deref(), secrets.as_ref()).await?
    };
    let (referrer, secrets) = if is_page { (None, None) } else { (referrer, secrets) };
    if tracks.iter().all(|t| t.chunks.is_empty()) {
        return Err(LinuxDmError::Unsupported("The stream contains no media segments".into()));
    }
    let ffmpeg = find_ffmpeg();
    if tracks.len() > 1 && ffmpeg.is_none() {
        return Err(LinuxDmError::Unsupported(
            "This quality has separate video and audio tracks; install ffmpeg so LinuxDM can merge them, then resume".into(),
        ));
    }

    // Validate destination stays inside save_dir (NFR-S3)
    safe_destination_path(Path::new(&dl.save_dir), &dl.file_name)?;
    let work_dir = dl.stream_work_dir();
    std::fs::create_dir_all(&work_dir)?;
    for track in &tracks {
        let requested = dl.stream.as_ref().and_then(|s| match track.name {
            "audio" => s.audio_id.as_deref(),
            _ => s.video_id.as_deref(),
        });
        discard_stale_chunks(&work_dir, track, requested)?;
    }

    dl.stream = Some(spec);
    dl.status = DownloadStatus::Downloading;
    dl.error = None;
    dl.resumable = true;
    ctx.db.update_download(&dl)?;
    check_control(&ctx.control_rx)?;

    // Work out what is already on disk (resume).
    let mut jobs = Vec::new();
    let mut done_bytes = 0u64;
    let mut done_chunks = 0usize;
    for (ti, track) in tracks.iter().enumerate() {
        for ci in 0..track.chunks.len() {
            match std::fs::metadata(chunk_path(&work_dir, track, ci)) {
                Ok(m) => {
                    done_bytes += m.len();
                    done_chunks += 1;
                }
                Err(_) => jobs.push(Job { track: ti, index: ci }),
            }
        }
    }
    let total_chunks = done_chunks + jobs.len();
    info!(download_id, total_chunks, remaining = jobs.len(), tracks = tracks.len(), "Starting stream download");

    let shared = Shared {
        client,
        referrer: referrer.as_deref(),
        secrets: secrets.as_ref(),
        ctx,
        work_dir: &work_dir,
        tracks: &tracks,
        jobs,
        next_job: AtomicUsize::new(0),
        bytes: AtomicU64::new(done_bytes),
        chunks_done: AtomicUsize::new(done_chunks),
        active: AtomicUsize::new(0),
        stop: AtomicBool::new(false),
        keys: tokio::sync::Mutex::new(HashMap::new()),
        first_error: Mutex::new(None),
    };

    let connections = dl.connections.clamp(1, MAX_STREAM_CONNECTIONS) as usize;
    let workers = futures_util::future::join_all((0..connections).map(|_| worker(&shared)));
    let progress = report_progress(&shared, download_id, total_chunks);
    tokio::pin!(workers);
    tokio::pin!(progress);
    tokio::select! {
        _ = &mut workers => {}
        _ = &mut progress => unreachable!(),
    }

    let downloaded_now = shared.bytes.load(Ordering::Relaxed);
    if let Some(err) = shared.first_error.lock().unwrap_or_else(|e| e.into_inner()).take() {
        if is_page
            && matches!(
                err,
                LinuxDmError::HttpStatus {
                    status: 403 | 410,
                    ..
                }
            )
        {
            ctx.extraction_cache.invalidate_url(&manifest_url);
        }
        let _ = ctx.db.update_download_progress(download_id, downloaded_now, None);
        return Err(err);
    }
    check_control(&ctx.control_rx)?;
    // Pick up changes made while running (e.g. speed limit) before the final write.
    dl = ctx.db.get_download(download_id)?;

    // Join chunks per track, then merge / move into place.
    let joined: Vec<PathBuf> = tracks
        .iter()
        .map(|t| join_track(&work_dir, t))
        .collect::<Result<_>>()?;
    let stem = file_stem_of(&dl.file_name);
    let save_dir = PathBuf::from(&dl.save_dir);

    let (staged, ext) = match &ffmpeg {
        Some(ff) => {
            let audio_only = tracks.len() == 1 && tracks[0].name == "audio";
            match ffmpeg_merge(ff, &joined, &work_dir, &stem, audio_only).await {
                Ok(staged) => staged,
                Err(e) if joined.len() == 1 => {
                    warn!(error = %e, "Falling back to the unmuxed stream file");
                    let ext = sniff_extension(&joined[0]);
                    (joined[0].clone(), ext)
                }
                Err(e) => return Err(e),
            }
        }
        None => {
            let ext = sniff_extension(&joined[0]);
            (joined[0].clone(), ext)
        }
    };

    let wanted = sanitize_filename(&format!("{stem}.{ext}"));
    let final_name = if wanted == dl.file_name {
        wanted
    } else {
        resolve_filename_conflict(&save_dir, &wanted, ctx.settings.conflict_policy)?
    };
    let dest = safe_destination_path(&save_dir, &final_name)?;
    std::fs::rename(&staged, &dest)?;
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(downloaded_now);
    let _ = std::fs::remove_dir_all(&work_dir);

    dl.file_name = final_name;
    dl.size = Some(size);
    dl.downloaded = size;
    dl.status = DownloadStatus::Finished;
    dl.error = None;
    dl.finished_at = Some(Utc::now());
    ctx.db.update_download(&dl)?;
    ctx.db.delete_secrets(download_id)?;
    info!(download_id, file = %dl.file_name, bytes = size, "Stream download finished");
    Ok(dl)
}

/// Emit progress snapshots and checkpoint `downloaded` until cancelled by the caller.
async fn report_progress(shared: &Shared<'_>, download_id: i64, total_chunks: usize) {
    let mut ticker = tokio::time::interval(Duration::from_millis(250));
    let mut last_bytes = shared.bytes.load(Ordering::Relaxed);
    let mut last_at = Instant::now();
    let mut speed = 0f64;
    let mut last_checkpoint = Instant::now();
    loop {
        ticker.tick().await;
        let bytes = shared.bytes.load(Ordering::Relaxed);
        let now = Instant::now();
        let dt = now.duration_since(last_at).as_secs_f64().max(0.001);
        let inst = bytes.saturating_sub(last_bytes) as f64 / dt;
        speed = if speed == 0.0 { inst } else { speed * 0.7 + inst * 0.3 };
        last_bytes = bytes;
        last_at = now;

        let done = shared.chunks_done.load(Ordering::Relaxed);
        // Total size is unknown for streams; extrapolate from the chunks done so far.
        let total = (done > 0).then(|| ((bytes as f64 / done as f64) * total_chunks as f64) as u64).map(|t| t.max(bytes));
        let eta = match total {
            Some(t) if speed > 1.0 => Some(((t - bytes) as f64 / speed) as u64),
            _ => None,
        };
        let _ = shared.ctx.progress_tx.send(ProgressSnapshot {
            download_id,
            downloaded: bytes,
            total,
            speed_bps: speed as u64,
            eta_secs: eta,
            active_connections: shared.active.load(Ordering::Relaxed) as u32,
            segments: Vec::new(),
        });

        if last_checkpoint.elapsed() >= Duration::from_secs(2) {
            last_checkpoint = Instant::now();
            let _ = shared.ctx.db.update_download_progress(download_id, bytes, total);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_manifest_urls() {
        assert_eq!(detect_stream_kind("https://a.b/x/master.m3u8?token=1", None), Some(StreamKind::Hls));
        assert_eq!(detect_stream_kind("https://a.b/manifest.mpd", None), Some(StreamKind::Dash));
        assert_eq!(detect_stream_kind("https://a.b/v", Some("application/vnd.apple.mpegurl")), Some(StreamKind::Hls));
        assert_eq!(detect_stream_kind("https://a.b/file.mp4", Some("video/mp4")), None);
    }

    #[test]
    fn parses_quoted_attributes() {
        let a = parse_attributes(r#"BANDWIDTH=1280000,CODECS="avc1.4d401f,mp4a.40.2",RESOLUTION=1280x720,AUDIO="aud""#);
        assert_eq!(a["BANDWIDTH"], "1280000");
        assert_eq!(a["CODECS"], "avc1.4d401f,mp4a.40.2");
        assert_eq!(a["RESOLUTION"], "1280x720");
        assert_eq!(a["AUDIO"], "aud");
    }

    #[test]
    fn hls_master_lists_qualities_best_first() {
        let text = "#EXTM3U\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,URI=\"audio/en.m3u8\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\",AUDIO=\"aud\"\n\
360/index.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,FRAME-RATE=60,AUDIO=\"aud\"\n\
1080/index.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720,AUDIO=\"aud\"\n\
720/index.m3u8\n";
        let m = parse_hls_master(text, "https://cdn.example.com/v/master.m3u8").unwrap();
        assert_eq!(m.variants[1].uri, "https://cdn.example.com/v/1080/index.m3u8");
        let v = hls_variants(&m, Some(100.0));
        let labels: Vec<_> = v.iter().map(|v| v.label.as_str()).collect();
        assert_eq!(labels, ["1080p60", "720p", "360p", "Audio only"]);
        assert_eq!(v[0].video_id.as_deref(), Some("v1"));
        assert_eq!(v[0].audio_id.as_deref(), Some("a0"));
        assert_eq!(v[0].estimated_size, Some(62_500_000));
    }

    #[test]
    fn hls_media_with_key_map_and_byteranges() {
        let text = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MEDIA-SEQUENCE:5\n\
#EXT-X-MAP:URI=\"init.mp4\"\n\
#EXT-X-KEY:METHOD=AES-128,URI=\"https://keys.example.com/k\"\n\
#EXTINF:4.0,\n#EXT-X-BYTERANGE:1000@0\nall.mp4\n\
#EXTINF:4.0,\n#EXT-X-BYTERANGE:500\nall.mp4\n\
#EXT-X-ENDLIST\n";
        let pl = parse_hls_media(text, "https://cdn.example.com/a/b.m3u8").unwrap();
        assert!(pl.ended && !pl.drm);
        assert_eq!(pl.duration_secs, 8.0);
        assert_eq!(pl.chunks.len(), 3);
        assert!(pl.chunks[0].is_init);
        assert_eq!(pl.chunks[1].range, Some((0, 1000)));
        assert_eq!(pl.chunks[2].range, Some((1000, 500)));
        assert_eq!(pl.chunks[1].key.as_ref().unwrap().iv, sequence_iv(5));
        assert_eq!(pl.chunks[2].key.as_ref().unwrap().iv, sequence_iv(6));
    }

    #[test]
    fn hls_drm_is_detected() {
        let text = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\",KEYFORMAT=\"com.apple.streamingkeydelivery\"\n#EXTINF:4,\na.ts\n#EXT-X-ENDLIST\n";
        assert!(parse_hls_media(text, "https://a.b/p.m3u8").unwrap().drm);
    }

    #[test]
    fn picks_variants_by_quality() {
        let m = parse_hls_master(
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=640x360\na.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=3,RESOLUTION=1920x1080\nb.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=2,RESOLUTION=1280x720\nc.m3u8\n",
            "https://a.b/m.m3u8",
        )
        .unwrap();
        let v = hls_variants(&m, None);
        assert_eq!(pick_variant(&v, "best").unwrap().label, "1080p");
        assert_eq!(pick_variant(&v, "worst").unwrap().label, "360p");
        assert_eq!(pick_variant(&v, "720p").unwrap().label, "720p");
        assert_eq!(pick_variant(&v, "900").unwrap().label, "720p");
        assert_eq!(pick_variant(&v, "100").unwrap().label, "360p");
        assert!(pick_variant(&v, "audio").is_none());
    }

    #[test]
    fn iso_durations() {
        assert_eq!(parse_iso_duration("PT1H2M3.5S"), Some(3723.5));
        assert_eq!(parse_iso_duration("PT0S"), Some(0.0));
        assert_eq!(parse_iso_duration("P1DT1S"), Some(86401.0));
    }

    #[test]
    fn template_fill() {
        assert_eq!(fill_template("$RepresentationID$/seg-$Number%05d$.m4s", "v1", 42, 0, 0), "v1/seg-00042.m4s");
        assert_eq!(fill_template("t=$Time$&b=$Bandwidth$&$$", "x", 0, 900, 1234), "t=1234&b=900&$");
    }

    #[test]
    fn dash_template_and_timeline() {
        let mpd = r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT10S">
  <BaseURL>https://cdn.example.com/show/</BaseURL>
  <Period>
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate timescale="1000" duration="4000" startNumber="1"
        initialization="$RepresentationID$/init.mp4" media="$RepresentationID$/$Number$.m4s"/>
      <Representation id="v720" bandwidth="2000000" width="1280" height="720"/>
      <Representation id="v1080" bandwidth="4000000" width="1920" height="1080"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4" lang="en">
      <Representation id="a1" bandwidth="128000">
        <SegmentTemplate timescale="10" initialization="a/init.mp4" media="a/$Time$.m4s">
          <SegmentTimeline><S t="0" d="50" r="1"/></SegmentTimeline>
        </SegmentTemplate>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#;
        let m = parse_dash(mpd, "https://origin.example.com/manifest.mpd").unwrap();
        assert!(!m.is_live && !m.drm);
        let v = dash_variants(&m);
        assert_eq!(v[0].label, "1080p");
        assert_eq!(v[0].video_id.as_deref(), Some("v1080"));
        assert_eq!(v[0].audio_id.as_deref(), Some("a1"));
        assert_eq!(v.last().unwrap().label, "Audio only");

        let vt = dash_track(&m, "v1080", "video").unwrap();
        let urls: Vec<_> = vt.chunks.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://cdn.example.com/show/v1080/init.mp4",
                "https://cdn.example.com/show/v1080/1.m4s",
                "https://cdn.example.com/show/v1080/2.m4s",
                "https://cdn.example.com/show/v1080/3.m4s",
            ]
        );
        let at = dash_track(&m, "a1", "audio").unwrap();
        let urls: Vec<_> = at.chunks.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://cdn.example.com/show/a/init.mp4",
                "https://cdn.example.com/show/a/0.m4s",
                "https://cdn.example.com/show/a/50.m4s",
            ]
        );
    }

    #[test]
    fn dash_drm_is_detected() {
        let mpd = r#"<MPD type="static" mediaPresentationDuration="PT4S"><Period>
<AdaptationSet mimeType="video/mp4"><ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"/>
<Representation id="v" bandwidth="1" height="720"><BaseURL>v.mp4</BaseURL></Representation></AdaptationSet></Period></MPD>"#;
        assert!(parse_dash(mpd, "https://a.b/m.mpd").unwrap().drm);
    }

    #[test]
    fn aes128_roundtrip() {
        use cbc::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
        let key = [7u8; 16];
        let iv = sequence_iv(3);
        let plain = b"hello stream segment".to_vec();
        let enc = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into()).encrypt_padded_vec_mut::<Pkcs7>(&plain);
        assert_eq!(decrypt_aes128(&enc, &key, &iv).unwrap(), plain);
    }

    fn make_ts_packets(count: usize, fill: u8) -> Vec<u8> {
        let mut out = Vec::with_capacity(count * TS_PACKET_SIZE);
        for _ in 0..count {
            out.push(0x47);
            out.extend(std::iter::repeat_n(fill, TS_PACKET_SIZE - 1));
        }
        out
    }

    #[test]
    fn strips_disguised_png_header_before_mpegts() {
        let mut disguised = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        disguised.resize(64, 0x00);
        disguised.extend_from_slice(&make_ts_packets(3, 0xAA));
        assert_eq!(mpegts_payload_offset(&disguised, Some(disguised.len() as u64)), 64);
        assert_eq!(mpegts_payload_offset(&disguised, None), 64);

        // Native TS and non-TS media containers must never be trimmed
        let native_ts = &disguised[64..];
        assert_eq!(mpegts_payload_offset(native_ts, Some(native_ts.len() as u64)), 0);
        let fmp4 = b"\x00\x00\x00\x18ftypiso5\x00\x00\x00\x00";
        assert_eq!(mpegts_payload_offset(fmp4, Some(fmp4.len() as u64)), 0);
        let webm = [0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81];
        assert_eq!(mpegts_payload_offset(&webm, Some(webm.len() as u64)), 0);
        let id3 = b"ID3\x04\x00\x00\x00\x00\x00\x00";
        assert_eq!(mpegts_payload_offset(id3, Some(id3.len() as u64)), 0);
        let adts = [0xFF, 0xF1, 0x50, 0x80, 0x02, 0x1F, 0xFC];
        assert_eq!(mpegts_payload_offset(&adts, Some(adts.len() as u64)), 0);
    }

    #[test]
    fn strips_gif_decoy_header_starting_with_0x47() {
        // GIF89a begins with 'G' (0x47), matching the MPEG-TS sync byte.
        for decoy_len in [128usize, TS_PACKET_SIZE, 512] {
            let mut disguised = b"GIF89a".to_vec();
            disguised.resize(decoy_len, 0x11);
            disguised.extend_from_slice(&make_ts_packets(6, 0xBB));
            assert!(!is_native_mpegts_head(&disguised));
            assert_eq!(
                mpegts_payload_offset(&disguised, Some(disguised.len() as u64)),
                decoy_len
            );
        }
    }

    #[test]
    fn strips_large_jpeg_decoy_ignoring_false_sync_coincidence() {
        // Simulate a ~200 KiB full-resolution decoy JPEG with:
        // 1) a false 3-packet 0x47 coincidence at offset 107, and
        // 2) a solid run of 0x47 bytes inside the image body.
        let decoy_len = 200_003usize;
        let mut buf = vec![0x22u8; decoy_len];
        buf[0] = 0xFF;
        buf[1] = 0xD8;
        buf[2] = 0xFF;
        buf[3] = 0xFE;
        for k in 0..3 {
            buf[107 + k * TS_PACKET_SIZE] = 0x47;
        }
        for b in &mut buf[10_000..11_500] {
            *b = 0x47;
        }
        buf[decoy_len - 2] = 0xFF;
        buf[decoy_len - 1] = 0xD9;
        buf.extend_from_slice(&make_ts_packets(10, 0xCC));

        assert_eq!(mpegts_payload_offset(&buf, Some(buf.len() as u64)), decoy_len);
        assert_eq!(mpegts_payload_offset(&buf, None), decoy_len);
    }

    #[test]
    fn strips_large_jpeg_decoy_before_short_final_ts_segment() {
        let decoy_len = 200_003usize;
        let mut buf = vec![0x33u8; decoy_len];
        buf[0] = 0xFF;
        buf[1] = 0xD8;
        buf[decoy_len - 2] = 0xFF;
        buf[decoy_len - 1] = 0xD9;
        buf.extend_from_slice(&make_ts_packets(3, 0xDD));

        assert_eq!(mpegts_payload_offset(&buf, Some(buf.len() as u64)), decoy_len);
    }

    #[test]
    fn join_track_strips_large_decoy_headers_across_multiple_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let make_chunk = |header: &[u8], header_len: usize, packets: usize, fill: u8| {
            let mut data = vec![0x55u8; header_len];
            data[..header.len()].copy_from_slice(header);
            data.extend_from_slice(&make_ts_packets(packets, fill));
            data
        };
        let chunks_data = [
            make_chunk(&[0xFF, 0xD8, 0xFF, 0xFE], 180_123, 8, 0xA1),
            make_chunk(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A], 250_000, 10, 0xB2),
            make_chunk(b"GIF89a", 500, 4, 0xC3),
        ];
        let track = Track {
            name: "video",
            chunks: chunks_data
                .iter()
                .enumerate()
                .map(|(i, _)| Chunk {
                    url: format!("https://cdn.example.com/seg_{i}.jpg"),
                    range: None,
                    key: None,
                    is_init: false,
                })
                .collect(),
            headers: HashMap::new(),
            source: None,
        };
        for (i, bytes) in chunks_data.iter().enumerate() {
            std::fs::write(chunk_path(dir.path(), &track, i), bytes).unwrap();
        }

        let joined_path = join_track(dir.path(), &track).unwrap();
        let joined = std::fs::read(&joined_path).unwrap();
        assert_eq!(joined.len(), (8 + 10 + 4) * TS_PACKET_SIZE);
        assert_eq!(sniff_extension(&joined_path), "ts");
        let (packets, remainder) = joined.as_chunks::<TS_PACKET_SIZE>();
        assert!(remainder.is_empty());
        for pkt in packets {
            assert_eq!(pkt[0], 0x47);
        }
    }
}
