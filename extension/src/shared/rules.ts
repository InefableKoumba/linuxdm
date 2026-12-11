import type { CaptureRules } from "./types";

const SKIPPED_SCHEMES = new Set([
  "blob:",
  "data:",
  "file:",
  "chrome:",
  "chrome-extension:",
  "moz-extension:",
  "edge:",
  "about:",
  "javascript:",
]);

export interface DownloadCandidate {
  url: string;
  finalUrl?: string;
  filename?: string;
  mime?: string;
  fileSize?: number;
  referrer?: string;
}

/**
 * Check whether a URL has a supported http/https scheme (EXT-04).
 */
export function isCapturableScheme(rawUrl: string): boolean {
  try {
    const parsed = new URL(rawUrl);
    if (SKIPPED_SCHEMES.has(parsed.protocol)) {
      return false;
    }
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}

export function extractExtension(filenameOrUrl: string): string {
  const clean = filenameOrUrl.split("?")[0].split("#")[0];
  const lastSlash = Math.max(clean.lastIndexOf("/"), clean.lastIndexOf("\\"));
  const base = lastSlash >= 0 ? clean.slice(lastSlash + 1) : clean;
  const dot = base.lastIndexOf(".");
  if (dot <= 0 || dot === base.length - 1) return "";
  return base.slice(dot + 1).toLowerCase();
}

export function hostMatchesList(hostname: string, patterns: string[]): boolean {
  const h = hostname.toLowerCase();
  return patterns.some((raw) => {
    const p = raw.trim().toLowerCase().replace(/^\*\./, "");
    if (!p) return false;
    return h === p || h.endsWith(`.${p}`);
  });
}

/**
 * Evaluate whether LinuxDM should intercept this browser download (EXT-03, EXT-04).
 */
export function shouldCaptureDownload(
  candidate: DownloadCandidate,
  rules: CaptureRules,
  altBypassActive = false,
): { capture: boolean; reason: string } {
  if (!rules.enabled) {
    return { capture: false, reason: "capture_disabled" };
  }
  if (rules.altKeyBypass && altBypassActive) {
    return { capture: false, reason: "alt_key_bypass" };
  }

  const effectiveUrl = candidate.finalUrl || candidate.url;
  if (!isCapturableScheme(effectiveUrl)) {
    return { capture: false, reason: "unsupported_scheme" };
  }

  let hostname = "";
  try {
    hostname = new URL(effectiveUrl).hostname;
  } catch {
    return { capture: false, reason: "invalid_url" };
  }

  let refHost = "";
  if (candidate.referrer) {
    try {
      refHost = new URL(candidate.referrer).hostname;
    } catch {
      refHost = "";
    }
  }

  if (
    hostMatchesList(hostname, rules.blockSites) ||
    (refHost && hostMatchesList(refHost, rules.blockSites))
  ) {
    return { capture: false, reason: "site_blocked" };
  }

  if (
    hostMatchesList(hostname, rules.allowSites) ||
    (refHost && hostMatchesList(refHost, rules.allowSites))
  ) {
    return { capture: true, reason: "site_allowed" };
  }

  // Min size check only when the browser actually knows fileSize (> 0)
  if (
    rules.minSizeBytes > 0 &&
    typeof candidate.fileSize === "number" &&
    candidate.fileSize > 0 &&
    candidate.fileSize < rules.minSizeBytes
  ) {
    return { capture: false, reason: "below_min_size" };
  }

  const ext =
    (candidate.filename ? extractExtension(candidate.filename) : "") ||
    extractExtension(effectiveUrl);

  if (ext && rules.extensions.some((e) => e.toLowerCase() === ext)) {
    return { capture: true, reason: "extension_match" };
  }

  const mime = (candidate.mime || "").toLowerCase();
  if (
    mime &&
    rules.mimeTypes.some((m) => {
      const norm = m.trim().toLowerCase();
      if (!norm) return false;
      return norm.endsWith("/") ? mime.startsWith(norm) : mime === norm;
    })
  ) {
    return { capture: true, reason: "mime_match" };
  }

  return { capture: false, reason: "no_rule_match" };
}
