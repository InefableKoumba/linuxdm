import {
  classifyMediaResponse,
  forwardableHeaders,
  headerValue,
  hlsMasterChildren,
  responseSize,
  sortMedia,
  type DetectedMedia,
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
  type NativePingMessage,
  type NativeProbeStreamMessage,
  type NativeResponse,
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
    | NativeProbeStreamMessage,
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

/** Whether the app can read videos from web pages (yt-dlp installed). Cached; pings when stale. */
async function pageExtractionAvailable(): Promise<boolean> {
  const data = await chrome.storage.session.get(YTDLP_KEY).catch(() => ({}) as Record<string, unknown>);
  const cached = data[YTDLP_KEY] as { available: boolean; at: number } | undefined;
  if (cached && Date.now() - cached.at < YTDLP_CACHE_MS) return cached.available;
  const conn = await checkHostConnection();
  if (conn.status !== "connected") return false;
  const fresh = (await chrome.storage.session.get(YTDLP_KEY))[YTDLP_KEY] as { available: boolean } | undefined;
  return Boolean(fresh?.available);
}

async function checkHostConnection(): Promise<HostConnectionState> {
  const { response, errorText } = await sendToNativeHost({
    v: PROTOCOL_VERSION,
    type: "ping",
  });

  if (response?.ok) {
    await updateBadge(true);
    await chrome.storage.session
      .set({ [YTDLP_KEY]: { available: Boolean(response.ytdlpAvailable), at: Date.now() } })
      .catch(() => {});
    return {
      status: "connected",
      appVersion: response.appVersion ?? "1.0.0",
      speedBps: response.speedBps ?? 0,
      activeCount: response.activeCount ?? 0,
    };
  }

  await updateBadge(false);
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
      await chrome.tabs.sendMessage(tabId, { type: "LINUXDM_TOAST", title, message });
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
// EXT-11: media detection. Watch network responses for HLS/DASH manifests and video/audio
// files, remember them per tab (in session storage, since the service worker can be
// stopped at any time), and offer them in the popup and over the page's video player.
// ---------------------------------------------------------------------------------------

interface TabMedia {
  items: DetectedMedia[];
  /** Variant/rendition playlists of a master playlist already listed. */
  hidden: string[];
}

const MEDIA_KEY = "tabMedia";
const MAX_MEDIA_PER_TAB = 40;
const MAX_HIDDEN_PER_TAB = 500;
let mediaLoad: Promise<Record<string, TabMedia>> | null = null;
let mediaWrite: Promise<void> = Promise.resolve();
/** requestId -> forwardable request headers of likely manifest requests */
const manifestRequestHeaders = new Map<string, Record<string, string>>();

function mediaState(): Promise<Record<string, TabMedia>> {
  mediaLoad ??= chrome.storage.session
    .get(MEDIA_KEY)
    .then((d) => (d[MEDIA_KEY] as Record<string, TabMedia> | undefined) ?? {})
    .catch(() => ({}));
  return mediaLoad;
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

async function updateTabMedia(tabId: number, change: (t: TabMedia) => void): Promise<void> {
  const state = await mediaState();
  const entry = (state[tabId] ??= { items: [], hidden: [] });
  const before = entry.items.length;
  change(entry);
  const hidden = new Set(entry.hidden);
  entry.items = entry.items.filter((m) => !hidden.has(m.url)).slice(-MAX_MEDIA_PER_TAB);
  entry.hidden = entry.hidden.slice(-MAX_HIDDEN_PER_TAB);
  persistMedia(state);
  if (entry.items.length !== before) {
    await announceTabMedia(tabId, entry.items.length);
  }
}

async function clearTabMedia(tabId: number): Promise<void> {
  const state = await mediaState();
  if (!state[tabId]) return;
  delete state[tabId];
  persistMedia(state);
  await announceTabMedia(tabId, 0);
}

async function announceTabMedia(tabId: number, count: number): Promise<void> {
  try {
    await chrome.action.setBadgeText({ tabId, text: count > 0 ? String(count) : "" });
    if (count > 0) await chrome.action.setBadgeBackgroundColor({ tabId, color: "#2563eb" });
  } catch {
    // tab may be gone
  }
  const rules = await loadRules();
  chrome.tabs
    .sendMessage(tabId, {
      type: "LINUXDM_MEDIA_UPDATED",
      count,
      showButton: rules.enabled && rules.showVideoButton,
      pageExtraction: rules.enabled && (await pageExtractionAvailable()),
    })
    .catch(() => {});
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
    });
  } catch {
    // Not fatal: the variant playlist simply stays listed.
  }
}

