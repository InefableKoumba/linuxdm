// Content script for:
// 1. Tracking Alt+click modifier bypass (EXT-08)
// 2. Collecting page links for "Download all links" (EXT-10)
// 3. Showing lightweight confirmation toasts after context menu actions
// 4. EXT-11: a "Download video" button over the page's player, with a quality list
//
// This file is loaded as a classic content script: it must not import runtime code
// (type-only imports are fine).

import type { DetectedMedia } from "./shared/media";
import type { StreamInfo, StreamSpec } from "./shared/types";

document.addEventListener(
  "click",
  (event: MouseEvent) => {
    if (!event.altKey) return;
    const anchor = (event.target as Element | null)?.closest("a[href]");
    if (anchor) {
      chrome.runtime.sendMessage({ type: "LINUXDM_ALT_CLICK" }).catch(() => {});
    }
  },
  { capture: true, passive: true },
);

function collectPageLinks(): { url: string; text?: string; filename?: string }[] {
  const seen = new Set<string>();
  const items: { url: string; text?: string; filename?: string }[] = [];

  const pushUrl = (rawUrl: string | null | undefined, text?: string, downloadAttr?: string | null) => {
    if (!rawUrl) return;
    try {
      const resolved = new URL(rawUrl, document.baseURI).href;
      if (!resolved.startsWith("http://") && !resolved.startsWith("https://")) return;
      if (seen.has(resolved)) return;
      seen.add(resolved);
      items.push({
        url: resolved,
        text: text?.trim().slice(0, 140) || undefined,
        filename: downloadAttr?.trim() || undefined,
      });
    } catch {
      // ignore invalid URLs
    }
  };

  for (const a of document.querySelectorAll<HTMLAnchorElement>("a[href]")) {
    pushUrl(a.href, a.textContent || a.title || undefined, a.getAttribute("download"));
  }
  for (const media of document.querySelectorAll<HTMLMediaElement>("video[src], audio[src], source[src]")) {
    pushUrl(media.getAttribute("src"), media.getAttribute("title") || undefined, null);
  }
  return items;
}

function showToast(title: string, message: string): void {
  const existing = document.getElementById("linuxdm-toast-host");
  if (existing) existing.remove();

  const host = document.createElement("div");
  host.id = "linuxdm-toast-host";
  host.style.cssText =
    "position:fixed;right:18px;bottom:18px;z-index:2147483647;font-family:system-ui,sans-serif;";
  const shadow = host.attachShadow({ mode: "open" });
  const box = document.createElement("div");
  box.style.cssText =
    "background:#111827;color:#f8fafc;border:1px solid #334155;border-radius:8px;padding:10px 14px;box-shadow:0 10px 25px rgba(0,0,0,0.35);max-width:300px;font-size:13px;";

  const heading = document.createElement("div");
  heading.style.cssText = "font-weight:600;margin-bottom:2px;color:#60a5fa;";
  heading.textContent = title;

  const body = document.createElement("div");
  body.textContent = message;

  box.append(heading, body);
  shadow.append(box);

  requestAnimationFrame(() => {
    document.documentElement.append(host);
  });

  setTimeout(() => {
    host.remove();
  }, 3200);
}

// ---------------------------------------------------------------------------------------
// Video download button (EXT-11)
// ---------------------------------------------------------------------------------------

