// Passive MAIN-world media observer (EXT-11).
// Runs in every frame (including cross-origin embedded player iframes) at document_start so
// disguised HLS (#EXTM3U) and DASH (<MPD) manifests fetched via XHR or fetch() are detected
// by their actual payload even when URLs/MIME types are obfuscated (.txt, .png, proxy URLs).
//
// Classic content script: must NOT import runtime code.

(() => {
  const FLAG = "__linuxdmMediaHookInstalled";
  if ((window as unknown as Record<string, unknown>)[FLAG]) return;
  Object.defineProperty(window, FLAG, { value: true, configurable: false });

  const MAX_MANIFEST_BYTES = 4 * 1024 * 1024;
  const PEEK_BYTES = 1024;
  const decoder = new TextDecoder("utf-8", { fatal: false });
  const reported = new Set<string>();

  const DROPPED_HEADERS = new Set([
    "host", "connection", "keep-alive", "content-length", "accept-encoding", "cookie",
    "user-agent", "referer", "range", "if-range", "if-none-match", "if-modified-since",
    "pragma", "cache-control", "upgrade-insecure-requests", "priority", "te", "dnt",
  ]);

  function filterHeaders(raw: Record<string, string>): Record<string, string> {
    const out: Record<string, string> = {};
    for (const [k, v] of Object.entries(raw)) {
      const lower = k.toLowerCase();
      if (DROPPED_HEADERS.has(lower) || lower.startsWith("sec-")) continue;
      out[k] = v;
    }
    return out;
  }

  function detectManifestKind(head: string): "hls" | "dash" | null {
    const trimmed = head.replace(/^\uFEFF/, "").trimStart();
    if (trimmed.startsWith("#EXTM3U")) return "hls";
    if (trimmed.startsWith("<") && /<MPD[\s>]/i.test(trimmed)) return "dash";
    return null;
  }

  function extractHlsMasterChildren(text: string, baseUrl: string): string[] | undefined {
    if (!text.includes("#EXT-X-STREAM-INF")) return undefined;
    const out: string[] = [];
    const push = (ref: string) => {
      try {
        out.push(new URL(ref.trim(), baseUrl).href);
      } catch {
        // ignore malformed entry
      }
    };
    for (const raw of text.split(/\r?\n/)) {
      const line = raw.trim();
      if (!line) continue;
      if (line.startsWith("#")) {
        const m = /URI="([^"]+)"/.exec(line);
        if (m && (line.startsWith("#EXT-X-MEDIA:") || line.startsWith("#EXT-X-I-FRAME-STREAM-INF:"))) {
          push(m[1]);
        }
        continue;
      }
      push(line);
    }
    return out.length ? out : undefined;
  }

  function isHttpUrl(url: string): boolean {
    return url.startsWith("http://") || url.startsWith("https://");
  }

  function emitMedia(
    kind: "hls" | "dash" | "file",
    url: string,
    headers: Record<string, string>,
    mime?: string,
    children?: string[],
  ): void {
    if (!isHttpUrl(url)) return;
    const key = `${kind}:${url}`;
    if (reported.has(key)) return;
    reported.add(key);
    if (reported.size > 300) {
      const first = reported.values().next().value;
      if (first) reported.delete(first);
    }

    const cleanHeaders = filterHeaders(headers);
    if (location.origin && location.origin !== "null" && !cleanHeaders.Origin && !cleanHeaders.origin) {
      try {
        if (new URL(url).origin !== location.origin) {
          cleanHeaders.Origin = location.origin;
        }
      } catch {
        // ignore
      }
    }

    window.postMessage(
      {
        __linuxdm: "MEDIA_DETECTED",
        kind,
        url,
        mime,
        referrer: location.href,
        headers: cleanHeaders,
        children,
      },
      "*",
    );
  }

  function inspectManifestText(
    url: string,
    text: string,
    headers: Record<string, string>,
    mime?: string,
  ): void {
    if (!text || text.length > MAX_MANIFEST_BYTES) return;
    const kind = detectManifestKind(text.slice(0, PEEK_BYTES));
    if (!kind) return;
    const children = kind === "hls" ? extractHlsMasterChildren(text, url) : undefined;
    emitMedia(kind, url, headers, mime, children);
  }

  function headersFromFetchInit(input: RequestInfo | URL, init?: RequestInit): Record<string, string> {
    const out: Record<string, string> = {};
    const collect = (h: HeadersInit | undefined) => {
      if (!h) return;
      if (h instanceof Headers) {
        h.forEach((v, k) => {
          out[k] = v;
        });
      } else if (Array.isArray(h)) {
        for (const [k, v] of h) out[k] = v;
      } else {
        for (const [k, v] of Object.entries(h)) out[k] = v;
      }
    };
    if (input instanceof Request) collect(input.headers);
    collect(init?.headers);
    return out;
  }

  // 1. Observe window.fetch (streaming peek on first bytes to keep memory near zero)
  const origFetch = window.fetch;
  if (typeof origFetch === "function") {
    window.fetch = function linuxdmFetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
      const reqHeaders = headersFromFetchInit(input, init);
      const promise = origFetch.call(this, input, init);
      promise
        .then(async (resp) => {
          if (!resp || (!resp.ok && resp.status !== 206) || resp.type === "opaque") return;
          const rawUrl = resp.url || (typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
          let finalUrl = rawUrl;
          try {
            finalUrl = new URL(rawUrl, location.href).href;
          } catch {
            return;
          }
          if (!isHttpUrl(finalUrl)) return;

          const lenHeader = resp.headers.get("content-length");
          if (lenHeader) {
            const len = Number(lenHeader);
            if (Number.isFinite(len) && len > MAX_MANIFEST_BYTES) return;
          }

          const mime = resp.headers.get("content-type")?.split(";")[0].trim().toLowerCase();
          // Skip obvious binary assets unless URL hints at a playlist/manifest
          if (
            mime &&
            (mime.startsWith("font/") || mime.startsWith("video/") || mime.startsWith("audio/")) &&
            !mime.includes("mpegurl") &&
            !mime.includes("dash")
          ) {
            return;
          }

          let clone: Response;
          try {
            clone = resp.clone();
          } catch {
            return;
          }

          const reader = clone.body?.getReader();
          if (!reader) return;

          const chunks: Uint8Array[] = [];
          let total = 0;
          try {
            const first = await reader.read();
            if (first.done || !first.value) return;
            const headText = decoder.decode(first.value.subarray(0, PEEK_BYTES));
            const kind = detectManifestKind(headText);
            if (!kind) {
              void reader.cancel().catch(() => {});
              return;
            }
            chunks.push(first.value);
            total += first.value.byteLength;

            while (total < MAX_MANIFEST_BYTES) {
              const next = await reader.read();
              if (next.done) break;
              if (next.value) {
                chunks.push(next.value);
                total += next.value.byteLength;
              }
            }
            if (total >= MAX_MANIFEST_BYTES) {
              void reader.cancel().catch(() => {});
              return;
            }
          } catch {
            return;
          }

          const merged = new Uint8Array(total);
          let offset = 0;
          for (const c of chunks) {
            merged.set(c, offset);
            offset += c.byteLength;
          }
          inspectManifestText(finalUrl, decoder.decode(merged), reqHeaders, mime);
        })
        .catch(() => {});
      return promise;
    };
  }

  // 2. Observe XMLHttpRequest (used by hls.js, video.js, JWPlayer, Shaka, Plyr)
  interface XhrMeta {
    url: string;
    headers: Record<string, string>;
  }
  const xhrMeta = new WeakMap<XMLHttpRequest, XhrMeta>();
  const origOpen = XMLHttpRequest.prototype.open;
  const origSetHeader = XMLHttpRequest.prototype.setRequestHeader;
  const origSend = XMLHttpRequest.prototype.send;

  XMLHttpRequest.prototype.open = function linuxdmOpen(
    method: string,
    url: string | URL,
    async?: boolean,
    username?: string | null,
    password?: string | null,
  ): void {
    try {
      const resolved = new URL(String(url), location.href).href;
      xhrMeta.set(this, { url: resolved, headers: {} });
    } catch {
      xhrMeta.delete(this);
    }
    return origOpen.call(this, method, url, async ?? true, username ?? null, password ?? null);
  };

  XMLHttpRequest.prototype.setRequestHeader = function linuxdmSetHeader(name: string, value: string): void {
    const meta = xhrMeta.get(this);
    if (meta) meta.headers[name] = value;
    return origSetHeader.call(this, name, value);
  };

  XMLHttpRequest.prototype.send = function linuxdmSend(body?: Document | XMLHttpRequestBodyInit | null): void {
    const meta = xhrMeta.get(this);
    if (meta) {
      this.addEventListener(
        "load",
        () => {
          try {
            if (this.status !== 200 && this.status !== 206) return;
            const finalUrl = this.responseURL || meta.url;
            if (!isHttpUrl(finalUrl)) return;
            const mime = this.getResponseHeader("content-type")?.split(";")[0].trim().toLowerCase();

            if (this.responseType === "" || this.responseType === "text") {
              if (typeof this.responseText === "string") {
                inspectManifestText(finalUrl, this.responseText, meta.headers, mime);
              }
            } else if (this.responseType === "arraybuffer" && this.response instanceof ArrayBuffer) {
              if (this.response.byteLength > 0 && this.response.byteLength <= MAX_MANIFEST_BYTES) {
                const head = decoder.decode(
                  new Uint8Array(this.response, 0, Math.min(PEEK_BYTES, this.response.byteLength)),
                );
                if (detectManifestKind(head)) {
                  inspectManifestText(finalUrl, decoder.decode(new Uint8Array(this.response)), meta.headers, mime);
                }
              }
            }
          } catch {
            // ignore cross-origin or invalid state errors
          }
        },
        { once: true },
      );
    }
    return origSend.call(this, body);
  };

  // 3. Observe direct progressive <video>/<audio> elements (non-blob URLs)
  const checkMediaElement = (el: EventTarget | null) => {
    if (!(el instanceof HTMLMediaElement)) return;
    const src = el.currentSrc || el.src;
    if (!src || !isHttpUrl(src)) return;
    emitMedia("file", src, {}, el instanceof HTMLVideoElement ? "video/mp4" : "audio/mpeg");
  };
  document.addEventListener("loadedmetadata", (e) => checkMediaElement(e.target), true);
  document.addEventListener("play", (e) => checkMediaElement(e.target), true);
})();
