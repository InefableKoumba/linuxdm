// Media detection helpers (EXT-11): classify network responses as HLS / DASH manifests or
// progressive audio/video files the user may want to download.

export type MediaKind = "hls" | "dash" | "file";

export interface DetectedMedia {
  url: string;
  kind: MediaKind;
  mime?: string;
  /** Total size in bytes for progressive files, when the server says. */
  size?: number;
  /** Exact Referer sent when requesting the media (may be a cross-origin embed iframe). */
  referrer?: string;
  pageUrl?: string;
  pageTitle?: string;
  /** Request headers the page sent with the manifest (auth tokens, Origin, ...). */
  headers: Record<string, string>;
  detectedAt: number;
}

/** Anything smaller is almost certainly a thumbnail, preview or media segment. */
export const MIN_MEDIA_FILE_BYTES = 1024 * 1024;

const FILE_EXTENSIONS = new Set([
  "mp4", "m4v", "webm", "mkv", "mov", "avi", "flv", "ogv",
  "mp3", "m4a", "ogg", "oga", "opus", "flac", "wav",
]);

/** Media segment containers: parts of a stream, never whole files. */
const SEGMENT_EXTENSIONS = new Set(["ts", "m4s", "m4f", "cmfv", "cmfa", "mp2t", "fmp4"]);

const SEGMENT_NAME = /(^|[/_\-.])(seg|segment|chunk|frag|fragment|part)[-_]?\d+/i;

function pathExtension(url: URL): string {
  const last = url.pathname.split("/").pop() ?? "";
  const dot = last.lastIndexOf(".");
  return dot > 0 ? last.slice(dot + 1).toLowerCase() : "";
}

export function headerValue(
  headers: { name: string; value?: string }[] | undefined,
  name: string,
): string | undefined {
  const lower = name.toLowerCase();
  return headers?.find((h) => h.name.toLowerCase() === lower)?.value;
}

/** Total size from `Content-Range: bytes a-b/TOTAL`, else `Content-Length`. */
export function responseSize(headers: { name: string; value?: string }[] | undefined): number | undefined {
  const range = headerValue(headers, "content-range");
  const total = range?.split("/")[1];
  if (total && total !== "*") {
    const n = Number(total);
    if (Number.isFinite(n) && n > 0) return n;
  }
  const len = Number(headerValue(headers, "content-length"));
  return Number.isFinite(len) && len > 0 ? len : undefined;
}

/**
 * Decide whether a response is a downloadable stream manifest or media file.
 * Returns `null` for everything else, including stream segments.
 */
export function classifyMediaResponse(
  rawUrl: string,
  contentType: string | undefined,
  size: number | undefined,
  resourceType?: string,
): MediaKind | null {
  let url: URL;
  try {
    url = new URL(rawUrl);
  } catch {
    return null;
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") return null;

  const mime = (contentType ?? "").split(";")[0].trim().toLowerCase();
  const ext = pathExtension(url);

  if (mime.includes("mpegurl") || ext === "m3u8" || ext === "m3u") return "hls";
  if (mime === "application/dash+xml" || mime === "video/vnd.mpeg.dash.mpd" || ext === "mpd") {
    return "dash";
  }

  if (SEGMENT_EXTENSIONS.has(ext) || mime === "video/mp2t" || mime === "video/iso.segment") return null;
  const isMediaMime = mime.startsWith("video/") || mime.startsWith("audio/");
  if (!isMediaMime && !FILE_EXTENSIONS.has(ext)) return null;
  // Players that fetch byte ranges through query parameters are streaming segments.
  if (/[?&](range|bytes|byterange)=/i.test(url.search)) return null;
  if (SEGMENT_NAME.test(url.pathname)) return null;
  if (size !== undefined) {
    if (size < MIN_MEDIA_FILE_BYTES) return null;
    return "file";
  }
  // When Content-Length is omitted (chunked progressive stream), only accept actual <video>/<audio>
  // media element loads so small XHR previews without Content-Length aren't misclassified.
  if (resourceType === "media" && isMediaMime) return "file";
  return null;
}

/**
 * If `text` is an HLS master playlist, return the absolute URLs of the playlists it refers
 * to (variants and renditions), so those don't show up as separate media. Otherwise `null`.
 */
export function hlsMasterChildren(text: string, baseUrl: string): string[] | null {
  if (!text.includes("#EXT-X-STREAM-INF")) return null;
  const out: string[] = [];
  const resolve = (ref: string) => {
    try {
      out.push(new URL(ref.trim(), baseUrl).href);
    } catch {
      // ignore malformed entries
    }
  };
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line) continue;
    if (line.startsWith("#")) {
      const uri = /URI="([^"]+)"/.exec(line);
      if (uri && (line.startsWith("#EXT-X-MEDIA:") || line.startsWith("#EXT-X-I-FRAME-STREAM-INF:"))) {
        resolve(uri[1]);
      }
      continue;
    }
    resolve(line);
  }
  return out;
}

/** Request headers worth forwarding so LinuxDM can fetch the stream like the page did. */
const DROPPED_REQUEST_HEADERS = new Set([
  "host", "connection", "keep-alive", "content-length", "accept-encoding", "cookie",
  "user-agent", "referer", "range", "if-range", "if-none-match", "if-modified-since",
  "pragma", "cache-control", "upgrade-insecure-requests", "priority", "te", "dnt",
  "proxy-authorization", "proxy-connection",
]);

export function forwardableHeaders(
  headers: { name: string; value?: string }[] | undefined,
): Record<string, string> {
  const out: Record<string, string> = {};
  for (const h of headers ?? []) {
    const name = h.name.toLowerCase();
    if (h.value === undefined || DROPPED_REQUEST_HEADERS.has(name) || name.startsWith("sec-")) continue;
    out[h.name] = h.value;
  }
  return out;
}

/** Short label for a detected media item. */
export function mediaDisplayName(m: Pick<DetectedMedia, "url" | "kind" | "pageTitle">): string {
  if (m.kind !== "file" && m.pageTitle) return m.pageTitle;
  try {
    const last = decodeURIComponent(new URL(m.url).pathname.split("/").pop() ?? "");
    if (m.kind === "file" && last) return last;
    return m.pageTitle || last || m.url;
  } catch {
    return m.pageTitle || m.url;
  }
}

/** Manifests first (newest first), then files (largest first). */
export function sortMedia(items: DetectedMedia[]): DetectedMedia[] {
  return [...items].sort((a, b) => {
    const ka = a.kind === "file" ? 1 : 0;
    const kb = b.kind === "file" ? 1 : 0;
    if (ka !== kb) return ka - kb;
    if (ka === 1) return (b.size ?? 0) - (a.size ?? 0);
    return b.detectedAt - a.detectedAt;
  });
}
