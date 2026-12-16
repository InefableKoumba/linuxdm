export type DownloadStatus = "queued" | "downloading" | "paused" | "finished" | "error";

export type Category = "compressed" | "documents" | "music" | "video" | "programs" | "other";

export type ChecksumType = "md5" | "sha1" | "sha256";

export type FileConflictPolicy = "rename" | "overwrite" | "ask";

export type OnCompleteAction = "none" | "notify" | "quit" | "suspend" | "shutdown";

export type ProxyMode = "system" | "none" | "manual";

export interface Download {
  id: number;
  url: string;
  final_url: string | null;
  referrer: string | null;
  page_url: string | null;
  page_title: string | null;
  file_name: string;
  save_dir: string;
  mime: string | null;
  size: number | null;
  downloaded: number;
  status: DownloadStatus;
  resumable: boolean;
  etag: string | null;
  last_modified: string | null;
  connections: number;
  speed_limit: number | null;
  queue_id: number;
  queue_position: number;
  category: Category;
  checksum_type: ChecksumType | null;
  checksum: string | null;
  error: string | null;
  created_at: string;
  finished_at: string | null;
  stream?: StreamSpec | null;
}

/** "page": a web page (e.g. YouTube) whose formats are listed through yt-dlp. */
export type StreamKind = "hls" | "dash" | "page";

/** Which rendition of an HLS/DASH stream to download; the download URL is the manifest. */
export interface StreamSpec {
  kind: StreamKind;
  video_id?: string | null;
  audio_id?: string | null;
  label?: string | null;
}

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
  /** Best quality first. */
  variants: StreamVariant[];
}

export interface SegmentSnapshot {
  index: number;
  start: number;
  end: number;
  done: number;
  active: boolean;
}

export interface ProgressSnapshot {
  download_id: number;
  downloaded: number;
  total: number | null;
  speed_bps: number;
  eta_secs: number | null;
  active_connections: number;
  segments: SegmentSnapshot[];
}

export interface ScheduleConfig {
  enabled: boolean;
  start_time: string | null;
  stop_time: string | null;
  days_of_week: number[];
  one_off: boolean;
}

export interface Queue {
  id: number;
  name: string;
  max_parallel: number;
  speed_limit: number | null;
  schedule: ScheduleConfig | null;
  on_complete: OnCompleteAction;
}

export interface ProxyConfig {
  mode: ProxyMode;
  url: string | null;
  username: string | null;
  password: string | null;
}

export interface CategoryRule {
  category: Category;
  folder: string;
  extensions: string[];
}

export interface AppSettings {
  default_save_dir: string;
  category_rules: CategoryRule[];
  default_connections: number;
  max_simultaneous_downloads: number;
  global_speed_limit: number | null;
  start_at_login: boolean;
  conflict_policy: FileConflictPolicy;
  silent_capture: boolean;
  close_to_tray: boolean;
  clipboard_watch: boolean;
  theme: "system" | "light" | "dark";
  max_retries_per_segment: number;
  max_retry_backoff_secs: number;
  proxy: ProxyConfig;
}

export interface BasicAuth {
  username: string;
  password: string;
}

export interface AddDownloadRequest {
  url: string;
  final_url?: string | null;
  referrer?: string | null;
  page_url?: string | null;
  page_title?: string | null;
  file_name?: string | null;
  save_dir?: string | null;
  file_size?: number | null;
  mime?: string | null;
  cookies?: string | null;
  user_agent?: string | null;
  headers?: Record<string, string>;
  auth?: BasicAuth | null;
  connections?: number | null;
  speed_limit?: number | null;
  queue_id?: number | null;
  category?: Category | null;
  checksum_type?: ChecksumType | null;
  checksum?: string | null;
  start_now: boolean;
  silent?: boolean;
  stream?: StreamSpec | null;
}

export interface BatchItem {
  url: string;
  text: string | null;
  filename: string | null;
}

export interface BatchCapturePayload {
  page_url: string | null;
  items: BatchItem[];
  cookies_by_origin: Record<string, string>;
  user_agent: string | null;
}

export interface RefreshLinkRequest {
  download_id: number;
  new_url: string;
  referrer?: string | null;
  cookies?: string | null;
  user_agent?: string | null;
  headers?: Record<string, string>;
}

export interface ProbeResult {
  final_url: string;
  size: number | null;
  resumable: boolean;
  etag: string | null;
  last_modified: string | null;
  suggested_filename: string | null;
  mime: string | null;
}

export interface BrowserHostStatus {
  id: string;
  name: string;
  family: string;
  detected: boolean;
  sandboxed_warning: string | null;
  user_manifest_path: string;
  system_manifest_path: string;
  installed_user: boolean;
  installed_system: boolean;
}

export interface YtdlpStatus {
  available: boolean;
  managed: boolean;
  path: string | null;
  version: string | null;
  js_runtime: string | null;
  ffmpeg_available: boolean;
}

export type EngineEvent =
  | { type: "download_added"; download: Download }
  | { type: "download_updated"; download: Download }
  | { type: "download_progress"; progress: ProgressSnapshot }
  | { type: "download_finished"; download: Download }
  | { type: "download_error"; download: Download; message: string }
  | { type: "download_deleted"; download_id: number }
  | { type: "total_speed"; speed_bps: number; active_count: number }
  | { type: "prompt_new_download"; request: AddDownloadRequest }
  | { type: "prompt_batch_picker"; payload: BatchCapturePayload }
  | {
      type: "queue_action_countdown";
      queue_id: number;
      queue_name: string;
      action: OnCompleteAction;
      seconds: number;
    };
