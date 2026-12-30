import {
  classifyMediaResponse,
  extractYoutubeVideoId,
  forwardableHeaders,
  headerValue,
  hlsMasterChildren,
  parseYoutubePlayerResponse,
  responseSize,
  sortMedia,
  type DetectedMedia,
  type MediaKind,
} from "./shared/media";
import { hostMatchesList, isCapturableScheme, shouldCaptureDownload } from "./shared/rules";
import {
  hasShownFallbackNotice,
  isAltBypassRecent,
  loadRules,
  markFallbackNoticeShown,
  recordAltKeyClick,
  saveRules,
} from "./shared/storage";
import {
  NATIVE_HOST_NAME,
  PROTOCOL_VERSION,
  type HostConnectionState,
  type NativeAddBatchMessage,
  type NativeAddDownloadMessage,
  type NativeInstallYtdlpMessage,
  type NativePingMessage,
  type NativeProbeStreamMessage,
  type NativeResponse,
  type NativeWarmStreamMessage,
  type StreamInfo,
  type StreamSpec,
} from "./shared/types";

const MENU_DOWNLOAD_ITEM = "linuxdm-download-item";
const MENU_DOWNLOAD_ALL = "linuxdm-download-all";

async function registerContextMenus(): Promise<void> {
  await chrome.contextMenus.removeAll();
  chrome.contextMenus.create({
    id: MENU_DOWNLOAD_ITEM,
    title: "Download with LinuxDM",
    contexts: ["link", "image", "video", "audio"],
  });
  chrome.contextMenus.create({
    id: MENU_DOWNLOAD_ALL,
    title: "Download all links on this page with LinuxDM",
    contexts: ["page"],
  });
}

async function getCookieHeaderForUrl(url: string): Promise<string | undefined> {
  try {
    const cookies = await chrome.cookies.getAll({ url });
    if (!cookies.length) return undefined;
    return cookies.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return undefined;
  }
}

async function sendToNativeHost(
  message:
    | NativeAddDownloadMessage
    | NativeAddBatchMessage
    | NativePingMessage
    | NativeInstallYtdlpMessage
    | NativeProbeStreamMessage
    | NativeWarmStreamMessage,
): Promise<{ response?: NativeResponse; errorText?: string }> {
  try {
    const response = (await chrome.runtime.sendNativeMessage(
      NATIVE_HOST_NAME,
      message,
    )) as NativeResponse;
    return { response };
  } catch (err) {
    return { errorText: err instanceof Error ? err.message : String(err) };
  }
}

const YTDLP_KEY = "ytdlpAvailable";
const YTDLP_CACHE_MS = 10 * 60 * 1000;
const HOST_DISCONNECTED_CACHE_MS = 15 * 1000;

interface HostCapabilities {
  connected: boolean;
  ytdlpAvailable: boolean;
  ffmpegAvailable: boolean;
}

/** Whether LinuxDM is connected and whether yt-dlp/ffmpeg are installed. Cached; pings when stale. */
async function hostCapabilities(): Promise<HostCapabilities> {
  const data = await chrome.storage.session.get(YTDLP_KEY).catch(() => ({}) as Record<string, unknown>);
  const cached = data[YTDLP_KEY] as
    | { connected?: boolean; available: boolean; ffmpegAvailable?: boolean; at: number }
    | undefined;
  const maxAge = cached?.connected === false ? HOST_DISCONNECTED_CACHE_MS : YTDLP_CACHE_MS;
  if (cached && Date.now() - cached.at < maxAge) {
    return {
      connected: cached.connected ?? true,
      ytdlpAvailable: Boolean(cached.available),
      ffmpegAvailable: cached.ffmpegAvailable ?? true,
    };
  }
  const conn = await checkHostConnection();
  if (conn.status !== "connected") {
    return { connected: false, ytdlpAvailable: false, ffmpegAvailable: false };
  }
  const fresh = (await chrome.storage.session.get(YTDLP_KEY).catch(() => ({}) as Record<string, unknown>))[
    YTDLP_KEY
  ] as { available: boolean; ffmpegAvailable?: boolean } | undefined;
  return {
    connected: true,
    ytdlpAvailable: Boolean(fresh?.available),
    ffmpegAvailable: fresh?.ffmpegAvailable ?? true,
  };
}

