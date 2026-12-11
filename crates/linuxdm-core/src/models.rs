use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadStatus {
    Queued,
    Downloading,
    Paused,
    Finished,
    Error,
}

impl DownloadStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Finished => "finished",
            Self::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "queued" => Self::Queued,
            "downloading" => Self::Downloading,
            "paused" => Self::Paused,
            "finished" => Self::Finished,
            "error" => Self::Error,
            _ => Self::Paused,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Compressed,
    Documents,
    Music,
    Video,
    Programs,
    Other,
}

impl Category {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Compressed => "compressed",
            Self::Documents => "documents",
            Self::Music => "music",
            Self::Video => "video",
            Self::Programs => "programs",
            Self::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "compressed" => Self::Compressed,
            "documents" => Self::Documents,
            "music" => Self::Music,
            "video" => Self::Video,
            "programs" => Self::Programs,
            _ => Self::Other,
        }
    }

    pub fn all() -> &'static [Category] {
        &[
            Self::Compressed,
            Self::Documents,
            Self::Music,
            Self::Video,
            Self::Programs,
            Self::Other,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChecksumType {
    Md5,
    Sha1,
    Sha256,
}

impl ChecksumType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Md5 => "md5",
            Self::Sha1 => "sha1",
            Self::Sha256 => "sha256",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "md5" => Some(Self::Md5),
            "sha1" | "sha-1" => Some(Self::Sha1),
            "sha256" | "sha-256" => Some(Self::Sha256),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FileConflictPolicy {
    #[default]
    Rename,
    Overwrite,
    Ask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OnCompleteAction {
    #[default]
    None,
    Notify,
    Quit,
    Suspend,
    Shutdown,
}

impl OnCompleteAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Notify => "notify",
            Self::Quit => "quit",
            Self::Suspend => "suspend",
            Self::Shutdown => "shutdown",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "notify" => Self::Notify,
            "quit" => Self::Quit,
            "suspend" => Self::Suspend,
            "shutdown" => Self::Shutdown,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Download {
    pub id: i64,
    pub url: String,
    pub final_url: Option<String>,
    pub referrer: Option<String>,
    pub page_url: Option<String>,
    pub page_title: Option<String>,
    pub file_name: String,
    pub save_dir: String,
    pub mime: Option<String>,
    pub size: Option<u64>,
    pub downloaded: u64,
    pub status: DownloadStatus,
    pub resumable: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub connections: u32,
    pub speed_limit: Option<u64>,
    pub queue_id: i64,
    pub queue_position: i64,
    pub category: Category,
    pub checksum_type: Option<ChecksumType>,
    pub checksum: Option<String>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    /// Present when this download is an HLS/DASH stream (ENG-16) instead of a plain file.
    #[serde(default)]
    pub stream: Option<StreamSpec>,
}

impl Download {
    pub fn destination_path(&self) -> PathBuf {
        PathBuf::from(&self.save_dir).join(&self.file_name)
    }

    /// Hidden working directory holding the downloaded media chunks of a stream download.
    pub fn stream_work_dir(&self) -> PathBuf {
        PathBuf::from(&self.save_dir).join(format!(".{}.linuxdm-stream", self.file_name))
    }

    pub fn part_path(&self) -> PathBuf {
        PathBuf::from(&self.save_dir).join(format!("{}.part", self.file_name))
    }
}

/// Streaming manifest format (ENG-16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamKind {
    Hls,
    Dash,
    /// A web page (e.g. a YouTube watch page) whose formats are listed by yt-dlp.
    /// Track ids are yt-dlp `format_id`s; media URLs are re-extracted on every start.
    Page,
}

/// Which renditions of a stream a download fetches. The download's `url` is the manifest URL.
///
/// Track ids are opaque strings produced by [`crate::stream::probe_stream`]: for HLS they are
/// positions in the master playlist (`v3`, `a1`), for DASH the `Representation@id`.
/// `None` for both means "pick the best quality when the download starts".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamSpec {
    pub kind: StreamKind,
    #[serde(default)]
    pub video_id: Option<String>,
    #[serde(default)]
    pub audio_id: Option<String>,
    /// Human-readable quality, e.g. "1080p" or "Audio only".
    #[serde(default)]
    pub label: Option<String>,
}

