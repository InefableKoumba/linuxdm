export const NATIVE_HOST_NAME = "com.linuxdm.host";
export const PROTOCOL_VERSION = 1;

export interface CaptureRules {
  enabled: boolean;
  silentMode: boolean;
  altKeyBypass: boolean;
  /** Minimum file size in bytes when known by browser (0 = capture any size) */
  minSizeBytes: number;
  /** Lowercase extensions without leading dot */
  extensions: string[];
  /** MIME prefixes or exact types (e.g. "application/zip", "video/") */
  mimeTypes: string[];
  /** Hostnames where capture is always allowed (overrides extension/size filters) */
  allowSites: string[];
  /** Hostnames where capture is always skipped */
  blockSites: string[];
  /** EXT-11: watch network traffic for HLS/DASH manifests and video/audio files */
  detectMedia: boolean;
  /** EXT-11: show a "Download video" button over players when media was detected */
  showVideoButton: boolean;
}

export const DEFAULT_RULES: CaptureRules = {
  enabled: true,
  silentMode: false,
  altKeyBypass: true,
  minSizeBytes: 0,
  extensions: [
    "zip", "tar", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "iso", "img",
    "deb", "rpm", "appimage", "flatpak", "snap", "bin", "run", "exe", "msi", "dmg", "apk",
    "mp4", "mkv", "webm", "avi", "mov", "mp3", "flac", "wav", "ogg", "m4a",
    "pdf", "epub", "doc", "docx", "xls", "xlsx", "ppt", "pptx",
  ],
  mimeTypes: [
    "application/octet-stream",
    "application/zip",
    "application/x-gzip",
    "application/x-tar",
    "application/x-7z-compressed",
    "application/x-iso9660-image",
    "application/vnd.debian.binary-package",
    "application/x-rpm",
    "application/pdf",
    "video/",
    "audio/",
  ],
  allowSites: [],
  blockSites: [],
  detectMedia: true,
  showVideoButton: true,
};

export interface NativeAddDownloadMessage {
  v: number;
  type: "add_download";
  id: string;
  url: string;
  finalUrl?: string;
  referrer?: string;
  pageUrl?: string;
  pageTitle?: string;
  filename?: string;
  fileSize?: number;
  mime?: string;
  cookies?: string;
  userAgent: string;
  headers: Record<string, string>;
  silent: boolean;
  /** ENG-16: download an HLS/DASH stream; `url` is then the manifest. */
  stream?: StreamSpec;
}

/** "page": a web page (e.g. YouTube) whose formats LinuxDM lists through yt-dlp. */
export type StreamKind = "hls" | "dash" | "page";

export interface StreamSpec {
  kind: StreamKind;
  video_id: string | null;
  audio_id: string | null;
  label: string | null;
}

/** One quality offered by a stream (snake_case: produced by the Rust core). */
export interface StreamVariant {
  label: string;
  video_id: string | null;
  audio_id: string | null;
  width: number | null;
  height: number | null;
  bandwidth: number | null;
  frame_rate: number | null;
  codecs: string | null;
  audio_label: string | null;
  audio_only: boolean;
  estimated_size: number | null;
}

export interface StreamInfo {
  kind: StreamKind;
  manifest_url: string;
  title?: string | null;
  duration_secs: number | null;
  is_live: boolean;
  drm_protected: boolean;
  ffmpeg_available: boolean;
  variants: StreamVariant[];
}

export interface NativeProbeStreamMessage {
  v: number;
  type: "probe_stream";
  url: string;
  kind?: "hls" | "dash";
  referrer?: string;
  cookies?: string;
  userAgent: string;
  headers: Record<string, string>;
}

export interface NativeWarmStreamMessage {
  v: number;
  type: "warm_stream";
  url: string;
  referrer?: string;
  cookies?: string;
  userAgent: string;
  headers: Record<string, string>;
}

export interface NativeAddBatchMessage {
  v: number;
  type: "add_batch";
  pageUrl?: string;
  items: { url: string; text?: string; filename?: string }[];
  cookiesByOrigin: Record<string, string>;
  userAgent: string;
}

export interface NativePingMessage {
  v: number;
  type: "ping";
}

export interface NativeInstallYtdlpMessage {
  v: number;
  type: "install_ytdlp";
}

export interface NativeResponse {
  v: number;
  ok: boolean;
  appVersion?: string;
  downloadId?: number;
  count?: number;
  speedBps?: number;
  activeCount?: number;
  error?: string;
  message?: string;
  stream?: StreamInfo;
  /** ping: yt-dlp is installed, so videos can be read from web pages such as YouTube */
  ytdlpAvailable?: boolean;
  /** ping: ffmpeg is available so adaptive video + audio formats can be merged */
  ffmpegAvailable?: boolean;
}

export type HostConnectionState =
  | { status: "connected"; appVersion: string; speedBps: number; activeCount: number }
  | { status: "app_not_running"; detail: string }
  | { status: "host_access_forbidden"; detail: string; extensionId: string }
  | { status: "host_not_installed"; detail: string };