async function checkHostConnection(): Promise<HostConnectionState> {
  const { response, errorText } = await sendToNativeHost({
    v: PROTOCOL_VERSION,
    type: "ping",
  });

  if (response?.ok) {
    await updateBadge(true);
    await chrome.storage.session
      .set({
        [YTDLP_KEY]: {
          connected: true,
          available: Boolean(response.ytdlpAvailable),
          ffmpegAvailable: response.ffmpegAvailable ?? true,
          at: Date.now(),
        },
      })
      .catch(() => {});
    return {
      status: "connected",
      appVersion: response.appVersion ?? "1.0.0",
      speedBps: response.speedBps ?? 0,
      activeCount: response.activeCount ?? 0,
    };
  }

  await updateBadge(false);
  await chrome.storage.session
    .set({ [YTDLP_KEY]: { connected: false, available: false, at: Date.now() } })
    .catch(() => {});
  const detail = response?.message || errorText || "Unknown native host error";
  const lower = detail.toLowerCase();
  if (lower.includes("forbidden")) {
    return {
      status: "host_access_forbidden",
      detail,
      extensionId: chrome.runtime.id,
    };
  }
  if (
    lower.includes("not found") ||
    lower.includes("not installed") ||
    lower.includes("no such file")
  ) {
    return { status: "host_not_installed", detail };
  }
  return { status: "app_not_running", detail };
}

async function updateBadge(connected: boolean): Promise<void> {
  const rules = await loadRules();
  if (!rules.enabled) {
    await chrome.action.setBadgeText({ text: "OFF" });
    await chrome.action.setBadgeBackgroundColor({ color: "#64748b" });
    return;
  }
  if (!connected) {
    await chrome.action.setBadgeText({ text: "!" });
    await chrome.action.setBadgeBackgroundColor({ color: "#dc2626" });
    return;
  }
  await chrome.action.setBadgeText({ text: "" });
}

async function showFallbackHelpOnce(): Promise<void> {
  const already = await hasShownFallbackNotice();
  if (already) return;
  await markFallbackNoticeShown();
  await chrome.notifications.create("linuxdm-fallback-help", {
    type: "basic",
    iconUrl: chrome.runtime.getURL("icons/icon-128.png"),
    title: "LinuxDM Not Reachable — Downloaded in Browser",
    message:
      "Your download continued normally in the browser. Open LinuxDM Settings -> Browser Integration to install or repair the native messaging host.",
  });
}

async function notifyUser(title: string, message: string, tabId?: number): Promise<void> {
  if (tabId !== undefined) {
    try {
      await chrome.tabs.sendMessage(tabId, { type: "LINUXDM_TOAST", title, message }, { frameId: 0 });
      return;
    } catch {
      // Fallback to browser notification if content script isn't loaded on this page
    }
  }
  await chrome.notifications.create(`linuxdm-info-${Date.now()}`, {
    type: "basic",
    iconUrl: chrome.runtime.getURL("icons/icon-128.png"),
    title,
    message,
  });
}

// ---------------------------------------------------------------------------------------
// EXT-11: media detection. Watch network responses AND MAIN-world frame hooks for HLS/DASH
// manifests (including disguised/obfuscated URLs inside cross-origin iframes) and video/audio
// files, remember them per tab in session storage, and offer them in the popup and floating
// player button.
// ---------------------------------------------------------------------------------------

interface TabMedia {
  items: DetectedMedia[];
  /** Variant/rendition playlists of a master playlist already listed. */
  hidden: string[];
  /** Last known top-frame URL (without #fragment) so hash-only edits don't clear media. */
  baseUrl?: string;
  /** True when any sub-frame reported an active/visible <video> element. */
  hasFrameVideo?: boolean;
  /** Instant YouTube format info parsed from the tab's own playerResponse. */
  youtubeStream?: { videoId: string; stream: StreamInfo };
}

interface CapturedRequestMeta {
  referrer?: string;
  headers: Record<string, string>;
}

const MEDIA_KEY = "tabMedia";
const MAX_MEDIA_PER_TAB = 40;
const MAX_HIDDEN_PER_TAB = 500;
const WARM_DEDUP_MS = 2 * 60 * 1000;
let mediaLoad: Promise<Record<string, TabMedia>> | null = null;
let mediaWrite: Promise<void> = Promise.resolve();
/** requestId -> referrer + forwardable request headers captured in onSendHeaders */
const requestMetaById = new Map<string, CapturedRequestMeta>();
/** `${tabId}:${url}` -> timestamp of recent warm_stream request */
const warmedStreams = new Map<string, number>();

function stripHash(url: string): string {
  const hashIdx = url.indexOf("#");
  return hashIdx >= 0 ? url.slice(0, hashIdx) : url;
}

async function mediaState(): Promise<Record<string, TabMedia>> {
  mediaLoad ??= (async () => {
    try {
      const data = await chrome.storage.session.get(MEDIA_KEY);
      return (data[MEDIA_KEY] as Record<string, TabMedia> | undefined) ?? {};
    } catch {
      return {};
    }
  })();
  return await mediaLoad;
}

