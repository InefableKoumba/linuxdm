// Content script (runs in all_frames):
// 1. Tracking Alt+click modifier bypass (EXT-08)
// 2. Bridging MAIN-world media-hook detections to the background service worker (EXT-11)
// 3. Collecting page links for "Download all links" (EXT-10, top frame)
// 4. Showing lightweight confirmation toasts after context menu actions (top frame)
// 5. EXT-11: IDM-style "Download video" floating widget anchored to <video> or embed <iframe> (top frame)
//
// Classic content script: must not import runtime code (type-only imports are fine).

import type { DetectedMedia } from "./shared/media";
import type { StreamInfo, StreamSpec } from "./shared/types";

const IS_TOP_FRAME = window === window.top;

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

// Bridge detections from the MAIN-world media-hook script in this frame to background.js
window.addEventListener("message", (event: MessageEvent) => {
  if (event.source !== window) return;
  const data = event.data as Record<string, unknown> | null;
  if (!data) return;
  if (data.__linuxdm === "YT_PLAYER_RESPONSE" && data.data && typeof data.data === "object") {
    chrome.runtime
      .sendMessage({
        type: "LINUXDM_REPORT_YT_PLAYER",
        pageUrl: typeof data.pageUrl === "string" ? data.pageUrl : location.href,
        data: data.data,
      })
      .catch(() => {});
    return;
  }
  if (data.__linuxdm !== "MEDIA_DETECTED" || typeof data.url !== "string") return;
  chrome.runtime
    .sendMessage({
      type: "LINUXDM_REPORT_MEDIA",
      kind: data.kind,
      url: data.url,
      mime: data.mime,
      referrer: data.referrer,
      headers: data.headers,
      children: data.children,
    })
    .catch(() => {});
});

// In sub-frames, report to background when a visible <video> element is present so the top
// frame knows a cross-origin embedded player is active.
if (!IS_TOP_FRAME) {
  let reportedVideo = false;
  const scanSubframeVideo = () => {
    if (reportedVideo) return;
    for (const v of document.querySelectorAll("video")) {
      const r = v.getBoundingClientRect();
      if (r.width >= 160 && r.height >= 90) {
        reportedVideo = true;
        chrome.runtime.sendMessage({ type: "LINUXDM_FRAME_VIDEO_STATE", hasVideo: true }).catch(() => {});
        return;
      }
    }
  };
  scanSubframeVideo();
  document.addEventListener("play", scanSubframeVideo, true);
  document.addEventListener("loadedmetadata", scanSubframeVideo, true);
  const subObserver = new MutationObserver(scanSubframeVideo);
  if (document.documentElement) {
    subObserver.observe(document.documentElement, { childList: true, subtree: true });
  }
}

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
    "background:#19202B;color:#F2F5F9;border:1px solid #2C3748;border-top:2px solid #C8281E;border-radius:6px;padding:10px 14px;box-shadow:0 12px 30px rgba(14,19,26,0.42);max-width:310px;font-size:13px;line-height:1.4;";

  const heading = document.createElement("div");
  heading.style.cssText = "font-weight:700;margin-bottom:2px;color:#FFFFFF;letter-spacing:-0.01em;";
  heading.textContent = title;

  const body = document.createElement("div");
  body.style.cssText = "color:#A4B2C4;";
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
// Video download button (EXT-11, top frame only)
// ---------------------------------------------------------------------------------------