const BUTTON_CSS = `
  :host { all: initial; }
  .wrap { position: fixed; z-index: 2147483646; font: 13px/1.35 system-ui, sans-serif; }
  .btn {
    display: inline-flex; align-items: center; gap: 6px; cursor: pointer;
    background: rgba(17, 24, 39, 0.88); color: #f8fafc; border: 1px solid rgba(148, 163, 184, 0.35);
    border-radius: 999px; padding: 5px 8px 5px 11px; font: inherit; font-weight: 600;
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.35); backdrop-filter: blur(6px);
  }
  .btn:hover { background: #1d4ed8; border-color: #3b82f6; }
  .count { background: #2563eb; border-radius: 999px; padding: 0 6px; font-size: 11px; }
  .btn:hover .count { background: #1e3a8a; }
  .x { margin-left: 2px; opacity: 0.6; padding: 0 3px; border-radius: 50%; }
  .x:hover { opacity: 1; background: rgba(255, 255, 255, 0.15); }
  .panel {
    position: absolute; right: 0; top: calc(100% + 6px); width: 320px; max-height: 420px; overflow: auto;
    background: #111827; color: #e5e7eb; border: 1px solid #334155; border-radius: 10px;
    box-shadow: 0 16px 40px rgba(0, 0, 0, 0.45); padding: 6px;
  }
  .item { padding: 8px; border-radius: 8px; }
  .item + .item { border-top: 1px solid #1f2937; }
  .head { display: flex; gap: 6px; align-items: baseline; margin-bottom: 6px; }
  .kind { font-size: 10px; font-weight: 700; color: #93c5fd; border: 1px solid #1e40af; border-radius: 4px; padding: 0 4px; }
  .name { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; flex: 1; }
  .qualities { display: flex; flex-wrap: wrap; gap: 6px; }
  .q {
    cursor: pointer; font: inherit; font-size: 12px; color: #f8fafc; background: #1f2937;
    border: 1px solid #374151; border-radius: 6px; padding: 4px 8px; text-align: left;
  }
  .q:hover { background: #2563eb; border-color: #3b82f6; }
  .q small { color: #9ca3af; margin-left: 4px; }
  .q:hover small { color: #dbeafe; }
  .muted { color: #9ca3af; font-size: 12px; }
  .warn { color: #fbbf24; font-size: 12px; }
`;

let mediaCount = 0;
let buttonEnabled = false;
/** The app can read videos from the page itself (yt-dlp installed), e.g. on YouTube. */
let pageExtraction = false;
let buttonDismissed = false;
let uiHost: HTMLDivElement | null = null;
let uiWrap: HTMLDivElement | null = null;
let uiCount: HTMLSpanElement | null = null;
let uiPanel: HTMLDivElement | null = null;
let rafPending = false;
const probeCache = new Map<string, Promise<{ ok: boolean; stream?: StreamInfo; error?: string }>>();