function persistMedia(state: Record<string, TabMedia>): void {
  mediaWrite = mediaWrite
    .then(() => chrome.storage.session.set({ [MEDIA_KEY]: state }))
    .catch(() => {});
}

async function getTabMedia(tabId: number): Promise<DetectedMedia[]> {
  const state = await mediaState();
  return sortMedia(state[tabId]?.items ?? []);
}

async function getTabHasFrameVideo(tabId: number): Promise<boolean> {
  const state = await mediaState();
  return Boolean(state[tabId]?.hasFrameVideo);
}

async function getTabYoutubeStream(tabId: number, pageUrl?: string): Promise<StreamInfo | undefined> {
  const state = await mediaState();
  const cached = state[tabId]?.youtubeStream;
  if (!cached) return undefined;
  const targetUrl = pageUrl ?? (await chrome.tabs.get(tabId).catch(() => undefined))?.url;
  const vid = extractYoutubeVideoId(targetUrl);
  if (!vid || cached.videoId !== vid) return undefined;
  return cached.stream;
}

async function recordYoutubePlayerResponse(
  tabId: number,
  pageUrl: string,
  raw: unknown,
): Promise<void> {
  const caps = await hostCapabilities();
  const parsed = parseYoutubePlayerResponse(raw, pageUrl, caps.ffmpegAvailable);
  if (!parsed) return;
  const state = await mediaState();
  const entry = (state[tabId] ??= { items: [], hidden: [] });
  entry.baseUrl = stripHash(pageUrl);
  entry.youtubeStream = parsed;
  persistMedia(state);
}

async function updateTabMedia(
  tabId: number,
  change: (t: TabMedia) => boolean | void,
): Promise<void> {
  const state = await mediaState();
  const entry = (state[tabId] ??= { items: [], hidden: [] });
  const beforeLen = entry.items.length;
  const beforeVideo = Boolean(entry.hasFrameVideo);
  const explicitlyChanged = change(entry) === true;
  const hidden = new Set(entry.hidden);
  entry.items = entry.items.filter((m) => !hidden.has(m.url)).slice(-MAX_MEDIA_PER_TAB);
  entry.hidden = entry.hidden.slice(-MAX_HIDDEN_PER_TAB);
  persistMedia(state);
  if (
    explicitlyChanged ||
    entry.items.length !== beforeLen ||
    Boolean(entry.hasFrameVideo) !== beforeVideo
  ) {
    await announceTabMedia(tabId, entry.items.length, Boolean(entry.hasFrameVideo));
  }
}

async function clearTabMedia(tabId: number, nextBaseUrl?: string): Promise<void> {
  const state = await mediaState();
  const prev = state[tabId];
  if (!prev) {
    if (nextBaseUrl) {
      state[tabId] = { items: [], hidden: [], baseUrl: nextBaseUrl };
      persistMedia(state);
    }
    return;
  }
  if (nextBaseUrl && prev.baseUrl === nextBaseUrl) {
    return;
  }
  if (nextBaseUrl) {
    const nextVid = extractYoutubeVideoId(nextBaseUrl);
    const keepYt =
      nextVid && prev.youtubeStream?.videoId === nextVid ? prev.youtubeStream : undefined;
    state[tabId] = { items: [], hidden: [], baseUrl: nextBaseUrl, youtubeStream: keepYt };
  } else {
    delete state[tabId];
  }
  persistMedia(state);
  await announceTabMedia(tabId, 0, false);
}

async function announceTabMedia(
  tabId: number,
  count: number,
  hasFrameVideo = false,
): Promise<void> {
  try {
    await chrome.action.setBadgeText({ tabId, text: count > 0 ? String(count) : "" });
    if (count > 0) await chrome.action.setBadgeBackgroundColor({ tabId, color: "#2563eb" });
  } catch {
    // tab may be gone
  }
  const rules = await loadRules();
  const caps = rules.enabled ? await hostCapabilities() : { connected: false, ytdlpAvailable: false };
  try {
    await chrome.tabs.sendMessage(
      tabId,
      {
        type: "LINUXDM_MEDIA_UPDATED",
        count,
        hasFrameVideo,
        showButton: rules.enabled && rules.showVideoButton,
        pageExtraction: rules.enabled && caps.ytdlpAvailable,
        canInstallYtdlp: rules.enabled && caps.connected && !caps.ytdlpAvailable,
      },
      { frameId: 0 },
    );
  } catch {
    // top-frame content script may not be ready yet
  }
}

