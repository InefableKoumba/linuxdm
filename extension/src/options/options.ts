import "@fontsource-variable/public-sans";
import "@fontsource-variable/jetbrains-mono";
import { loadRules, saveRules } from "../shared/storage";
import { DEFAULT_RULES, type CaptureRules } from "../shared/types";

const form = document.getElementById("rules-form") as HTMLFormElement;
const enabledEl = document.getElementById("opt-enabled") as HTMLInputElement;
const silentEl = document.getElementById("opt-silent") as HTMLInputElement;
const altEl = document.getElementById("opt-alt") as HTMLInputElement;
const detectMediaEl = document.getElementById("opt-detect-media") as HTMLInputElement;
const videoButtonEl = document.getElementById("opt-video-button") as HTMLInputElement;
const minSizeEl = document.getElementById("opt-min-size") as HTMLInputElement;
const extensionsEl = document.getElementById("opt-extensions") as HTMLTextAreaElement;
const mimesEl = document.getElementById("opt-mimes") as HTMLTextAreaElement;
const allowEl = document.getElementById("opt-allow") as HTMLTextAreaElement;
const blockEl = document.getElementById("opt-block") as HTMLTextAreaElement;
const resetBtn = document.getElementById("reset-btn") as HTMLButtonElement;
const statusEl = document.getElementById("save-status") as HTMLElement;

const hasChromeStorage = typeof chrome !== "undefined" && Boolean(chrome.storage?.sync);

function populate(rules: CaptureRules): void {
  enabledEl.checked = rules.enabled;
  silentEl.checked = rules.silentMode;
  altEl.checked = rules.altKeyBypass;
  detectMediaEl.checked = rules.detectMedia;
  videoButtonEl.checked = rules.showVideoButton;
  minSizeEl.value = String(Math.round(rules.minSizeBytes / 1024));
  extensionsEl.value = rules.extensions.join(", ");
  mimesEl.value = rules.mimeTypes.join("\n");
  allowEl.value = rules.allowSites.join("\n");
  blockEl.value = rules.blockSites.join("\n");
}

function splitLines(raw: string): string[] {
  return raw
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter(Boolean);
}

form.addEventListener("submit", async (e) => {
  e.preventDefault();
  const next: CaptureRules = {
    enabled: enabledEl.checked,
    silentMode: silentEl.checked,
    altKeyBypass: altEl.checked,
    minSizeBytes: Math.max(0, Number(minSizeEl.value) || 0) * 1024,
    extensions: extensionsEl.value
      .split(",")
      .map((s) => s.trim().toLowerCase().replace(/^\./, ""))
      .filter(Boolean),
    mimeTypes: splitLines(mimesEl.value),
    allowSites: splitLines(allowEl.value),
    blockSites: splitLines(blockEl.value),
    detectMedia: detectMediaEl.checked,
    showVideoButton: videoButtonEl.checked,
  };
  if (hasChromeStorage) {
    await saveRules(next);
    await chrome.runtime.sendMessage({ type: "LINUXDM_RULES_UPDATED" }).catch(() => {});
  }
  statusEl.textContent = "Rules saved.";
  setTimeout(() => {
    statusEl.textContent = "";
  }, 2500);
});

resetBtn.addEventListener("click", async () => {
  populate(DEFAULT_RULES);
  if (hasChromeStorage) {
    await saveRules(DEFAULT_RULES);
    await chrome.runtime.sendMessage({ type: "LINUXDM_RULES_UPDATED" }).catch(() => {});
  }
  statusEl.textContent = "Defaults restored.";
});

void (async () => {
  const rules = hasChromeStorage ? await loadRules() : DEFAULT_RULES;
  populate(rules);
})();