function formatSize(bytes: number | null | undefined): string {
  if (!bytes || bytes <= 0) return "";
  const units = ["B", "KiB", "MiB", "GiB"];
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i >= 2 ? 1 : 0)} ${units[i]}`;
}

function largestVisibleVideo(): HTMLVideoElement | null {
  let best: HTMLVideoElement | null = null;
  let bestArea = 0;
  for (const v of document.querySelectorAll("video")) {
    const r = v.getBoundingClientRect();
    if (r.width < 200 || r.height < 110) continue;
    if (r.bottom < 0 || r.top > innerHeight || r.right < 0 || r.left > innerWidth) continue;
    const area = r.width * r.height;
    if (area > bestArea) {
      best = v;
      bestArea = area;
    }
  }
  return best;
}

function positionButton(): void {
  rafPending = false;
  if (!uiHost || !uiWrap) return;
  const video = largestVisibleVideo();
  const hasSomething = mediaCount > 0 || (pageExtraction && video !== null);
  const visible = buttonEnabled && !buttonDismissed && hasSomething && !document.fullscreenElement;
  uiHost.style.display = visible ? "" : "none";
  if (uiCount) uiCount.style.display = mediaCount > 0 ? "" : "none";
  if (!visible) return;
  const width = uiWrap.offsetWidth || 160;
  if (video) {
    const r = video.getBoundingClientRect();
    uiWrap.style.top = `${Math.max(8, r.top + 10)}px`;
    uiWrap.style.left = `${Math.min(innerWidth - width - 8, Math.max(8, r.right - width - 10))}px`;
  } else {
    // The player may live in an iframe; keep the button in the corner.
    uiWrap.style.top = "12px";
    uiWrap.style.left = `${innerWidth - width - 16}px`;
  }
}

function schedulePosition(): void {
  if (rafPending) return;
  rafPending = true;
  requestAnimationFrame(positionButton);
}

function ensureButton(): void {
  if (uiHost) return;
  uiHost = document.createElement("div");
  uiHost.id = "linuxdm-video-button";
  const shadow = uiHost.attachShadow({ mode: "closed" });
  const style = document.createElement("style");
  style.textContent = BUTTON_CSS;
  uiWrap = document.createElement("div");
  uiWrap.className = "wrap";

  const btn = document.createElement("button");
  btn.className = "btn";
  btn.type = "button";
  btn.title = "Download this video with LinuxDM";
  const label = document.createElement("span");
  label.textContent = "⬇ Download video";
  uiCount = document.createElement("span");
  uiCount.className = "count";
  const close = document.createElement("span");
  close.className = "x";
  close.textContent = "×";
  close.title = "Hide for this page";
  btn.append(label, uiCount, close);
  btn.addEventListener("click", (e) => {
    e.preventDefault();
    e.stopPropagation();
    if (e.target === close) {
      buttonDismissed = true;
      closePanel();
      schedulePosition();
      return;
    }
    if (uiPanel) closePanel();
    else void openPanel();
  });

  uiWrap.append(btn);
  shadow.append(style, uiWrap);
  document.documentElement.append(uiHost);

  addEventListener("scroll", schedulePosition, { passive: true, capture: true });
  addEventListener("resize", schedulePosition, { passive: true });
  document.addEventListener("fullscreenchange", schedulePosition);
  setInterval(schedulePosition, 800);
  document.addEventListener(
    "mousedown",
    (e) => {
      if (uiPanel && !e.composedPath().includes(uiHost as EventTarget)) closePanel();
    },
    true,
  );
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closePanel();
  });
}

function closePanel(): void {
  uiPanel?.remove();
  uiPanel = null;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}

function itemName(m: DetectedMedia): string {
  if (m.kind !== "file") return document.title || m.pageTitle || "Video stream";
  try {
    return decodeURIComponent(new URL(m.url).pathname.split("/").pop() || "") || m.url;
  } catch {
    return m.url;
  }
}

async function sendDownload(
  url: string,
  stream: StreamSpec | undefined,
  what: string,
  title?: string,
): Promise<void> {
  const resp = (await chrome.runtime
    .sendMessage({ type: "LINUXDM_DOWNLOAD_MEDIA", url, stream, title })
    .catch(() => undefined)) as { ok: boolean; error?: string } | undefined;
  closePanel();
  if (resp?.ok) showToast("Sent to LinuxDM", what);
  else showToast("LinuxDM", resp?.error ?? "Could not reach LinuxDM.");
}

function renderStreamQualities(container: HTMLElement, url: string, name: string): void {
  container.append(el("div", "muted", "Loading qualities…"));
  let probe = probeCache.get(url);
  if (!probe) {
    probe = chrome.runtime
      .sendMessage({ type: "LINUXDM_PROBE_STREAM", url })
      .catch(() => ({ ok: false, error: "Could not reach LinuxDM." }));
    probeCache.set(url, probe);
  }
  void probe.then((resp) => {
    container.replaceChildren();
    const info = resp?.stream;
    if (!resp?.ok || !info) {
      probeCache.delete(url);
      container.append(el("div", "warn", resp?.error ?? "Could not read the stream."));
      return;
    }
    if (info.drm_protected) {
      container.append(el("div", "warn", "DRM-protected — LinuxDM does not download protected media."));
      return;
    }
    if (info.is_live) {
      container.append(el("div", "warn", "Live stream — only finished videos can be downloaded."));
      return;
    }
    for (const v of info.variants) {
      const b = el("button", "q", v.label);
      b.type = "button";
      const size = formatSize(v.estimated_size);
      if (size) b.append(el("small", undefined, `≈ ${size}`));
      b.title = [v.width && v.height ? `${v.width}×${v.height}` : "", v.codecs ?? ""].filter(Boolean).join(" • ");
      b.addEventListener("click", () => {
        void sendDownload(
          url,
          { kind: info.kind, video_id: v.video_id, audio_id: v.audio_id, label: v.label },
          `${info.title || name} — ${v.label}`,
          info.title ?? undefined,
        );
      });
      container.append(b);
    }
    const needsMerge = info.variants.some((v) => v.video_id && v.audio_id);
    if (needsMerge && !info.ffmpeg_available) {
      container.append(el("div", "warn", "Install ffmpeg so LinuxDM can merge video and audio."));
    }
  });
}

async function openPanel(): Promise<void> {
  if (!uiWrap) return;
  closePanel();
  const panel = el("div", "panel");
  uiPanel = panel;
  uiWrap.append(panel);
  const resp = (await chrome.runtime.sendMessage({ type: "LINUXDM_GET_TAB_MEDIA" }).catch(() => undefined)) as
    | { ok: boolean; items: DetectedMedia[]; pageExtraction?: boolean }
    | undefined;
  const items = resp?.items ?? [];
  if (uiPanel !== panel) return;
  if (resp?.pageExtraction && /^https?:/.test(location.href)) {
    // Ask the app (yt-dlp) for the formats of the page itself, e.g. a YouTube video.
    const row = el("div", "item");
    const head = el("div", "head");
    head.append(el("span", "kind", "PAGE"));
    const name = el("span", "name", document.title || location.hostname);
    name.title = location.href;
    head.append(name);
    const body = el("div", "qualities");
    renderStreamQualities(body, location.href, document.title || location.hostname);
    row.append(head, body);
    panel.append(row);
  }
  if (!items.length && !resp?.pageExtraction) {
    panel.append(el("div", "muted", "No downloadable video detected yet. Start playback and try again."));
    return;
  }
  for (const m of items) {
    const row = el("div", "item");
    const head = el("div", "head");
    head.append(el("span", "kind", m.kind === "file" ? (m.mime?.split("/")[1] ?? "file").toUpperCase() : m.kind.toUpperCase()));
    const name = el("span", "name", itemName(m));
    name.title = m.url;
    head.append(name);
    const body = el("div", "qualities");
    if (m.kind === "file") {
      const b = el("button", "q", "Download");
      b.type = "button";
      const size = formatSize(m.size);
      if (size) b.append(el("small", undefined, size));
      b.addEventListener("click", () => void sendDownload(m.url, undefined, itemName(m)));
      body.append(b);
    } else {
      renderStreamQualities(body, m.url, itemName(m));
    }
    row.append(head, body);
    panel.append(row);
  }
}

function updateMediaUi(count: number, showButton: boolean, canExtractPage: boolean): void {
  if (count === 0) {
    buttonDismissed = false;
    probeCache.clear();
    closePanel();
  }
  mediaCount = count;
  buttonEnabled = showButton;
  pageExtraction = canExtractPage;
  if (showButton && (count > 0 || canExtractPage)) ensureButton();
  if (uiCount) uiCount.textContent = String(count);
  schedulePosition();
}

// Media may have been detected before this script loaded.
chrome.runtime
  .sendMessage({ type: "LINUXDM_GET_TAB_MEDIA" })
  .then((resp: { ok: boolean; items?: DetectedMedia[]; showButton?: boolean; pageExtraction?: boolean } | undefined) => {
    if (resp?.ok) updateMediaUi(resp.items?.length ?? 0, Boolean(resp.showButton), Boolean(resp.pageExtraction));
  })
  .catch(() => {});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message?.type === "LINUXDM_MEDIA_UPDATED") {
    updateMediaUi(Number(message.count) || 0, Boolean(message.showButton), Boolean(message.pageExtraction));
    sendResponse({ ok: true });
    return false;
  }
  if (message?.type === "LINUXDM_OPEN_MEDIA_PANEL") {
    buttonDismissed = false;
    buttonEnabled = true;
    mediaCount = Math.max(mediaCount, 1);
    ensureButton();
    positionButton();
    void openPanel();
    sendResponse({ ok: true });
    return false;
  }
  if (message?.type === "LINUXDM_COLLECT_LINKS") {
    sendResponse({ items: collectPageLinks() });
    return false;
  }
  if (message?.type === "LINUXDM_TOAST") {
    showToast(String(message.title ?? "LinuxDM"), String(message.message ?? ""));
    sendResponse({ ok: true });
    return false;
  }
  return false;
});