/** Fetch a newly seen HLS playlist; if it is a master playlist, hide its child playlists. */
async function inspectHlsPlaylist(tabId: number, url: string): Promise<void> {
  try {
    const resp = await fetch(url, { credentials: "include" });
    if (!resp.ok) return;
    const text = (await resp.text()).slice(0, 2_000_000);
    const children = hlsMasterChildren(text, resp.url || url);
    if (!children?.length) return;
    await updateTabMedia(tabId, (t) => {
      t.hidden.push(...children.filter((c) => c !== url));
      return true;
    });
  } catch {
    // Not fatal: the variant playlist simply stays listed.
  }
}

async function recordDetectedMedia(
  tabId: number,
  entryData: {
    url: string;
    kind: MediaKind;
    mime?: string;
    size?: number;
    referrer?: string;
    headers: Record<string, string>;
    children?: string[];
  },
): Promise<void> {
  const rules = await loadRules();
  if (!rules.detectMedia) return;

  const tab = await chrome.tabs.get(tabId).catch(() => undefined);
  if (tab?.url) {
    try {
      if (hostMatchesList(new URL(tab.url).hostname, rules.blockSites)) return;
    } catch {
      // ignore
    }
  }

  let isNew = false;
  await updateTabMedia(tabId, (t) => {
    if (tab?.url && !t.baseUrl) {
      t.baseUrl = stripHash(tab.url);
    }
    if (entryData.children?.length) {
      t.hidden.push(...entryData.children.filter((c) => c !== entryData.url));
    }
    if (t.hidden.includes(entryData.url)) return false;

    const existing = t.items.find((m) => m.url === entryData.url);
    if (existing) {
      let updated = false;
      // Upgrade a "file" guess to a confirmed "hls"/"dash" manifest if the hook saw #EXTM3U / <MPD
      if (existing.kind === "file" && entryData.kind !== "file") {
        existing.kind = entryData.kind;
        updated = true;
      }
      if (entryData.size && !existing.size) {
        existing.size = entryData.size;
        updated = true;
      }
      if (entryData.referrer && (!existing.referrer || existing.referrer === tab?.url)) {
        existing.referrer = entryData.referrer;
        updated = true;
      }
      if (Object.keys(entryData.headers).length) {
        existing.headers = { ...existing.headers, ...entryData.headers };
        updated = true;
      }
      return updated || Boolean(entryData.children?.length);
    }

    isNew = true;
    t.items.push({
      url: entryData.url,
      kind: entryData.kind,
      mime: entryData.mime,
      size: entryData.kind === "file" ? entryData.size : undefined,
      referrer: entryData.referrer || tab?.url,
      pageUrl: tab?.url,
      pageTitle: tab?.title,
      headers: entryData.headers,
      detectedAt: Date.now(),
    });
    return true;
  });

  if (isNew && entryData.kind === "hls" && !entryData.children?.length) {
    await inspectHlsPlaylist(tabId, entryData.url);
  }
}

async function handleMediaResponse(
  details: chrome.webRequest.WebResponseHeadersDetails,
  meta: CapturedRequestMeta | undefined,
): Promise<void> {
  const contentType = headerValue(details.responseHeaders, "content-type");
  const size = responseSize(details.responseHeaders);
  const kind = classifyMediaResponse(details.url, contentType, size, details.type);
  if (!kind) return;

  const reqHeaders = { ...(meta?.headers ?? {}) };
  // Preserve Origin from initiator if browser didn't expose it in requestHeaders
  const initiator = details.initiator;
  if (initiator && initiator.startsWith("http") && !reqHeaders.Origin && !reqHeaders.origin) {
    try {
      if (new URL(details.url).origin !== new URL(initiator).origin) {
        reqHeaders.Origin = new URL(initiator).origin;
      }
    } catch {
      // ignore
    }
  }

  await recordDetectedMedia(details.tabId, {
    url: details.url,
    kind,
    mime: contentType?.split(";")[0].trim(),
    size,
    referrer: meta?.referrer || (initiator?.startsWith("http") ? `${initiator}/` : undefined),
    headers: reqHeaders,
  });
}

const MEDIA_REQUEST_FILTER: chrome.webRequest.RequestFilter = {
  urls: ["http://*/*", "https://*/*"],
  types: ["xmlhttprequest", "media", "other"],
};

function sendHeadersExtraInfo(): string[] {
  const spec = ["requestHeaders"];
  // Chrome hides Origin/Referer/Authorization-like headers unless "extraHeaders" is asked
  // for; Firefox has no such option and rejects it.
  const extra = (chrome.webRequest as unknown as { OnSendHeadersOptions?: { EXTRA_HEADERS?: string } })
    .OnSendHeadersOptions?.EXTRA_HEADERS;
  if (extra) spec.push(extra);
  return spec;
}

