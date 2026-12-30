import "@fontsource-variable/public-sans";
import "@fontsource-variable/jetbrains-mono";
import { mediaDisplayName, type DetectedMedia } from "../shared/media";
import type { CaptureRules, HostConnectionState, StreamInfo, StreamSpec } from "../shared/types";

const toggleEl = document.getElementById("capture-toggle") as HTMLInputElement;
const dotEl = document.getElementById("status-dot") as HTMLElement;
const titleEl = document.getElementById("status-title") as HTMLElement;
const detailEl = document.getElementById("status-detail") as HTMLElement;
const telemetryStrip = document.getElementById("telemetry-strip") as HTMLElement;
const telemetryRate = document.getElementById("telemetry-rate") as HTMLElement;
const telemetryActive = document.getElementById("telemetry-active") as HTMLElement;
const recheckBtn = document.getElementById("recheck-btn") as HTMLButtonElement;
const optionsBtn = document.getElementById("options-btn") as HTMLButtonElement;
const mediaSection = document.getElementById("media-section") as HTMLElement;
const mediaList = document.getElementById("media-list") as HTMLElement;
const mediaStatus = document.getElementById("media-status") as HTMLElement;

const hasChromeRuntime = typeof chrome !== "undefined" && Boolean(chrome.runtime?.sendMessage);
const isDevDemoPreview =
  import.meta.env.DEV &&
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).get("demo") === "1";

function plural(n: number, singular: string, pluralWord: string): string {
  return `${n} ${n === 1 ? singular : pluralWord}`;
}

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

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  cls?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}

async function download(
  tabId: number,
  url: string,
  stream: StreamSpec | undefined,
  what: string,
  title?: string,
): Promise<void> {
  if (!hasChromeRuntime) return;
  mediaStatus.className = "media-status";
  mediaStatus.textContent = "Sending to LinuxDM…";
  const resp = (await chrome.runtime.sendMessage({
    type: "LINUXDM_DOWNLOAD_MEDIA",
    tabId,
    url,
    stream,
    title,
  })) as { ok: boolean; error?: string } | undefined;
  if (resp?.ok) {
    mediaStatus.classList.add("ok");
    mediaStatus.textContent = `Sent to LinuxDM: ${what}`;
  } else {
    mediaStatus.classList.add("err");
    mediaStatus.textContent = resp?.error ?? "Could not reach LinuxDM.";
  }
}

function renderStreamInfo(
  tabId: number,
  url: string,
  name: string,
  info: StreamInfo,
  container: HTMLElement,
): void {
  container.replaceChildren();
  if (info.drm_protected) {
    container.append(el("div", "warn", "DRM-protected — LinuxDM does not download protected media."));
    return;
  }
  if (info.is_live) {
    container.append(el("div", "warn", "Live stream — only finished videos can be downloaded."));
    return;
  }
  for (const v of info.variants) {
    const b = el("button", "quality", v.label);
    b.type = "button";
    const size = formatSize(v.estimated_size);
    if (size) b.append(el("small", undefined, `≈ ${size}`));
    b.title = [v.width && v.height ? `${v.width}×${v.height}` : "", v.codecs ?? ""]
      .filter(Boolean)
      .join(" • ");
    b.addEventListener("click", () => {
      void download(
        tabId,
        url,
        { kind: info.kind, video_id: v.video_id, audio_id: v.audio_id, label: v.label },
        `${info.title || name} (${v.label})`,
        info.title ?? undefined,
      );
    });
    container.append(b);
  }
  if (!info.ffmpeg_available && info.variants.some((v) => v.video_id && v.audio_id)) {
    container.append(el("div", "warn", "Install ffmpeg so LinuxDM can merge video and audio."));
  }
}

async function loadQualities(
  tabId: number,
  url: string,
  name: string,
  container: HTMLElement,
): Promise<void> {
  if (!hasChromeRuntime) return;
  container.replaceChildren(el("div", "muted", "Loading qualities…"));
  const resp = (await chrome.runtime.sendMessage({ type: "LINUXDM_PROBE_STREAM", tabId, url })) as
    | { ok: boolean; stream?: StreamInfo; error?: string }
    | undefined;
  const info = resp?.stream;
  if (!resp?.ok || !info) {
    container.replaceChildren(el("div", "warn", resp?.error ?? "Could not read the stream."));
    return;
  }
  renderStreamInfo(tabId, url, name, info, container);
}

