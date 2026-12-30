// Media detection helpers (EXT-11): classify network responses as HLS / DASH manifests or
// progressive audio/video files the user may want to download.

import type { StreamInfo, StreamVariant } from "./types";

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

// ---------------------------------------------------------------------------------------
// Instant YouTube format extraction from page playerResponse (avoids waiting on yt-dlp
// just to display the quality list; yt-dlp still resolves real download URLs on download).
// ---------------------------------------------------------------------------------------

export interface SlimYoutubeFormat {
  itag?: number;
  mimeType?: string;
  width?: number;
  height?: number;
  fps?: number;
  bitrate?: number;
  averageBitrate?: number;
  contentLength?: string | number;
  qualityLabel?: string;
  audioTrack?: { displayName?: string; id?: string; audioIsDefault?: boolean };
  isDrc?: boolean;
  xtags?: string;
  drmFamilies?: unknown[];
}

export interface SlimYoutubePlayerResponse {
  playabilityStatus?: { status?: string };
  videoDetails?: {
    videoId?: string;
    title?: string;
    lengthSeconds?: string | number;
    isLive?: boolean;
  };
  isLiveNow?: boolean;
  streamingData?: {
    formats?: SlimYoutubeFormat[];
    adaptiveFormats?: SlimYoutubeFormat[];
  };
}

function isValidYoutubeId(id: string | null | undefined): id is string {
  return typeof id === "string" && /^[A-Za-z0-9_-]{6,32}$/.test(id);
}

/** Extract a YouTube video ID from watch, shorts, live, embed, or youtu.be URLs. */
export function extractYoutubeVideoId(rawUrl: string | undefined): string | null {
  if (!rawUrl) return null;
  let u: URL;
  try {
    u = new URL(rawUrl);
  } catch {
    return null;
  }
  if (u.protocol !== "http:" && u.protocol !== "https:") return null;
  const host = u.hostname.toLowerCase().replace(/^www\./, "");
  if (
    host === "youtube.com" ||
    host === "m.youtube.com" ||
    host === "music.youtube.com" ||
    host === "youtube-nocookie.com"
  ) {
    if (u.pathname === "/watch") {
      const v = u.searchParams.get("v");
      return isValidYoutubeId(v) ? v : null;
    }
    for (const prefix of ["/shorts/", "/live/", "/embed/", "/v/"]) {
      if (u.pathname.startsWith(prefix)) {
        const seg = u.pathname.slice(prefix.length).split("/")[0];
        return isValidYoutubeId(seg) ? seg : null;
      }
    }
    return null;
  }
  if (host === "youtu.be") {
    const seg = u.pathname.replace(/^\/+/, "").split("/")[0];
    return isValidYoutubeId(seg) ? seg : null;
  }
  return null;
}

function parseYoutubeCodecs(
  mimeType: string | undefined,
  isMuxed: boolean,
): { vcodec: string | null; acodec: string | null } {
  if (!mimeType) return { vcodec: null, acodec: null };
  const base = mimeType.split(";")[0].trim().toLowerCase();
  const codecsMatch = /codecs\s*=\s*["']?([^"';]+)["']?/i.exec(mimeType);
  const codecs = (codecsMatch?.[1] ?? "")
    .split(",")
    .map((c) => c.trim())
    .filter(Boolean);
  if (base.startsWith("video/")) {
    const vcodec = codecs[0] ?? null;
    const acodec = codecs.length >= 2 ? codecs[1] : isMuxed ? null : "none";
    return { vcodec, acodec };
  }
  if (base.startsWith("audio/")) {
    return { vcodec: "none", acodec: codecs[0] ?? null };
  }
  return { vcodec: null, acodec: null };
}

function codecShortName(codec: string | null): string | null {
  if (!codec || codec === "none") return null;
  return codec.split(".")[0] || codec;
}

function estimateYoutubeBytes(
  contentLength: string | number | undefined,
  bitrateBps: number,
  durationSecs: number | null,
): number | null {
  if (contentLength !== undefined) {
    const n = Number(contentLength);
    if (Number.isFinite(n) && n > 0) return Math.round(n);
  }
  if (bitrateBps > 0 && durationSecs && durationSecs > 0) {
    return Math.round((bitrateBps * durationSecs) / 8);
  }
  return null;
}