chrome.webRequest.onSendHeaders.addListener(
  (details) => {
    if (details.tabId < 0) return;
    const referrer = headerValue(details.requestHeaders, "referer");
    const headers = forwardableHeaders(details.requestHeaders);
    requestMetaById.set(details.requestId, { referrer, headers });
    if (requestMetaById.size > 500) {
      const oldest = requestMetaById.keys().next().value;
      if (oldest !== undefined) requestMetaById.delete(oldest);
    }
  },
  MEDIA_REQUEST_FILTER,
  sendHeadersExtraInfo() as Parameters<typeof chrome.webRequest.onSendHeaders.addListener>[2],
);

chrome.webRequest.onHeadersReceived.addListener(
  (details) => {
    const meta = requestMetaById.get(details.requestId);
    requestMetaById.delete(details.requestId);
    // Our own playlist fetches have tabId -1 and are ignored here.
    if (details.tabId < 0) return;
    if (details.statusCode !== 200 && details.statusCode !== 206) return;
    void handleMediaResponse(details, meta);
  },
  MEDIA_REQUEST_FILTER,
  ["responseHeaders"],
);

chrome.webRequest.onErrorOccurred.addListener(
  (details) => {
    requestMetaById.delete(details.requestId);
  },
  MEDIA_REQUEST_FILTER,
);

chrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
  // A new page (or SPA route) brings new media; ignore hash-only changes (#server-2).
  if (changeInfo.url) void clearTabMedia(tabId, stripHash(changeInfo.url));
});

chrome.tabs.onRemoved.addListener((tabId) => {
  void clearTabMedia(tabId);
});

async function findTabMedia(tabId: number, url: string): Promise<DetectedMedia | undefined> {
  return (await getTabMedia(tabId)).find((m) => m.url === url);
}

/** Page context to send along with a media URL: exact iframe/page referrer, cookies, headers, title. */
async function mediaRequestContext(tabId: number, mediaUrl: string) {
  const item = await findTabMedia(tabId, mediaUrl);
  const tab = await chrome.tabs.get(tabId).catch(() => undefined);
  const pageUrl = tab?.url ?? item?.pageUrl;
  const referrer = item?.referrer ?? pageUrl;
  return {
    item,
    pageUrl,
    referrer,
    pageTitle: tab?.title ?? item?.pageTitle,
    cookies: await getCookieHeaderForUrl(mediaUrl),
    headers: {
      "Accept-Language": navigator.language || "en-US",
      ...(item?.headers ?? {}),
    },
  };
}

async function installYtdlpForTab(
  tabId?: number,
): Promise<{ ok: boolean; version?: string; error?: string }> {
  const { response, errorText } = await sendToNativeHost({
    v: PROTOCOL_VERSION,
    type: "install_ytdlp",
  });
  if (response?.ok) {
    await updateBadge(true);
    await chrome.storage.session
      .set({ [YTDLP_KEY]: { connected: true, available: true, at: Date.now() } })
      .catch(() => {});
    if (tabId !== undefined) {
      const [items, hasFrameVideo] = await Promise.all([
        getTabMedia(tabId),
        getTabHasFrameVideo(tabId),
      ]);
      await announceTabMedia(tabId, items.length, hasFrameVideo);
    }
    return { ok: true, version: response.message };
  }
  if (!response) {
    await updateBadge(false);
    return { ok: false, error: "LinuxDM is not reachable. Check the toolbar popup for setup help." };
  }
  return { ok: false, error: response.message || errorText || "Could not install yt-dlp." };
}

async function warmStreamForTab(tabId: number, url: string): Promise<void> {
  if (!isCapturableScheme(url)) return;
  const key = `${tabId}:${stripHash(url)}`;
  const now = Date.now();
  const prev = warmedStreams.get(key);
  if (prev && now - prev < WARM_DEDUP_MS) return;
  warmedStreams.set(key, now);
  if (warmedStreams.size > 100) {
    const oldest = warmedStreams.keys().next().value;
    if (oldest !== undefined) warmedStreams.delete(oldest);
  }
  const caps = await hostCapabilities();
  if (!caps.connected || !caps.ytdlpAvailable) return;
  const ctx = await mediaRequestContext(tabId, url);
  await sendToNativeHost({
    v: PROTOCOL_VERSION,
    type: "warm_stream",
    url,
    referrer: ctx.referrer,
    cookies: ctx.cookies,
    userAgent: navigator.userAgent,
    headers: ctx.headers,
  });
}