/// One downloadable quality of a stream, as offered to the user.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamVariant {
    pub label: String,
    pub video_id: Option<String>,
    pub audio_id: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bandwidth: Option<u64>,
    pub frame_rate: Option<f64>,
    pub codecs: Option<String>,
    pub audio_label: Option<String>,
    pub audio_only: bool,
    pub estimated_size: Option<u64>,
}

/// Result of inspecting an HLS/DASH manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamInfo {
    pub kind: StreamKind,
    pub manifest_url: String,
    /// Media title, when the source provides one (yt-dlp extraction).
    #[serde(default)]
    pub title: Option<String>,
    pub duration_secs: Option<f64>,
    pub is_live: bool,
    /// The stream uses DRM (Widevine/FairPlay/PlayReady/CENC); LinuxDM will not download it.
    pub drm_protected: bool,
    /// Whether `ffmpeg` was found; needed to merge separate audio/video tracks.
    pub ffmpeg_available: bool,
    /// Best quality first.
    pub variants: Vec<StreamVariant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Segment {
    pub download_id: i64,
    pub index: u32,
    pub start: u64,
    pub end: u64,
    pub done: u64,
    pub updated_at: DateTime<Utc>,
}

impl Segment {
    /// Total inclusive byte length of this segment (`end - start + 1`).
    pub fn total_bytes(&self) -> u64 {
        if self.end >= self.start {
            self.end - self.start + 1
        } else {
            0
        }
    }

    pub fn is_complete(&self) -> bool {
        self.done >= self.total_bytes()
    }

    pub fn remaining(&self) -> u64 {
        self.total_bytes().saturating_sub(self.done)
    }
}

/// Sensitive credentials/cookies stored only while a download is incomplete (NFR-S2).
/// Never logged or emitted to IPC/UI events.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct DownloadSecrets {
    pub download_id: i64,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub headers: HashMap<String, String>,
    pub auth: Option<BasicAuth>,
}

impl std::fmt::Debug for DownloadSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadSecrets")
            .field("download_id", &self.download_id)
            .field("has_cookies", &self.cookies.is_some())
            .field("has_user_agent", &self.user_agent.is_some())
            .field("header_count", &self.headers.len())
            .field("has_auth", &self.auth.is_some())
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct BasicAuth {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for BasicAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BasicAuth")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleConfig {
    pub enabled: bool,
    /// Start time in "HH:MM" local time (24h).
    pub start_time: Option<String>,
    /// Stop time in "HH:MM" local time (24h).
    pub stop_time: Option<String>,
    /// Days of week: 0 = Mon .. 6 = Sun. Empty means every day.
    pub days_of_week: Vec<u8>,
    /// If true, triggers only once and then disables itself.
    pub one_off: bool,
}