const BUTTON_CSS = `
  :host { all: initial; }
  .wrap {
    position: fixed; z-index: 2147483646;
    font: 13px/1.35 "Public Sans Variable", "Public Sans", system-ui, -apple-system, "Noto Sans", sans-serif;
  }
  .pill-group {
    display: inline-flex; align-items: stretch;
    background: #19202B; border: 1px solid #2C3748; border-radius: 5px;
    box-shadow: 0 8px 22px rgba(14, 19, 26, 0.45); overflow: hidden;
  }
  .btn {
    display: inline-flex; align-items: center; gap: 7px; cursor: pointer;
    background: transparent; color: #F2F5F9; border: none;
    padding: 6px 9px 6px 10px; font: inherit; font-weight: 600;
  }
  .btn:hover { background: #222B3A; }
  .btn:focus-visible, .close-btn:focus-visible { outline: 2px solid #6BA6FF; outline-offset: -2px; }
  .mark { display: inline-flex; align-items: center; justify-content: center; flex-shrink: 0; }
  .count {
    background: #11161E; color: #C2CEDD; border: 1px solid #2C3748;
    border-radius: 3px; padding: 0 6px; font-size: 11px; font-variant-numeric: tabular-nums;
  }
  .close-btn {
    display: inline-flex; align-items: center; justify-content: center; cursor: pointer;
    background: transparent; color: #A4B2C4; border: none; border-left: 1px solid #2C3748;
    padding: 0 7px;
  }
  .close-btn:hover { color: #FFFFFF; background: #2A3649; }
  .panel {
    position: absolute; right: 0; top: calc(100% + 6px); width: 340px; max-width: calc(100vw - 16px);
    max-height: min(420px, calc(100vh - 80px)); overflow: auto;
    background: #151B24; color: #EFF3F8; border: 1px solid #2C3748; border-top: 2px solid #C8281E;
    border-radius: 6px; box-shadow: 0 18px 44px rgba(0, 0, 0, 0.55); padding: 8px;
  }
  .item { padding: 8px; border-radius: 4px; }
  .item + .item { border-top: 1px solid #273142; }
  .head { display: flex; gap: 7px; align-items: center; margin-bottom: 7px; }
  .kind {
    font-size: 10px; font-weight: 700; font-family: "JetBrains Mono Variable", "JetBrains Mono", ui-monospace, monospace;
    letter-spacing: 0.04em; color: #6BA6FF; background: #182A46; border-radius: 3px; padding: 2px 5px; flex-shrink: 0;
  }
  .name { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; flex: 1; }
  .qualities { display: flex; flex-wrap: wrap; gap: 6px; }
  .q {
    cursor: pointer; font: inherit; font-size: 12px; font-weight: 600; font-variant-numeric: tabular-nums;
    color: #EFF3F8; background: #11161E; border: 1px solid #3D4B63; border-radius: 4px; padding: 4px 9px; text-align: left;
  }
  .q:hover { background: #C8281E; border-color: #C8281E; color: #FFFFFF; }
  .q:disabled { opacity: 0.65; cursor: progress; }
  .q small { color: #96A5B8; margin-left: 5px; font-weight: 500; }
  .q:hover small { color: #FFFFFF; opacity: 0.9; }
  .setup-hint { width: 100%; color: #96A5B8; font-size: 12px; margin-bottom: 2px; }
  .muted { color: #96A5B8; font-size: 12px; }
  .warn { color: #F5B942; font-size: 12px; }
`;

const AD_IFRAME_HINT = /doubleclick|googlesyndication|adservice|adserver|amazon-adsystem|taboola|outbrain|disqus|recaptcha|hcaptcha|turnstile|facebook\.com\/plugins|platform\.twitter/i;

let mediaCount = 0;
let hasFrameVideo = false;
let buttonEnabled = false;
/** The app can read videos from the page itself (yt-dlp installed), e.g. on YouTube. */
let pageExtraction = false;
/** LinuxDM is connected and can auto-install its managed yt-dlp binary on first click. */
let canInstallYtdlp = false;
let lastHref = location.href;
let warmedHref = "";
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

function isRectVisible(r: DOMRect, minW: number, minH: number): boolean {
  if (r.width < minW || r.height < minH) return false;
  if (r.bottom < 0 || r.top > innerHeight || r.right < 0 || r.left > innerWidth) return false;
  return true;
}