async function probeStreamForTab(
  tabId: number,
  url: string,
): Promise<{ ok: boolean; stream?: NativeResponse["stream"]; error?: string }> {
  // Fast path for YouTube: return qualities parsed from the tab's own playerResponse
  // immediately (<20ms) while warming yt-dlp in the background for fast download start.
  const ytVid = extractYoutubeVideoId(url);
  if (ytVid) {
    const [ytStream, caps] = await Promise.all([
      getTabYoutubeStream(tabId, url),
      hostCapabilities(),
    ]);
    if (ytStream && caps.connected && caps.ytdlpAvailable) {
      void warmStreamForTab(tabId, url);
      return { ok: true, stream: ytStream };
    }
  }

  const ctx = await mediaRequestContext(tabId, url);
  const kind = ctx.item?.kind === "hls" || ctx.item?.kind === "dash" ? ctx.item.kind : undefined;
  const { response, errorText } = await sendToNativeHost({
    v: PROTOCOL_VERSION,
    type: "probe_stream",
    url,
    kind,
    referrer: ctx.referrer,
    cookies: ctx.cookies,
    userAgent: navigator.userAgent,
    headers: ctx.headers,
  });
  if (response?.ok && response.stream) {
    await updateBadge(true);
    return { ok: true, stream: response.stream };
  }
  if (!response) {
    await updateBadge(false);
    return { ok: false, error: "LinuxDM is not reachable. Check the toolbar popup for setup help." };
  }
  return { ok: false, error: response.message || errorText || "Could not read the stream" };
}

async function downloadMediaForTab(
  tabId: number,
  url: string,
  stream: StreamSpec | undefined,
  title?: string,
): Promise<{ ok: boolean; error?: string }> {
  const rules = await loadRules();
  const ctx = await mediaRequestContext(tabId, url);
  const kind = ctx.item?.kind;
  const isStream = Boolean(stream) || kind === "hls" || kind === "dash";
  const payload: NativeAddDownloadMessage = {
    v: PROTOCOL_VERSION,
    type: "add_download",
    id: `media-${Date.now()}`,
    url,
    referrer: ctx.referrer,
    pageUrl: ctx.pageUrl,
    pageTitle: title || ctx.pageTitle,
    // Streams are named after the video/page; LinuxDM appends the quality.
    filename: isStream ? title || ctx.pageTitle : undefined,
    fileSize: isStream ? undefined : ctx.item?.size,
    mime: isStream ? undefined : ctx.item?.mime,
    cookies: ctx.cookies,
    userAgent: navigator.userAgent,
    headers: ctx.headers,
    silent: rules.silentMode,
    stream:
      stream ??
      (kind === "hls" || kind === "dash"
        ? { kind, video_id: null, audio_id: null, label: null }
        : undefined),
  };
  const { response } = await sendToNativeHost(payload);
  if (response?.ok) {
    await updateBadge(true);
    return { ok: true };
  }
  if (!response) {
    await updateBadge(false);
    await showFallbackHelpOnce();
    return { ok: false, error: "LinuxDM is not reachable. Check the toolbar popup for setup help." };
  }
  return { ok: false, error: response.message || "LinuxDM rejected the download" };
}

// Lifecycle: install/startup
chrome.runtime.onInstalled.addListener(async () => {
  await registerContextMenus();
  await checkHostConnection();
});

chrome.runtime.onStartup.addListener(async () => {
  await registerContextMenus();
  await checkHostConnection();
});