/**
 * Convert a slim YouTube `playerResponse` object into a LinuxDM `StreamInfo` mirroring
 * `linuxdm_core::extract::page_variants`. Returns `null` if unusable so callers fall back
 * cleanly to `yt-dlp`.
 */
export function parseYoutubePlayerResponse(
  raw: unknown,
  pageUrl: string,
  ffmpegAvailable = true,
): { videoId: string; stream: StreamInfo } | null {
  if (!raw || typeof raw !== "object") return null;
  const pr = raw as SlimYoutubePlayerResponse;
  if (pr.playabilityStatus?.status !== "OK") return null;
  const details = pr.videoDetails;
  if (!details || !isValidYoutubeId(details.videoId)) return null;

  const durationNum = Number(details.lengthSeconds);
  const durationSecs = Number.isFinite(durationNum) && durationNum > 0 ? durationNum : null;
  const isLive = Boolean(details.isLive || pr.isLiveNow);

  const sd = pr.streamingData;
  const entries: { fmt: SlimYoutubeFormat; muxed: boolean }[] = [
    ...(Array.isArray(sd?.formats) ? sd.formats.map((fmt) => ({ fmt, muxed: true })) : []),
    ...(Array.isArray(sd?.adaptiveFormats)
      ? sd.adaptiveFormats.map((fmt) => ({ fmt, muxed: false }))
      : []),
  ];
  if (entries.length === 0 && !isLive) return null;

  const hasDefaultAudioTrack = entries.some(({ fmt }) => fmt.audioTrack?.audioIsDefault === true);
  const hasNonDrcAudio = entries.some(({ fmt }) => {
    const isAudio = (fmt.mimeType ?? "").toLowerCase().startsWith("audio/");
    const isDrc = Boolean(fmt.isDrc) || (fmt.xtags ?? "").includes("drc=1");
    return isAudio && !isDrc;
  });

  interface NormalizedFmt {
    id: string;
    hasVideo: boolean;
    hasAudio: boolean;
    isDrm: boolean;
    width: number | null;
    height: number | null;
    fps: number | null;
    bitrateBps: number;
    size: number | null;
    vcodec: string | null;
    acodec: string | null;
    audioLabel: string | null;
    qualityLabel: string | null;
  }

  const normalized: NormalizedFmt[] = [];
  for (const { fmt, muxed } of entries) {
    if (typeof fmt.itag !== "number" || !Number.isFinite(fmt.itag)) continue;
    const { vcodec, acodec } = parseYoutubeCodecs(fmt.mimeType, muxed);
    const hasVideo =
      (vcodec !== null && vcodec !== "none") ||
      (vcodec === null && typeof fmt.height === "number" && fmt.height > 0);
    const hasAudio = acodec !== null ? acodec !== "none" : vcodec === null || muxed;
    const isDrm = Array.isArray(fmt.drmFamilies) && fmt.drmFamilies.length > 0;

    if (!hasVideo && hasAudio) {
      if (hasDefaultAudioTrack && fmt.audioTrack && fmt.audioTrack.audioIsDefault !== true) {
        continue;
      }
      if (hasNonDrcAudio) {
        const isDrc = Boolean(fmt.isDrc) || (fmt.xtags ?? "").includes("drc=1");
        if (isDrc) continue;
      }
    }

    const bitrateBps = Number(fmt.averageBitrate ?? fmt.bitrate ?? 0) || 0;
    normalized.push({
      id: String(fmt.itag),
      hasVideo,
      hasAudio,
      isDrm,
      width: typeof fmt.width === "number" && fmt.width > 0 ? fmt.width : null,
      height: typeof fmt.height === "number" && fmt.height > 0 ? fmt.height : null,
      fps: typeof fmt.fps === "number" && fmt.fps > 0 ? fmt.fps : null,
      bitrateBps,
      size: estimateYoutubeBytes(fmt.contentLength, bitrateBps, durationSecs),
      vcodec,
      acodec,
      audioLabel: fmt.audioTrack?.displayName ?? fmt.audioTrack?.id ?? null,
      qualityLabel: fmt.qualityLabel ?? null,
    });
  }

  const allDrm = normalized.length > 0 && normalized.every((f) => f.isDrm);
  const usable = normalized.filter((f) => !f.isDrm);

  let bestAudio: NormalizedFmt | null = null;
  for (const f of usable) {
    if (f.hasAudio && !f.hasVideo) {
      if (!bestAudio || f.bitrateBps > bestAudio.bitrateBps) bestAudio = f;
    }
  }

  const byRes = new Map<string, NormalizedFmt>();
  for (const f of usable) {
    if (!f.hasVideo) continue;
    const separate = !f.hasAudio;
    if (separate && (!ffmpegAvailable || !bestAudio)) continue;
    const key = `${f.height ?? 0}:${f.fps ? Math.round(f.fps) : 0}`;
    const cur = byRes.get(key);
    if (!cur) {
      byRes.set(key, f);
    } else {
      const curSep = !cur.hasAudio;
      if ((separate && !curSep) || (separate === curSep && f.bitrateBps > cur.bitrateBps)) {
        byRes.set(key, f);
      }
    }
  }

  const variants: StreamVariant[] = [];
  for (const f of byRes.values()) {
    const audio = !f.hasAudio ? bestAudio : null;
    const estSize =
      f.size !== null && audio?.size != null
        ? f.size + audio.size
        : f.size !== null && !audio
          ? f.size
          : null;
    const codecs = [
      codecShortName(f.vcodec),
      codecShortName(audio ? audio.acodec : f.acodec),
    ].filter((c): c is string => Boolean(c));
    const bandwidth = Math.round(f.bitrateBps + (audio?.bitrateBps ?? 0));
    const label = f.height
      ? f.fps && f.fps > 31
        ? `${f.height}p${Math.round(f.fps)}`
        : `${f.height}p`
      : f.qualityLabel || f.id;
    variants.push({
      label,
      video_id: f.id,
      audio_id: audio?.id ?? null,
      width: f.width,
      height: f.height,
      bandwidth: bandwidth > 0 ? bandwidth : null,
      frame_rate: f.fps,
      codecs: codecs.length ? codecs.join(",") : null,
      audio_label: audio?.audioLabel ?? null,
      audio_only: false,
      estimated_size: estSize,
    });
  }

  if (bestAudio) {
    variants.push({
      label: "Audio only",
      video_id: null,
      audio_id: bestAudio.id,
      width: null,
      height: null,
      bandwidth: bestAudio.bitrateBps > 0 ? Math.round(bestAudio.bitrateBps) : null,
      frame_rate: null,
      codecs: codecShortName(bestAudio.acodec),
      audio_label: bestAudio.audioLabel,
      audio_only: true,
      estimated_size: bestAudio.size,
    });
  }

  variants.sort((a, b) => {
    if (a.audio_only !== b.audio_only) return a.audio_only ? 1 : -1;
    if ((b.height ?? 0) !== (a.height ?? 0)) return (b.height ?? 0) - (a.height ?? 0);
    if ((b.frame_rate ?? 0) !== (a.frame_rate ?? 0)) return (b.frame_rate ?? 0) - (a.frame_rate ?? 0);
    return (b.bandwidth ?? 0) - (a.bandwidth ?? 0);
  });

  if (!isLive && !allDrm) {
    if (variants.length === 0) return null;
    if (!ffmpegAvailable && variants.every((v) => v.audio_only)) return null;
  }

  const hashIdx = pageUrl.indexOf("#");
  const manifestUrl = hashIdx >= 0 ? pageUrl.slice(0, hashIdx) : pageUrl;
  return {
    videoId: details.videoId,
    stream: {
      kind: "page",
      manifest_url: manifestUrl,
      title: details.title ?? null,
      duration_secs: durationSecs,
      is_live: isLive,
      drm_protected: allDrm,
      ffmpeg_available: ffmpegAvailable,
      variants,
    },
  };
}
