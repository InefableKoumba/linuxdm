import { useEffect, useState } from "react";
import { Download as DownloadIcon, Info, Upload } from "lucide-react";
import { api } from "../api";
import { DEMO_BROWSER_HOSTS, isDemoPreviewMode } from "../previewData";
import type {
  AppSettings,
  BrowserHostStatus,
  FileConflictPolicy,
  ProxyMode,
  YtdlpStatus,
} from "../types";
import { ModalDialog } from "./ModalDialog";

interface SettingsModalProps {
  open: boolean;
  settings: AppSettings;
  onClose: () => void;
  onSave: (settings: AppSettings) => Promise<void>;
  onImported: () => void;
}

type TabKey = "general" | "folders" | "network" | "browsers" | "backup";

export function SettingsModal({
  open,
  settings,
  onClose,
  onSave,
  onImported,
}: SettingsModalProps) {
  const [tab, setTab] = useState<TabKey>("general");
  const [draft, setDraft] = useState<AppSettings>(settings);
  const [hosts, setHosts] = useState<BrowserHostStatus[]>([]);
  const [ytdlp, setYtdlp] = useState<YtdlpStatus | null>(null);
  const [installingYtdlp, setInstallingYtdlp] = useState(false);
  const [extIdInput, setExtIdInput] = useState("");
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [importJson, setImportJson] = useState("");

  useEffect(() => {
    if (!open) return;
    setDraft(settings);
    setStatusMsg(null);
    api
      .getBrowserHosts()
      .then(setHosts)
      .catch(() => {
        if (isDemoPreviewMode()) setHosts(DEMO_BROWSER_HOSTS);
      });
    api
      .getYtdlpStatus()
      .then(setYtdlp)
      .catch(() => {
        if (isDemoPreviewMode()) {
          setYtdlp({
            available: true,
            managed: true,
            path: "~/.local/share/linuxdm/bin/yt-dlp",
            version: "2026.12.01",
            js_runtime: "node",
            ffmpeg_available: true,
          });
        }
      });
  }, [open, settings]);

  const handleSave = async () => {
    await onSave(draft);
    onClose();
  };

  const handleInstallYtdlp = async () => {
    setInstallingYtdlp(true);
    setStatusMsg(null);
    try {
      const updated = await api.installYtdlp();
      setYtdlp(updated);
      setStatusMsg(
        `Installed verified yt-dlp${updated.version ? ` ${updated.version}` : ""} for YouTube & web video downloads.`,
      );
    } catch (e) {
      setStatusMsg(`yt-dlp install failed: ${String(e)}`);
    } finally {
      setInstallingYtdlp(false);
    }
  };

  const handleInstallHost = async (browserIds: string[]) => {
    setStatusMsg(null);
    try {
      const extIds = extIdInput
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
      const written = await api.installBrowserHosts(browserIds, extIds);
      const refreshed = await api.getBrowserHosts();
      setHosts(refreshed);
      setStatusMsg(
        `Installed ${written.length} native host ${written.length === 1 ? "manifest" : "manifests"}.`,
      );
    } catch (e) {
      setStatusMsg(`Error: ${String(e)}`);
    }
  };

  const handleExport = async () => {
    try {
      const json = await api.exportBundle();
      const blob = new Blob([json], { type: "application/json" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "linuxdm-backup.json";
      a.click();
      URL.revokeObjectURL(url);
      setStatusMsg("Exported settings and download list to linuxdm-backup.json.");
    } catch (e) {
      setStatusMsg(`Export failed: ${String(e)}`);
    }
  };

  const handleImport = async () => {
    if (!importJson.trim()) return;
    try {
      const count = await api.importBundle(importJson);
      setStatusMsg(
        `Imported settings and ${count} ${count === 1 ? "download" : "downloads"}.`,
      );
      onImported();
    } catch (e) {
      setStatusMsg(`Import failed: ${String(e)}`);
    }
  };

  return (
    <ModalDialog
      open={open}
      title="Settings"
      wide
      onClose={onClose}
      footer={
        <>
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
          <button type="button" className="btn btn-primary" autoFocus onClick={() => void handleSave()}>
            Save Settings
          </button>
        </>
      }
    >
      <div className="tabs" role="tablist" aria-label="Settings sections">
        {(
          [
            ["general", "General"],
            ["folders", "Categories & Folders"],
            ["network", "Speed & Proxy"],
            ["browsers", "Browser Integration"],
            ["backup", "Import / Export"],
          ] as [TabKey, string][]
        ).map(([key, label]) => (
          <button
            key={key}
            type="button"
            role="tab"
            aria-selected={tab === key}
            className={`tab-btn${tab === key ? " active" : ""}`}
            onClick={() => setTab(key)}
          >
            {label}
          </button>
        ))}
      </div>

      {statusMsg && (
        <div className="notice-box info" role="status">
          <Info size={15} aria-hidden="true" />
          <span>{statusMsg}</span>
        </div>
      )}

      {tab === "general" && (
        <div className="form-grid">
          <div className="field">
            <label htmlFor="set-theme">Theme</label>
            <select
              id="set-theme"
              value={draft.theme}
              onChange={(e) =>
                setDraft({ ...draft, theme: e.target.value as AppSettings["theme"] })
              }
            >
              <option value="system">Follow System (Light / Dark)</option>
              <option value="light">Light</option>
              <option value="dark">Dark</option>
            </select>
          </div>
          <div className="field">
            <label htmlFor="set-conflict">When File Already Exists</label>
            <select
              id="set-conflict"
              value={draft.conflict_policy}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  conflict_policy: e.target.value as FileConflictPolicy,
                })
              }
            >
              <option value="rename">Rename automatically (file (1).ext)</option>
              <option value="overwrite">Overwrite existing file</option>
              <option value="ask">Fail / Ask before overwriting</option>
            </select>
          </div>
          <div className="field full">
            <label className="checkbox-row">
              <input
                type="checkbox"
                checked={draft.start_at_login}
                onChange={(e) => setDraft({ ...draft, start_at_login: e.target.checked })}
              />
              <span>Start LinuxDM automatically at login (XDG autostart)</span>
            </label>
          </div>
          <div className="field full">
            <label className="checkbox-row">
              <input
                type="checkbox"
                checked={draft.close_to_tray}
                onChange={(e) => setDraft({ ...draft, close_to_tray: e.target.checked })}
              />
              <span>Keep running in system tray when closing main window</span>
            </label>
          </div>
          <div className="field full">
            <label className="checkbox-row">
              <input
                type="checkbox"
                checked={draft.silent_capture}
                onChange={(e) => setDraft({ ...draft, silent_capture: e.target.checked })}
              />
              <span>Silent mode: start browser-captured downloads immediately without dialog</span>
            </label>
          </div>
        </div>
      )}

      {tab === "folders" && (
        <div className="stack-col">
          <div className="field">
            <label htmlFor="set-default-dir">Default Download Folder</label>
            <input
              id="set-default-dir"
              className="mono"
              value={draft.default_save_dir}
              onChange={(e) => setDraft({ ...draft, default_save_dir: e.target.value })}
            />
          </div>

          {draft.category_rules.length > 0 && (
            <div className="stack-col">
              <div className="category-rule-header">
                <span>Category</span>
                <span>Target Folder</span>
                <span>File Extensions</span>
              </div>
              {draft.category_rules.map((rule, idx) => (
                <div key={rule.category} className="category-rule-row">
                  <span className="category-rule-name">{rule.category}</span>
                  <input
                    aria-label={`${rule.category} folder`}
                    value={rule.folder}
                    onChange={(e) => {
                      const rules = [...draft.category_rules];
                      rules[idx] = { ...rule, folder: e.target.value };
                      setDraft({ ...draft, category_rules: rules });
                    }}
                  />
                  <input
                    aria-label={`${rule.category} extensions`}
                    placeholder="zip, tar, gz"
                    value={rule.extensions.join(", ")}
                    onChange={(e) => {
                      const rules = [...draft.category_rules];
                      rules[idx] = {
                        ...rule,
                        extensions: e.target.value
                          .split(",")
                          .map((s) => s.trim().toLowerCase().replace(/^\./, ""))
                          .filter(Boolean),
                      };
                      setDraft({ ...draft, category_rules: rules });
                    }}
                  />
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {tab === "network" && (
        <div className="form-grid">
          <div className="field">
            <label htmlFor="set-conns">Default Connections per Download (1–32)</label>
            <input
              id="set-conns"
              className="tabular"
              type="number"
              min={1}
              max={32}
              value={draft.default_connections}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  default_connections: Math.max(1, Math.min(32, Number(e.target.value) || 8)),
                })
              }
            />
          </div>
          <div className="field">
            <label htmlFor="set-parallel">Max Simultaneous Downloads</label>
            <input
              id="set-parallel"
              className="tabular"
              type="number"
              min={1}
              max={20}
              value={draft.max_simultaneous_downloads}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  max_simultaneous_downloads: Math.max(
                    1,
                    Math.min(20, Number(e.target.value) || 3),
                  ),
                })
              }
            />
          </div>
          <div className="field">
            <label htmlFor="set-speed">Global Speed Limit (KiB/s, blank = unlimited)</label>
            <input
              id="set-speed"
              className="tabular"
              type="number"
              min={0}
              placeholder="Unlimited"
              value={draft.global_speed_limit ? Math.round(draft.global_speed_limit / 1024) : ""}
              onChange={(e) => {
                const v = Number(e.target.value);
                setDraft({
                  ...draft,
                  global_speed_limit: v > 0 ? Math.round(v * 1024) : null,
                });
              }}
            />
          </div>
          <div className="field">
            <label htmlFor="set-retries">Max Retries per Segment</label>
            <input
              id="set-retries"
              className="tabular"
              type="number"
              min={1}
              max={50}
              value={draft.max_retries_per_segment}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  max_retries_per_segment: Math.max(1, Number(e.target.value) || 10),
                })
              }
            />
          </div>
          <div className="field">
            <label htmlFor="set-proxy-mode">Proxy Mode</label>
            <select
              id="set-proxy-mode"
              value={draft.proxy.mode}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  proxy: { ...draft.proxy, mode: e.target.value as ProxyMode },
                })
              }
            >
              <option value="system">Use System Proxy</option>
              <option value="none">Direct Connection (No Proxy)</option>
              <option value="manual">Manual Proxy (HTTP / HTTPS / SOCKS5)</option>
            </select>
          </div>
          <div className="field">
            <label htmlFor="set-proxy-url">Proxy URL</label>
            <input
              id="set-proxy-url"
              className="mono"
              disabled={draft.proxy.mode !== "manual"}
              placeholder="socks5://127.0.0.1:1080"
              value={draft.proxy.url ?? ""}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  proxy: { ...draft.proxy, url: e.target.value || null },
                })
              }
            />
          </div>
        </div>
      )}

      {tab === "browsers" && (
        <div className="stack-col">
          <div className="browser-host-row">
            <div className="browser-host-main">
              <div className="browser-host-head">
                <strong>Video Extractor (yt-dlp)</strong>
                <span
                  className={`status-tag ${ytdlp?.available ? "status-finished" : "status-paused"}`}
                >
                  {ytdlp?.available
                    ? `${ytdlp.managed ? "Managed" : "System"}${ytdlp.version ? ` • ${ytdlp.version}` : ""}`
                    : "Not installed"}
                </span>
              </div>
              <span className="browser-host-meta">
                Enables YouTube &amp; 1,000+ video sites
                {ytdlp
                  ? ` • JS runtime: ${ytdlp.js_runtime ?? "none"} • ffmpeg: ${ytdlp.ffmpeg_available ? "ready" : "missing"}`
                  : ""}
              </span>
              {ytdlp && !ytdlp.js_runtime && (
                <span className="browser-host-warn">
                  Install Deno or Node.js so YouTube JS challenges work for all qualities.
                </span>
              )}
            </div>
            <button
              type="button"
              className="btn btn-compact"
              disabled={installingYtdlp}
              onClick={() => void handleInstallYtdlp()}
            >
              {installingYtdlp
                ? "Installing…"
                : ytdlp?.available
                  ? "Update yt-dlp"
                  : "Install yt-dlp"}
            </button>
          </div>

          <div className="browser-install-bar">
            <div className="field">
              <label htmlFor="set-ext-id">
                Chrome Extension ID(s) (optional, comma-separated for unpacked builds)
              </label>
              <input
                id="set-ext-id"
                className="mono"
                placeholder="Leave blank for default published extension ID"
                value={extIdInput}
                onChange={(e) => setExtIdInput(e.target.value)}
              />
            </div>
            <button
              type="button"
              className="btn"
              onClick={() => void handleInstallHost([])}
            >
              Install / Repair All
            </button>
          </div>

          <div className="stack-col">
            {hosts.map((b) => {
              const installed = b.installed_user || b.installed_system;
              return (
                <div key={b.id} className="browser-host-row">
                  <div className="browser-host-main">
                    <div className="browser-host-head">
                      <strong>{b.name}</strong>
                      <span
                        className={`status-tag ${installed ? "status-finished" : "status-paused"}`}
                      >
                        {installed ? "Installed" : b.detected ? "Not installed" : "Not detected"}
                      </span>
                    </div>
                    {b.sandboxed_warning && (
                      <span className="browser-host-warn">{b.sandboxed_warning}</span>
                    )}
                  </div>
                  <button
                    type="button"
                    className="btn btn-compact"
                    onClick={() => void handleInstallHost([b.id])}
                  >
                    {installed ? "Repair" : "Install Host"}
                  </button>
                </div>
              );
            })}
          </div>
        </div>
      )}

      {tab === "backup" && (
        <div className="stack-col">
          <div>
            <button type="button" className="btn" onClick={() => void handleExport()}>
              <DownloadIcon size={14} aria-hidden="true" /> Export Settings &amp; Download List (JSON)
            </button>
          </div>
          <div className="field">
            <label htmlFor="set-import">Import JSON Backup</label>
            <textarea
              id="set-import"
              className="mono"
              rows={6}
              placeholder="Paste exported LinuxDM JSON bundle here…"
              value={importJson}
              onChange={(e) => setImportJson(e.target.value)}
            />
          </div>
          <div>
            <button
              type="button"
              className="btn btn-primary"
              disabled={!importJson.trim()}
              onClick={() => void handleImport()}
            >
              <Upload size={14} aria-hidden="true" /> Import JSON
            </button>
          </div>
        </div>
      )}
    </ModalDialog>
  );
}