// EXT-02, EXT-03, EXT-04, EXT-05, EXT-06: Catch browser downloads and hand off to LinuxDM
chrome.downloads.onDeterminingFilename.addListener((item, suggest) => {
  (async () => {
    try {
      const rules = await loadRules();
      const altActive = await isAltBypassRecent();
      const effectiveUrl = item.finalUrl || item.url;
      const decision = shouldCaptureDownload(
        {
          url: item.url,
          finalUrl: item.finalUrl,
          filename: item.filename,
          mime: item.mime,
          fileSize: item.fileSize > 0 ? item.fileSize : undefined,
          referrer: item.referrer || undefined,
        },
        rules,
        altActive,
      );

      if (!decision.capture) {
        suggest();
        return;
      }

      const [activeTab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
      const cookies = await getCookieHeaderForUrl(effectiveUrl);

      const payload: NativeAddDownloadMessage = {
        v: PROTOCOL_VERSION,
        type: "add_download",
        id: `ext-${item.id}-${Date.now()}`,
        url: item.url,
        finalUrl: item.finalUrl || undefined,
        referrer: item.referrer || activeTab?.url || undefined,
        pageUrl: activeTab?.url || undefined,
        pageTitle: activeTab?.title || undefined,
        filename: item.filename || undefined,
        fileSize: item.fileSize > 0 ? item.fileSize : undefined,
        mime: item.mime || undefined,
        cookies,
        userAgent: navigator.userAgent,
        headers: {
          "Accept-Language": navigator.language || "en-US",
        },
        silent: rules.silentMode,
      };

      const { response } = await sendToNativeHost(payload);
      if (response?.ok) {
        await updateBadge(true);
        try {
          await chrome.downloads.cancel(item.id);
          await chrome.downloads.erase({ id: item.id });
        } catch {
          // Download may already be cancelled
        }
        suggest();
        return;
      }

      await updateBadge(false);
      await showFallbackHelpOnce();
      suggest();
    } catch {
      suggest();
    }
  })();
  return true;
});

// EXT-07 & EXT-10: Context menu actions with user confirmation feedback
chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  const rules = await loadRules();

  if (info.menuItemId === MENU_DOWNLOAD_ITEM) {
    const targetUrl = info.linkUrl || info.srcUrl;
    if (
      tab?.id !== undefined &&
      (info.mediaType === "video" || info.mediaType === "audio") &&
      (!targetUrl || !isCapturableScheme(targetUrl)) &&
      ((await getTabMedia(tab.id)).length > 0 || (await hostCapabilities()).connected)
    ) {
      await chrome.tabs
        .sendMessage(tab.id, { type: "LINUXDM_OPEN_MEDIA_PANEL" }, { frameId: 0 })
        .catch(() => {});
      return;
    }
    if (!targetUrl || !isCapturableScheme(targetUrl)) {
      await notifyUser("LinuxDM", "This link scheme cannot be downloaded by LinuxDM.", tab?.id);
      return;
    }

    const cookies = await getCookieHeaderForUrl(targetUrl);
    const payload: NativeAddDownloadMessage = {
      v: PROTOCOL_VERSION,
      type: "add_download",
      id: `ctx-${Date.now()}`,
      url: targetUrl,
      referrer: info.frameUrl || info.pageUrl || tab?.url || undefined,
      pageUrl: info.pageUrl || tab?.url || undefined,
      pageTitle: tab?.title || undefined,
      cookies,
      userAgent: navigator.userAgent,
      headers: { "Accept-Language": navigator.language || "en-US" },
      silent: rules.silentMode,
    };

    const { response } = await sendToNativeHost(payload);
    if (response?.ok) {
      await updateBadge(true);
      await notifyUser("Sent to LinuxDM", "Download handed off to LinuxDM.", tab?.id);
    } else {
      await updateBadge(false);
      await showFallbackHelpOnce();
      await notifyUser(
        "LinuxDM Unavailable",
        "Could not reach LinuxDM host. Check LinuxDM Browser Integration settings.",
        tab?.id,
      );
    }
    return;
  }

  if (info.menuItemId === MENU_DOWNLOAD_ALL && tab?.id !== undefined) {
    try {
      const result = (await chrome.tabs.sendMessage(
        tab.id,
        { type: "LINUXDM_COLLECT_LINKS" },
        { frameId: 0 },
      )) as { items?: { url: string; text?: string; filename?: string }[] } | undefined;

      const items = (result?.items ?? []).filter((it) => isCapturableScheme(it.url));
      if (items.length === 0) {
        await notifyUser("LinuxDM", "No downloadable HTTP/HTTPS links found on this page.", tab.id);
        return;
      }

      const cookiesByOrigin: Record<string, string> = {};
      const origins = new Set<string>();
      for (const it of items) {
        try {
          origins.add(new URL(it.url).origin);
        } catch {
          // ignore
        }
      }
      for (const origin of origins) {
        const c = await getCookieHeaderForUrl(origin);
        if (c) cookiesByOrigin[origin] = c;
      }

      const batchPayload: NativeAddBatchMessage = {
        v: PROTOCOL_VERSION,
        type: "add_batch",
        pageUrl: tab.url || info.pageUrl || undefined,
        items,
        cookiesByOrigin,
        userAgent: navigator.userAgent,
      };

      const { response } = await sendToNativeHost(batchPayload);
      if (response?.ok) {
        await updateBadge(true);
        await notifyUser(
          "Batch Sent to LinuxDM",
          `Opened batch picker with ${items.length} link(s).`,
          tab.id,
        );
      } else {
        await updateBadge(false);
        await showFallbackHelpOnce();
      }
    } catch {
      await notifyUser(
        "LinuxDM",
        "Reload the page before using 'Download all links on this page'.",
        tab.id,
      );
    }
  }
});

