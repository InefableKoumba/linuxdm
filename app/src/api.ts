import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AddDownloadRequest,
  AppSettings,
  BrowserHostStatus,
  Download,
  EngineEvent,
  OnCompleteAction,
  ProbeResult,
  Queue,
  RefreshLinkRequest,
  ScheduleConfig,
  SegmentSnapshot,
  StreamInfo,
  YtdlpStatus,
} from "./types";

export const api = {
  listDownloads: () => invoke<Download[]>("list_downloads"),
  getDownload: (id: number) => invoke<Download>("get_download", { id }),
  getSegments: (id: number) => invoke<SegmentSnapshot[]>("get_segments", { id }),
  probeUrl: (
    url: string,
    referrer?: string | null,
    cookies?: string | null,
    userAgent?: string | null,
  ) =>
    invoke<ProbeResult>("probe_download_url", {
      url,
      referrer: referrer ?? null,
      cookies: cookies ?? null,
      userAgent: userAgent ?? null,
    }),
  probeStream: (
    url: string,
    referrer?: string | null,
    cookies?: string | null,
    userAgent?: string | null,
    headers?: Record<string, string>,
  ) =>
    invoke<StreamInfo>("probe_stream", {
      url,
      referrer: referrer ?? null,
      cookies: cookies ?? null,
      userAgent: userAgent ?? null,
      headers: headers ?? null,
    }),
  addDownload: (request: AddDownloadRequest) => invoke<Download>("add_download", { request }),
  addBatchDownloads: (requests: AddDownloadRequest[]) =>
    invoke<Download[]>("add_batch_downloads", { requests }),
  pauseDownload: (id: number) => invoke<void>("pause_download", { id }),
  resumeDownload: (id: number) => invoke<void>("resume_download", { id }),
  restartDownload: (id: number) => invoke<void>("restart_download", { id }),
  deleteDownload: (id: number, deleteFile: boolean) =>
    invoke<void>("delete_download", { id, deleteFile }),
  refreshAddress: (request: RefreshLinkRequest) =>
    invoke<Download>("refresh_address", { request }),
  pauseAll: () => invoke<void>("pause_all"),
  resumeAll: () => invoke<void>("resume_all"),
  setGlobalSpeedLimit: (limitBps: number | null) =>
    invoke<void>("set_global_speed_limit", { limitBps }),
  setDownloadSpeedLimit: (id: number, limitBps: number | null) =>
    invoke<void>("set_download_speed_limit", { id, limitBps }),

  listQueues: () => invoke<Queue[]>("list_queues"),
  createQueue: (
    name: string,
    maxParallel: number,
    speedLimit: number | null,
    schedule: ScheduleConfig | null,
    onComplete: OnCompleteAction,
  ) =>
    invoke<Queue>("create_queue", {
      name,
      maxParallel,
      speedLimit,
      schedule,
      onComplete,
    }),
  updateQueue: (queue: Queue) => invoke<void>("update_queue", { queue }),
  deleteQueue: (queueId: number) => invoke<void>("delete_queue", { queueId }),
  reorderQueue: (queueId: number, orderedIds: number[]) =>
    invoke<void>("reorder_queue", { queueId, orderedIds }),
  startQueue: (queueId: number) => invoke<void>("start_queue", { queueId }),
  stopQueue: (queueId: number) => invoke<void>("stop_queue", { queueId }),

  getSettings: () => invoke<AppSettings>("get_settings"),
  saveSettings: (settings: AppSettings) => invoke<void>("save_settings", { settings }),
  exportBundle: () => invoke<string>("export_bundle"),
  importBundle: (json: string) => invoke<number>("import_bundle", { json }),

  getBrowserHosts: () => invoke<BrowserHostStatus[]>("get_browser_hosts"),
  installBrowserHosts: (browserIds: string[], extensionIds: string[]) =>
    invoke<string[]>("install_browser_hosts", { browserIds, extensionIds }),
  getYtdlpStatus: () => invoke<YtdlpStatus>("get_ytdlp_status"),
  installYtdlp: () => invoke<YtdlpStatus>("install_ytdlp"),

  openFile: (id: number) => invoke<void>("open_file", { id }),
  openContainingFolder: (id: number) => invoke<void>("open_containing_folder", { id }),
  executeQueueAction: (action: OnCompleteAction) =>
    invoke<void>("execute_queue_action", { action }),

  onEngineEvent: (handler: (event: EngineEvent) => void): Promise<UnlistenFn> =>
    listen<EngineEvent>("linuxdm://event", (ev) => handler(ev.payload)),
};