async function renderMedia(): Promise<void> {
  if (!hasChromeRuntime || !chrome.tabs?.query) return;
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab?.id === undefined) return;
  const tabId = tab.id;
  const resp = (await chrome.runtime.sendMessage({ type: "LINUXDM_GET_TAB_MEDIA", tabId })) as
    | {
        ok: boolean;
        items: DetectedMedia[];
        youtubeStream?: StreamInfo;
        pageExtraction?: boolean;
        canInstallYtdlp?: boolean;
      }
    | undefined;
  const items = resp?.items ?? [];
  const pageUrl = tab.url && /^https?:/.test(tab.url) ? tab.url : undefined;
  const canExtract = Boolean(resp?.pageExtraction && pageUrl);
  const canInstall = Boolean(resp?.canInstallYtdlp && pageUrl && !canExtract);
  mediaSection.hidden = items.length === 0 && !canExtract && !canInstall;
  mediaList.replaceChildren();
  if (canExtract && pageUrl) {
    const row = el("div", "media-item");
    const head = el("div", "media-head");
    head.append(el("span", "kind", "PAGE"));
    const name = el("span", "media-name", resp?.youtubeStream?.title || tab.title || pageUrl);
    name.title = pageUrl;
    head.append(name);
    const body = el("div", "qualities");
    if (resp?.youtubeStream) {
      renderStreamInfo(tabId, pageUrl, resp.youtubeStream.title || tab.title || pageUrl, resp.youtubeStream, body);
      chrome.runtime.sendMessage({ type: "LINUXDM_WARM_STREAM", tabId, url: pageUrl }).catch(() => {});
    } else {
      const find = el("button", "quality", "Find videos on this page");
      find.type = "button";
      find.addEventListener("click", () =>
        void loadQualities(tabId, pageUrl, tab.title || pageUrl, body),
      );
      body.append(find);
    }
    row.append(head, body);
    mediaList.append(row);
  } else if (canInstall && pageUrl) {
    const row = el("div", "media-item");
    const head = el("div", "media-head");
    head.append(el("span", "kind", "PAGE"));
    const name = el("span", "media-name", tab.title || pageUrl);
    name.title = pageUrl;
    head.append(name);
    const body = el("div", "qualities");
    const installBtn = el("button", "quality", "Enable YouTube & Web Videos (Install yt-dlp)");
    installBtn.type = "button";
    installBtn.addEventListener("click", async () => {
      installBtn.disabled = true;
      installBtn.textContent = "Downloading & verifying yt-dlp…";
      const installResp = (await chrome.runtime
        .sendMessage({ type: "LINUXDM_INSTALL_YTDLP", tabId })
        .catch(() => ({ ok: false, error: "Could not reach LinuxDM." }))) as
        | { ok: boolean; error?: string }
        | undefined;
      if (installResp?.ok) {
        void loadQualities(tabId, pageUrl, tab.title || pageUrl, body);
      } else {
        installBtn.disabled = false;
        installBtn.textContent = "Retry Install yt-dlp";
        body.querySelector(".warn")?.remove();
        body.append(el("div", "warn", installResp?.error ?? "Could not install yt-dlp."));
      }
    });
    body.append(installBtn);
    row.append(head, body);
    mediaList.append(row);
  }
  for (const m of items) {
    const row = el("div", "media-item");
    const head = el("div", "media-head");
    const kind =
      m.kind === "file"
        ? (m.mime?.split("/")[1] ?? "file").toUpperCase()
        : m.kind.toUpperCase();
    head.append(el("span", "kind", kind));
    const name = el("span", "media-name", mediaDisplayName(m));
    name.title = m.url;
    head.append(name);
    const body = el("div", "qualities");
    if (m.kind === "file") {
      const b = el("button", "quality", "Download");
      b.type = "button";
      const size = formatSize(m.size);
      if (size) b.append(el("small", undefined, size));
      b.addEventListener("click", () => void download(tabId, m.url, undefined, mediaDisplayName(m)));
      body.append(b);
    } else {
      void loadQualities(tabId, m.url, mediaDisplayName(m), body);
    }
    row.append(head, body);
    mediaList.append(row);
  }
}

function formatSpeed(bps: number): string {
  if (bps < 1024) return `${bps} B/s`;
  if (bps < 1024 * 1024) return `${(bps / 1024).toFixed(1)} KiB/s`;
  return `${(bps / (1024 * 1024)).toFixed(1)} MiB/s`;
}