// Internal messages from popup, options page, and content scripts (top frame + iframes)
chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  (async () => {
    try {
      if (message?.type === "LINUXDM_ALT_CLICK") {
        await recordAltKeyClick();
        sendResponse({ ok: true });
        return;
      }
      if (message?.type === "LINUXDM_REPORT_YT_PLAYER") {
        const tabId = sender.tab?.id;
        const pageUrl =
          typeof message.pageUrl === "string" ? message.pageUrl : sender.tab?.url;
        if (tabId !== undefined && pageUrl && message.data && typeof message.data === "object") {
          await recordYoutubePlayerResponse(tabId, pageUrl, message.data);
        }
        sendResponse({ ok: true });
        return;
      }
      if (message?.type === "LINUXDM_WARM_STREAM") {
        const tabId: number | undefined = message.tabId ?? sender.tab?.id;
        if (tabId !== undefined && typeof message.url === "string") {
          void warmStreamForTab(tabId, message.url);
        }
        sendResponse({ ok: true });
        return;
      }
      if (message?.type === "LINUXDM_REPORT_MEDIA") {
        const tabId = sender.tab?.id;
        if (tabId !== undefined && typeof message.url === "string" && isCapturableScheme(message.url)) {
          const kind: MediaKind =
            message.kind === "hls" || message.kind === "dash" ? message.kind : "file";
          await recordDetectedMedia(tabId, {
            url: message.url,
            kind,
            mime: typeof message.mime === "string" ? message.mime : undefined,
            referrer: typeof message.referrer === "string" ? message.referrer : sender.url,
            headers:
              message.headers && typeof message.headers === "object"
                ? (message.headers as Record<string, string>)
                : {},
            children: Array.isArray(message.children)
              ? (message.children as unknown[]).filter((x): x is string => typeof x === "string")
              : undefined,
          });
        }
        sendResponse({ ok: true });
        return;
      }
      if (message?.type === "LINUXDM_FRAME_VIDEO_STATE") {
        const tabId = sender.tab?.id;
        if (tabId !== undefined && message.hasVideo) {
          await updateTabMedia(tabId, (t) => {
            if (t.hasFrameVideo) return false;
            t.hasFrameVideo = true;
            return true;
          });
        }
        sendResponse({ ok: true });
        return;
      }
      if (message?.type === "LINUXDM_GET_STATUS") {
        const [rules, connection] = await Promise.all([loadRules(), checkHostConnection()]);
        sendResponse({ ok: true, rules, connection });
        return;
      }
      if (message?.type === "LINUXDM_TOGGLE_ENABLED") {
        const rules = await loadRules();
        rules.enabled = Boolean(message.enabled);
        await saveRules(rules);
        const conn = await checkHostConnection();
        sendResponse({ ok: true, rules, connection: conn });
        return;
      }
      if (message?.type === "LINUXDM_GET_TAB_MEDIA") {
        const tabId: number | undefined = message.tabId ?? sender.tab?.id;
        const rules = await loadRules();
        const [items, hasFrameVideo, youtubeStream, caps] = await Promise.all([
          tabId === undefined ? Promise.resolve([]) : getTabMedia(tabId),
          tabId === undefined ? Promise.resolve(false) : getTabHasFrameVideo(tabId),
          tabId === undefined ? Promise.resolve(undefined) : getTabYoutubeStream(tabId),
          rules.enabled
            ? hostCapabilities()
            : Promise.resolve({ connected: false, ytdlpAvailable: false, ffmpegAvailable: false }),
        ]);
        sendResponse({
          ok: true,
          items,
          hasFrameVideo,
          youtubeStream: rules.enabled && caps.ytdlpAvailable ? youtubeStream : undefined,
          showButton: rules.enabled && rules.showVideoButton,
          pageExtraction: rules.enabled && caps.ytdlpAvailable,
          canInstallYtdlp: rules.enabled && caps.connected && !caps.ytdlpAvailable,
        });
        return;
      }
      if (message?.type === "LINUXDM_INSTALL_YTDLP") {
        const tabId: number | undefined = message.tabId ?? sender.tab?.id;
        sendResponse(await installYtdlpForTab(tabId));
        return;
      }
      if (message?.type === "LINUXDM_PROBE_STREAM") {
        const tabId: number | undefined = message.tabId ?? sender.tab?.id;
        if (tabId === undefined || typeof message.url !== "string") {
          sendResponse({ ok: false, error: "No tab" });
          return;
        }
        sendResponse(await probeStreamForTab(tabId, message.url));
        return;
      }
      if (message?.type === "LINUXDM_DOWNLOAD_MEDIA") {
        const tabId: number | undefined = message.tabId ?? sender.tab?.id;
        if (tabId === undefined || typeof message.url !== "string") {
          sendResponse({ ok: false, error: "No tab" });
          return;
        }
        sendResponse(
          await downloadMediaForTab(
            tabId,
            message.url,
            message.stream as StreamSpec | undefined,
            typeof message.title === "string" ? message.title : undefined,
          ),
        );
        return;
      }
      if (message?.type === "LINUXDM_RULES_UPDATED") {
        const conn = await checkHostConnection();
        sendResponse({ ok: true, connection: conn });
        return;
      }
      sendResponse({ ok: false });
    } catch (err) {
      sendResponse({ ok: false, error: String(err) });
    }
  })();
  return true;
});