/** Find the largest visible <video> element, or fall back to an embedded player <iframe>. */
function largestVisiblePlayer(): HTMLElement | null {
  let bestVideo: HTMLVideoElement | null = null;
  let bestVideoArea = 0;
  for (const v of document.querySelectorAll("video")) {
    const r = v.getBoundingClientRect();
    if (!isRectVisible(r, 200, 110)) continue;
    const area = r.width * r.height;
    if (area > bestVideoArea) {
      bestVideo = v;
      bestVideoArea = area;
    }
  }
  if (bestVideo) return bestVideo;

  let bestFrame: HTMLIFrameElement | null = null;
  let bestFrameScore = 0;
  for (const f of document.querySelectorAll("iframe")) {
    const src = f.getAttribute("src") || "";
    if (!src || src === "about:blank" || AD_IFRAME_HINT.test(src)) continue;
    const r = f.getBoundingClientRect();
    if (!isRectVisible(r, 280, 160)) continue;
    const style = getComputedStyle(f);
    if (style.visibility === "hidden" || style.display === "none" || Number(style.opacity) === 0) continue;
    const aspect = r.width / r.height;
    if (aspect < 0.9 || aspect > 3.2) continue;
    const allow = (f.getAttribute("allow") || "").toLowerCase();
    const isVideoLike =
      f.allowFullscreen ||
      f.hasAttribute("allowfullscreen") ||
      allow.includes("fullscreen") ||
      allow.includes("autoplay") ||
      allow.includes("encrypted-media") ||
      /embed|player|video|movie|watch|stream/i.test(src);
    const area = r.width * r.height;
    const score = area * (isVideoLike ? 2 : 1);
    if (score > bestFrameScore) {
      bestFrame = f;
      bestFrameScore = score;
    }
  }
  return bestFrame;
}