function renderStatus(conn: HostConnectionState, rules: CaptureRules): void {
  toggleEl.checked = rules.enabled;
  dotEl.className = "dot";

  if (conn.status === "connected") {
    dotEl.classList.add("ok");
    titleEl.textContent = `Connected — LinuxDM v${conn.appVersion}`;
    detailEl.textContent = rules.enabled
      ? "Automatic capture enabled."
      : "Connected, but capture is paused.";

    telemetryStrip.hidden = false;
    if (conn.activeCount > 0) {
      telemetryRate.className = "telemetry-rate";
      telemetryRate.textContent = formatSpeed(conn.speedBps);
      telemetryActive.className = "telemetry-active";
      telemetryActive.textContent = `${plural(conn.activeCount, "active transfer", "active transfers")}`;
    } else {
      telemetryRate.className = "telemetry-rate idle";
      telemetryRate.textContent = "0 B/s";
      telemetryActive.className = "telemetry-active idle";
      telemetryActive.textContent = "Idle";
    }
  } else if (conn.status === "app_not_running") {
    dotEl.classList.add("warn");
    telemetryStrip.hidden = true;
    titleEl.textContent = "App not running";
    detailEl.textContent =
      "LinuxDM will auto-start on the next download, or open LinuxDM manually.";
  } else if (conn.status === "host_access_forbidden") {
    dotEl.classList.add("err");
    telemetryStrip.hidden = true;
    titleEl.textContent = "Extension ID not authorized";
    detailEl.textContent = `Add Extension ID "${conn.extensionId}" in LinuxDM -> Settings -> Browser Integration and click Install Host.`;
  } else {
    dotEl.classList.add("err");
    telemetryStrip.hidden = true;
    titleEl.textContent = "Native host not installed";
    detailEl.textContent =
      "Open LinuxDM -> Settings -> Browser Integration and click Install Host.";
  }
}

async function refresh(): Promise<void> {
  if (!hasChromeRuntime) {
    if (isDevDemoPreview) {
      renderStatus(
        {
          status: "connected",
          appVersion: "1.0.0",
          activeCount: 2,
          speedBps: Math.round(84.6 * 1024 * 1024),
        },
        {
          enabled: true,
          silentMode: false,
          altKeyBypass: true,
          minSizeBytes: 0,
          extensions: [],
          mimeTypes: [],
          allowSites: [],
          blockSites: [],
          detectMedia: true,
          showVideoButton: true,
        },
      );
      mediaSection.hidden = false;
      mediaList.replaceChildren();
      const row = el("div", "media-item");
      const head = el("div", "media-head");
      head.append(
        el("span", "kind", "HLS"),
        el("span", "media-name", "Blender Conference 2026 Keynote"),
      );
      const body = el("div", "qualities");
      const q1 = el("button", "quality", "2160p60");
      q1.type = "button";
      q1.append(el("small", undefined, "≈ 2.4 GiB"));
      const q2 = el("button", "quality", "1080p60");
      q2.type = "button";
      q2.append(el("small", undefined, "≈ 890 MiB"));
      const q3 = el("button", "quality", "Audio only");
      q3.type = "button";
      q3.append(el("small", undefined, "≈ 64 MiB"));
      body.append(q1, q2, q3);
      row.append(head, body);
      mediaList.append(row);
      return;
    }

    dotEl.className = "dot warn";
    telemetryStrip.hidden = true;
    toggleEl.checked = false;
    titleEl.textContent = "Browser extension runtime unavailable";
    detailEl.textContent = "Open this popup from the browser toolbar while LinuxDM is installed.";
    return;
  }

  titleEl.textContent = "Checking connection…";
  detailEl.textContent = "";
  const resp = (await chrome.runtime.sendMessage({ type: "LINUXDM_GET_STATUS" })) as {
    ok: boolean;
    rules?: CaptureRules;
    connection?: HostConnectionState;
  };
  if (resp?.ok && resp.rules && resp.connection) {
    renderStatus(resp.connection, resp.rules);
  }
}

toggleEl.addEventListener("change", async () => {
  if (!hasChromeRuntime) return;
  const resp = (await chrome.runtime.sendMessage({
    type: "LINUXDM_TOGGLE_ENABLED",
    enabled: toggleEl.checked,
  })) as { ok: boolean; rules?: CaptureRules; connection?: HostConnectionState };
  if (resp?.ok && resp.rules && resp.connection) {
    renderStatus(resp.connection, resp.rules);
  }
});

recheckBtn.addEventListener("click", () => {
  void refresh();
  void renderMedia();
});

optionsBtn.addEventListener("click", () => {
  if (hasChromeRuntime) void chrome.runtime.openOptionsPage();
});

void refresh();
void renderMedia();