async function handleMediaResponse(
  details: chrome.webRequest.WebResponseHeadersDetails,
  requestHeaders: Record<string, string>,
): Promise<void> {
  const rules = await loadRules();
  if (!rules.detectMedia) return;
  const contentType = headerValue(details.responseHeaders, "content-type");
  const size = responseSize(details.responseHeaders);
  const kind = classifyMediaResponse(details.url, contentType, size);
  if (!kind) return;

  const tab = await chrome.tabs.get(details.tabId).catch(() => undefined);
  if (tab?.url) {
    try {
      if (hostMatchesList(new URL(tab.url).hostname, rules.blockSites)) return;
    } catch {
      // ignore
    }
  }

  let isNew = false;
  await updateTabMedia(details.tabId, (t) => {
    if (t.hidden.includes(details.url)) return;
    const existing = t.items.find((m) => m.url === details.url);
    if (existing) {
      existing.size = size ?? existing.size;
      if (Object.keys(requestHeaders).length) existing.headers = requestHeaders;
      return;
    }
    isNew = true;
    t.items.push({
      url: details.url,
      kind,
      mime: contentType?.split(";")[0].trim(),
      size: kind === "file" ? size : undefined,
      pageUrl: tab?.url,
      pageTitle: tab?.title,
      headers: requestHeaders,
      detectedAt: Date.now(),
    });
  });
  if (isNew && kind === "hls") {
    await inspectHlsPlaylist(details.tabId, details.url);
  }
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

const LIKELY_MANIFEST = /\.(m3u8|mpd)(?:[?#]|$)|manifest|playlist|master/i;

chrome.webRequest.onSendHeaders.addListener(
  (details) => {
    if (details.tabId < 0 || !LIKELY_MANIFEST.test(details.url)) return;
    manifestRequestHeaders.set(details.requestId, forwardableHeaders(details.requestHeaders));
    if (manifestRequestHeaders.size > 200) {
      const oldest = manifestRequestHeaders.keys().next().value;
      if (oldest !== undefined) manifestRequestHeaders.delete(oldest);
    }
  },
  MEDIA_REQUEST_FILTER,
  sendHeadersExtraInfo() as Parameters<typeof chrome.webRequest.onSendHeaders.addListener>[2],
);

chrome.webRequest.onHeadersReceived.addListener(
  (details) => {
    const headers = manifestRequestHeaders.get(details.requestId) ?? {};
    manifestRequestHeaders.delete(details.requestId);
    // Our own playlist fetches have tabId -1 and are ignored here.
    if (details.tabId < 0) return;
    if (details.statusCode !== 200 && details.statusCode !== 206) return;
    void handleMediaResponse(details, headers);
  },
  MEDIA_REQUEST_FILTER,
  ["responseHeaders"],
);

chrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
  // A new page (or SPA route) brings new media; drop what the old one had.
  if (changeInfo.url) void clearTabMedia(tabId);
});

chrome.tabs.onRemoved.addListener((tabId) => {
  void clearTabMedia(tabId);
});

async function findTabMedia(tabId: number, url: string): Promise<DetectedMedia | undefined> {
  return (await getTabMedia(tabId)).find((m) => m.url === url);
}

/** Page context to send along with a media URL: the page as referrer, its cookies and title. */
async function mediaRequestContext(tabId: number, mediaUrl: string) {
  const item = await findTabMedia(tabId, mediaUrl);
  const tab = await chrome.tabs.get(tabId).catch(() => undefined);
  const pageUrl = tab?.url ?? item?.pageUrl;
  return {
    item,
    pageUrl,
    pageTitle: tab?.title ?? item?.pageTitle,
    cookies: await getCookieHeaderForUrl(mediaUrl),
    headers: {
      "Accept-Language": navigator.language || "en-US",
      ...(item?.headers ?? {}),
    },
  };
}

async function probeStreamForTab(
  tabId: number,
  url: string,
): Promise<{ ok: boolean; stream?: NativeResponse["stream"]; error?: string }> {
  const ctx = await mediaRequestContext(tabId, url);
  const { response, errorText } = await sendToNativeHost({
    v: PROTOCOL_VERSION,
    type: "probe_stream",
    url,
    referrer: ctx.pageUrl,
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
    referrer: ctx.pageUrl,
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
// Uses onDeterminingFilename so we have final filename, MIME, size, and can cleanly
// cancel Chrome's download ONLY after LinuxDM acknowledges receipt (never losing a download).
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
        // Cancel and remove the browser download so LinuxDM owns it exclusively (AC-1)
        try {
          await chrome.downloads.cancel(item.id);
          await chrome.downloads.erase({ id: item.id });
        } catch {
          // Download may already be cancelled
        }
        suggest();
        return;
      }

      // EXT-06 / AC-2: Host unreachable -> let browser download normally + one-time notice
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
    // Streaming players use blob: sources; offer the stream LinuxDM saw on the network instead.
    if (
      tab?.id !== undefined &&
      (info.mediaType === "video" || info.mediaType === "audio") &&
      (!targetUrl || !isCapturableScheme(targetUrl)) &&
      ((await getTabMedia(tab.id)).length > 0 || (await pageExtractionAvailable()))
    ) {
      await chrome.tabs.sendMessage(tab.id, { type: "LINUXDM_OPEN_MEDIA_PANEL" }).catch(() => {});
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
      referrer: info.pageUrl || tab?.url || undefined,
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
      const result = (await chrome.tabs.sendMessage(tab.id, {
        type: "LINUXDM_COLLECT_LINKS",
      })) as { items?: { url: string; text?: string; filename?: string }[] } | undefined;

      const items = (result?.items ?? []).filter((it) => isCapturableScheme(it.url));
      if (items.length === 0) {
        await notifyUser("LinuxDM", "No downloadable HTTP/HTTPS links found on this page.", tab.id);
        return;
      }

      // Collect cookies per unique origin (EXT-05 / Appendix A)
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

// Internal messages from popup, options page, and content script
chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  (async () => {
    try {
      if (message?.type === "LINUXDM_ALT_CLICK") {
        await recordAltKeyClick();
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
        const tabId: number | undefined = message.tabId ?? _sender.tab?.id;
        const rules = await loadRules();
        sendResponse({
          ok: true,
          items: tabId === undefined ? [] : await getTabMedia(tabId),
          showButton: rules.enabled && rules.showVideoButton,
          pageExtraction: rules.enabled && (await pageExtractionAvailable()),
        });
        return;
      }
      if (message?.type === "LINUXDM_PROBE_STREAM") {
        const tabId: number | undefined = message.tabId ?? _sender.tab?.id;
        if (tabId === undefined || typeof message.url !== "string") {
          sendResponse({ ok: false, error: "No tab" });
          return;
        }
        sendResponse(await probeStreamForTab(tabId, message.url));
        return;
      }
      if (message?.type === "LINUXDM_DOWNLOAD_MEDIA") {
        const tabId: number | undefined = message.tabId ?? _sender.tab?.id;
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