impl Default for ScheduleConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            start_time: None,
            stop_time: None,
            days_of_week: vec![],
            one_off: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Queue {
    pub id: i64,
    pub name: String,
    pub max_parallel: u32,
    pub speed_limit: Option<u64>,
    pub schedule: Option<ScheduleConfig>,
    pub on_complete: OnCompleteAction,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    #[default]
    System,
    None,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyConfig {
    pub mode: ProxyMode,
    /// e.g. "http://127.0.0.1:8080" or "socks5://127.0.0.1:1080"
    pub url: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            mode: ProxyMode::System,
            url: None,
            username: None,
            password: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryRule {
    pub category: Category,
    pub folder: String,
    pub extensions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub default_save_dir: String,
    pub category_rules: Vec<CategoryRule>,
    pub default_connections: u32,
    pub max_simultaneous_downloads: u32,
    pub global_speed_limit: Option<u64>,
    pub start_at_login: bool,
    pub conflict_policy: FileConflictPolicy,
    pub silent_capture: bool,
    pub close_to_tray: bool,
    pub clipboard_watch: bool,
    pub theme: String, // "system" | "light" | "dark"
    pub max_retries_per_segment: u32,
    pub max_retry_backoff_secs: u64,
    pub proxy: ProxyConfig,
}

impl Default for AppSettings {
    fn default() -> Self {
        let base = dirs::download_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp")).join("Downloads"));
        let base_str = base.to_string_lossy().to_string();

        Self {
            default_save_dir: base_str.clone(),
            category_rules: vec![
                CategoryRule {
                    category: Category::Compressed,
                    folder: base.join("Compressed").to_string_lossy().to_string(),
                    extensions: vec!["zip", "tar", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "iso"]
                        .into_iter().map(String::from).collect(),
                },
                CategoryRule {
                    category: Category::Documents,
                    folder: base.join("Documents").to_string_lossy().to_string(),
                    extensions: vec!["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "txt", "md", "epub", "csv"]
                        .into_iter().map(String::from).collect(),
                },
                CategoryRule {
                    category: Category::Music,
                    folder: base.join("Music").to_string_lossy().to_string(),
                    extensions: vec!["mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "wma"]
                        .into_iter().map(String::from).collect(),
                },
                CategoryRule {
                    category: Category::Video,
                    folder: base.join("Video").to_string_lossy().to_string(),
                    extensions: vec!["mp4", "mkv", "webm", "avi", "mov", "wmv", "flv", "m4v"]
                        .into_iter().map(String::from).collect(),
                },
                CategoryRule {
                    category: Category::Programs,
                    folder: base.join("Programs").to_string_lossy().to_string(),
                    extensions: vec!["deb", "rpm", "appimage", "flatpak", "snap", "bin", "run", "sh", "exe", "msi", "dmg", "pkg", "apk"]
                        .into_iter().map(String::from).collect(),
                },
                CategoryRule {
                    category: Category::Other,
                    folder: base_str,
                    extensions: vec![],
                },
            ],
            default_connections: 8,
            max_simultaneous_downloads: 3,
            global_speed_limit: None,
            start_at_login: false,
            conflict_policy: FileConflictPolicy::Rename,
            silent_capture: false,
            close_to_tray: true,
            clipboard_watch: false,
            theme: "system".to_string(),
            max_retries_per_segment: 10,
            max_retry_backoff_secs: 60,
            proxy: ProxyConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AddDownloadRequest {
    pub url: String,
    pub final_url: Option<String>,
    pub referrer: Option<String>,
    pub page_url: Option<String>,
    pub page_title: Option<String>,
    pub file_name: Option<String>,
    pub save_dir: Option<String>,
    pub file_size: Option<u64>,
    pub mime: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    pub auth: Option<BasicAuth>,
    pub connections: Option<u32>,
    pub speed_limit: Option<u64>,
    pub queue_id: Option<i64>,
    pub category: Option<Category>,
    pub checksum_type: Option<ChecksumType>,
    pub checksum: Option<String>,
    #[serde(default = "default_true")]
    pub start_now: bool,
    #[serde(default)]
    pub silent: bool,
    /// Set to download an HLS/DASH stream; `url` must then be the manifest URL.
    /// Plain URLs ending in `.m3u8` / `.mpd` are detected automatically.
    #[serde(default)]
    pub stream: Option<StreamSpec>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchItem {
    pub url: String,
    pub text: Option<String>,
    pub filename: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchCapturePayload {
    pub page_url: Option<String>,
    pub items: Vec<BatchItem>,
    #[serde(default)]
    pub cookies_by_origin: HashMap<String, String>,
    pub user_agent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefreshLinkRequest {
    pub download_id: i64,
    pub new_url: String,
    pub referrer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub final_url: String,
    pub size: Option<u64>,
    pub resumable: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub suggested_filename: Option<String>,
    pub mime: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentSnapshot {
    pub index: u32,
    pub start: u64,
    pub end: u64,
    pub done: u64,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressSnapshot {
    pub download_id: i64,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: u64,
    pub eta_secs: Option<u64>,
    pub active_connections: u32,
    pub segments: Vec<SegmentSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EngineEvent {
    DownloadAdded { download: Download },
    DownloadUpdated { download: Download },
    DownloadProgress { progress: ProgressSnapshot },
    DownloadFinished { download: Download },
    DownloadError { download: Download, message: String },
    DownloadDeleted { download_id: i64 },
    TotalSpeed { speed_bps: u64, active_count: usize },
    PromptNewDownload { request: AddDownloadRequest },
    PromptBatchPicker { payload: BatchCapturePayload },
    QueueActionCountdown { queue_id: i64, queue_name: String, action: OnCompleteAction, seconds: u32 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportBundle {
    pub version: u32,
    pub exported_at: DateTime<Utc>,
    pub settings: AppSettings,
    pub queues: Vec<Queue>,
    pub downloads: Vec<Download>,
}
