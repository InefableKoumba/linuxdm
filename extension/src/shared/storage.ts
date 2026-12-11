import { DEFAULT_RULES, type CaptureRules } from "./types";

const RULES_KEY = "captureRules";
const NOTICE_SHOWN_KEY = "fallbackNoticeShown";
const ALT_BYPASS_TS_KEY = "altBypassTimestamp";

export async function loadRules(): Promise<CaptureRules> {
  const data = await chrome.storage.local.get(RULES_KEY);
  const stored = data[RULES_KEY] as Partial<CaptureRules> | undefined;
  return {
    ...DEFAULT_RULES,
    ...stored,
    extensions: stored?.extensions ?? DEFAULT_RULES.extensions,
    mimeTypes: stored?.mimeTypes ?? DEFAULT_RULES.mimeTypes,
    allowSites: stored?.allowSites ?? DEFAULT_RULES.allowSites,
    blockSites: stored?.blockSites ?? DEFAULT_RULES.blockSites,
    detectMedia: stored?.detectMedia ?? DEFAULT_RULES.detectMedia,
    showVideoButton: stored?.showVideoButton ?? DEFAULT_RULES.showVideoButton,
  };
}

export async function saveRules(rules: CaptureRules): Promise<void> {
  await chrome.storage.local.set({ [RULES_KEY]: rules });
}

export async function hasShownFallbackNotice(): Promise<boolean> {
  const data = await chrome.storage.local.get(NOTICE_SHOWN_KEY);
  return Boolean(data[NOTICE_SHOWN_KEY]);
}

export async function markFallbackNoticeShown(): Promise<void> {
  await chrome.storage.local.set({ [NOTICE_SHOWN_KEY]: true });
}

export async function recordAltKeyClick(): Promise<void> {
  await chrome.storage.session.set({ [ALT_BYPASS_TS_KEY]: Date.now() });
}

export async function isAltBypassRecent(windowMs = 4000): Promise<boolean> {
  const data = await chrome.storage.session.get(ALT_BYPASS_TS_KEY);
  const ts = Number(data[ALT_BYPASS_TS_KEY] ?? 0);
  if (!ts) return false;
  return Date.now() - ts <= windowMs;
}