function positionButton(): void {
  rafPending = false;
  if (location.href !== lastHref) {
    lastHref = location.href;
    warmedHref = "";
    buttonDismissed = false;
    probeCache.clear();
    closePanel();
  }
  if (!uiHost || !uiWrap) return;
  const player = largestVisiblePlayer();
  const hasSomething =
    mediaCount > 0 || ((pageExtraction || canInstallYtdlp) && (player !== null || hasFrameVideo));
  const visible = buttonEnabled && !buttonDismissed && hasSomething && !document.fullscreenElement;
  uiHost.style.display = visible ? "" : "none";
  if (uiCount) uiCount.style.display = mediaCount > 0 ? "" : "none";
  if (!visible) return;
  const width = uiWrap.offsetWidth || 165;
  if (player) {
    const r = player.getBoundingClientRect();
    // Anchor right at the top-right corner of the player (IDM-style), staying inside the viewport.
    const top = Math.min(innerHeight - 44, Math.max(8, r.top + 10));
    const left = Math.min(innerWidth - width - 8, Math.max(8, r.right - width - 10));
    uiWrap.style.top = `${top}px`;
    uiWrap.style.left = `${left}px`;
  } else {
    uiWrap.style.top = "12px";
    uiWrap.style.left = `${Math.max(8, innerWidth - width - 16)}px`;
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

  const group = document.createElement("div");
  group.className = "pill-group";

  const btn = document.createElement("button");
  btn.className = "btn";
  btn.type = "button";
  btn.title = "Download this video with LinuxDM";

  const mark = document.createElement("span");
  mark.className = "mark";
  mark.setAttribute("aria-hidden", "true");
  const svgNs = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(svgNs, "svg");
  svg.setAttribute("width", "18");
  svg.setAttribute("height", "18");
  svg.setAttribute("viewBox", "0 0 28 28");
  svg.setAttribute("fill", "none");
  const bg = document.createElementNS(svgNs, "rect");
  bg.setAttribute("width", "28");
  bg.setAttribute("height", "28");
  bg.setAttribute("rx", "4");
  bg.setAttribute("fill", "#C8281E");
  svg.append(bg);
  for (const [x, opacity] of [
    ["6", "0.92"],
    ["11.75", "0.72"],
    ["17.5", "0.92"],
  ]) {
    const seg = document.createElementNS(svgNs, "rect");
    seg.setAttribute("x", x);
    seg.setAttribute("y", "5.5");
    seg.setAttribute("width", "4.5");
    seg.setAttribute("height", "2.2");
    seg.setAttribute("rx", "0.75");
    seg.setAttribute("fill", "#FFFFFF");
    seg.setAttribute("opacity", opacity);
    svg.append(seg);
  }
  const arrow = document.createElementNS(svgNs, "path");
  arrow.setAttribute("d", "M14 9.75V18.25M14 18.25L9.75 14M14 18.25L18.25 14");
  arrow.setAttribute("stroke", "#FFFFFF");
  arrow.setAttribute("stroke-width", "2.3");
  arrow.setAttribute("stroke-linecap", "square");
  const base = document.createElementNS(svgNs, "rect");
  base.setAttribute("x", "6");
  base.setAttribute("y", "21");
  base.setAttribute("width", "16");
  base.setAttribute("height", "2.2");
  base.setAttribute("rx", "0.75");
  base.setAttribute("fill", "#FFFFFF");
  svg.append(arrow, base);
  mark.append(svg);

  const label = document.createElement("span");
  label.textContent = "Download video";
  uiCount = document.createElement("span");
  uiCount.className = "count";
  btn.append(mark, label, uiCount);
  btn.addEventListener("pointerenter", () => {
    if (
      pageExtraction &&
      mediaCount === 0 &&
      warmedHref !== location.href &&
      /^https?:/.test(location.href)
    ) {
      warmedHref = location.href;
      chrome.runtime.sendMessage({ type: "LINUXDM_WARM_STREAM", url: location.href }).catch(() => {});
    }
  });
  btn.addEventListener("click", (e) => {
    e.preventDefault();
    e.stopPropagation();
    if (uiPanel) closePanel();
    else void openPanel();
  });

  const closeBtn = document.createElement("button");
  closeBtn.className = "close-btn";
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Hide for this page");
  closeBtn.title = "Hide for this page";
  const closeSvg = document.createElementNS(svgNs, "svg");
  closeSvg.setAttribute("width", "12");
  closeSvg.setAttribute("height", "12");
  closeSvg.setAttribute("viewBox", "0 0 16 16");
  closeSvg.setAttribute("fill", "none");
  closeSvg.setAttribute("aria-hidden", "true");
  const closePath = document.createElementNS(svgNs, "path");
  closePath.setAttribute("d", "M4 4L12 12M12 4L4 12");
  closePath.setAttribute("stroke", "currentColor");
  closePath.setAttribute("stroke-width", "1.9");
  closePath.setAttribute("stroke-linecap", "round");
  closeSvg.append(closePath);
  closeBtn.append(closeSvg);
  closeBtn.addEventListener("click", (e) => {
    e.preventDefault();
    e.stopPropagation();
    buttonDismissed = true;
    closePanel();
    schedulePosition();
  });

  group.append(btn, closeBtn);
  uiWrap.append(group);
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
  const wrapRect = uiWrap.getBoundingClientRect();
  if (innerHeight - wrapRect.bottom < 240 && wrapRect.top > 240) {
    panel.style.top = "auto";
    panel.style.bottom = "calc(100% + 6px)";
  }
  if (wrapRect.right < 340) {
    panel.style.right = "auto";
    panel.style.left = "0";
  }
  uiPanel = panel;
  uiWrap.append(panel);
  const resp = (await chrome.runtime.sendMessage({ type: "LINUXDM_GET_TAB_MEDIA" }).catch(() => undefined)) as
    | { ok: boolean; items: DetectedMedia[]; pageExtraction?: boolean; canInstallYtdlp?: boolean }
    | undefined;
  const items = resp?.items ?? [];
  if (uiPanel !== panel) return;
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
  if (resp?.pageExtraction && /^https?:/.test(location.href)) {
    // Offer yt-dlp page extraction as an option (below any directly captured streams).
    const row = el("div", "item");
    const head = el("div", "head");
    head.append(el("span", "kind", "PAGE"));
    const name = el("span", "name", document.title || location.hostname);
    name.title = location.href;
    head.append(name);
    const body = el("div", "qualities");
    if (items.length === 0) {
      renderStreamQualities(body, location.href, document.title || location.hostname);
    } else {
      const find = el("button", "q", "Extract page formats (yt-dlp)");
      find.type = "button";
      find.addEventListener("click", () => {
        body.replaceChildren();
        renderStreamQualities(body, location.href, document.title || location.hostname);
      });
      body.append(find);
    }
    row.append(head, body);
    panel.append(row);
  } else if (resp?.canInstallYtdlp && /^https?:/.test(location.href)) {
    const row = el("div", "item");
    const head = el("div", "head");
    head.append(el("span", "kind", "PAGE"));
    const name = el("span", "name", document.title || location.hostname);
    name.title = location.href;
    head.append(name);
    const body = el("div", "qualities");
    const hint = el(
      "div",
      "setup-hint",
      "Enable YouTube & web video support (downloads verified yt-dlp once).",
    );
    const installBtn = el("button", "q", "Install yt-dlp & Load Qualities");
    installBtn.type = "button";
    installBtn.addEventListener("click", async () => {
      installBtn.disabled = true;
      installBtn.textContent = "Downloading & verifying yt-dlp…";
      const installResp = (await chrome.runtime
        .sendMessage({ type: "LINUXDM_INSTALL_YTDLP" })
        .catch(() => ({ ok: false, error: "Could not reach LinuxDM." }))) as
        | { ok: boolean; version?: string; error?: string }
        | undefined;
      if (uiPanel !== panel) return;
      if (installResp?.ok) {
        pageExtraction = true;
        canInstallYtdlp = false;
        body.replaceChildren();
        renderStreamQualities(body, location.href, document.title || location.hostname);
      } else {
        installBtn.disabled = false;
        installBtn.textContent = "Retry Install yt-dlp";
        body.querySelector(".warn")?.remove();
        body.append(el("div", "warn", installResp?.error ?? "Could not install yt-dlp."));
      }
    });
    body.append(hint, installBtn);
    row.append(head, body);
    panel.append(row);
  }
  if (!items.length && !resp?.pageExtraction && !resp?.canInstallYtdlp) {
    panel.append(el("div", "muted", "No downloadable video detected yet. Start playback and try again."));
  }
}

function updateMediaUi(
  count: number,
  showButton: boolean,
  canExtractPage: boolean,
  frameVideo: boolean,
  allowInstallYtdlp: boolean,
): void {
  if (count === 0 && mediaCount > 0) {
    buttonDismissed = false;
    probeCache.clear();
    closePanel();
  }
  mediaCount = count;
  hasFrameVideo = frameVideo;
  buttonEnabled = showButton;
  pageExtraction = canExtractPage;
  canInstallYtdlp = allowInstallYtdlp;
  if (showButton && (count > 0 || canExtractPage || allowInstallYtdlp || frameVideo)) ensureButton();
  if (uiCount) uiCount.textContent = String(count);
  schedulePosition();
}

if (IS_TOP_FRAME) {
  // Media may have been detected before this script loaded.
  void (async () => {
    try {
      const resp = (await chrome.runtime.sendMessage({ type: "LINUXDM_GET_TAB_MEDIA" })) as
        | {
            ok: boolean;
            items?: DetectedMedia[];
            hasFrameVideo?: boolean;
            showButton?: boolean;
            pageExtraction?: boolean;
            canInstallYtdlp?: boolean;
          }
        | undefined;
      if (resp?.ok) {
        updateMediaUi(
          resp.items?.length ?? 0,
          Boolean(resp.showButton),
          Boolean(resp.pageExtraction),
          Boolean(resp.hasFrameVideo),
          Boolean(resp.canInstallYtdlp),
        );
      }
    } catch {
      // ignore
    }
  })();

  // Re-anchor promptly when a page injects a player <iframe> or <video> dynamically.
  const domObserver = new MutationObserver(() => {
    if (uiHost) schedulePosition();
  });
  if (document.documentElement) {
    domObserver.observe(document.documentElement, { childList: true, subtree: true });
  }

  chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
    if (message?.type === "LINUXDM_MEDIA_UPDATED") {
      updateMediaUi(
        Number(message.count) || 0,
        Boolean(message.showButton),
        Boolean(message.pageExtraction),
        Boolean(message.hasFrameVideo),
        Boolean(message.canInstallYtdlp),
      );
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
}
