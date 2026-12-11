import { useEffect, useState } from "react";
import { api } from "../api";
import type {
  AppSettings,
  BrowserHostStatus,
  FileConflictPolicy,
  ProxyMode,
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
  const [extIdInput, setExtIdInput] = useState("");
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [importJson, setImportJson] = useState("");

  useEffect(() => {
    if (!open) return;
    setDraft(settings);
    setStatusMsg(null);
    api.getBrowserHosts().then(setHosts).catch(() => {});
  }, [open, settings]);

  const handleSave = async () => {
    await onSave(draft);
    onClose();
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
      setStatusMsg(`Installed ${written.length} native host manifest(s).`);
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
      setStatusMsg(`Imported settings and ${count} download(s).`);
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
          <button type="button" className="btn btn-primary" autoFocus onClick={handleSave}>
            Save Settings
          </button>
        </>
      }
    >
      <div className="tabs" role="tablist">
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

      {statusMsg && <div className="notice-box info">{statusMsg}</div>}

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
        <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          <div className="field">
            <label htmlFor="set-default-dir">Default Download Folder</label>
            <input
              id="set-default-dir"
              value={draft.default_save_dir}
              onChange={(e) => setDraft({ ...draft, default_save_dir: e.target.value })}
            />
          </div>
          {draft.category_rules.map((rule, idx) => (
            <div
              key={rule.category}
              style={{
                display: "grid",
                gridTemplateColumns: "110px 1fr 1fr",
                gap: 8,
                alignItems: "center",
              }}
            >
              <strong style={{ textTransform: "capitalize" }}>{rule.category}</strong>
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

      {tab === "network" && (
        <div className="form-grid">
          <div className="field">
            <label htmlFor="set-conns">Default Connections per Download (1–32)</label>
            <input
              id="set-conns"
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
              type="number"
              min={1}
              max={20}
              value={draft.max_simultaneous_downloads}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  max_simultaneous_downloads: Math.max(1, Math.min(20, Number(e.target.value) || 3)),
                })
              }
            />
          </div>
          <div className="field">
            <label htmlFor="set-speed">Global Speed Limit (KiB/s, blank = unlimited)</label>
            <input
              id="set-speed"
              type="number"
              min={0}
              placeholder="Unlimited"
              value={draft.global_speed_limit ? Math.round(draft.global_speed_limit / 1024) : ""}
              onChange={(e) => {
                const v = Number(e.target.value);
                setDraft({ ...draft, global_speed_limit: v > 0 ? Math.round(v * 1024) : null });
              }}
            />
          </div>
          <div className="field">
            <label htmlFor="set-retries">Max Retries per Segment</label>
            <input
              id="set-retries"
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
        <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          <div style={{ display: "flex", gap: 8, alignItems: "flex-end" }}>
            <div className="field" style={{ flex: 1 }}>
              <label htmlFor="set-ext-id">
                Chrome Extension ID(s) (optional, comma-separated for unpacked dev builds)
              </label>
              <input
                id="set-ext-id"
                placeholder="Leave blank for default published extension ID"
                value={extIdInput}
                onChange={(e) => setExtIdInput(e.target.value)}
              />
            </div>
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => handleInstallHost([])}
            >
              Install / Repair All Detected
            </button>
          </div>

          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            {hosts.map((b) => {
              const installed = b.installed_user || b.installed_system;
              return (
                <div
                  key={b.id}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 10,
                    padding: "8px 10px",
                    border: "1px solid var(--border)",
                    borderRadius: 6,
                    background: "var(--bg-window)",
                  }}
                >
                  <div>
                    <strong>{b.name}</strong>{" "}
                    <span
                      className={`status-pill ${installed ? "status-finished" : "status-paused"}`}
                      style={{ marginLeft: 6 }}
                    >
                      {installed ? "Installed" : b.detected ? "Not installed" : "Not detected"}
                    </span>
                    {b.sandboxed_warning && (
                      <div style={{ fontSize: 11, color: "var(--warning)", marginTop: 3 }}>
                        {b.sandboxed_warning}
                      </div>
                    )}
                  </div>
                  <button
                    type="button"
                    className="btn"
                    onClick={() => handleInstallHost([b.id])}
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
        <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          <div>
            <button type="button" className="btn" onClick={handleExport}>
              Export Settings &amp; Download List (JSON)
            </button>
          </div>
          <div className="field">
            <label htmlFor="set-import">Import JSON Backup</label>
            <textarea
              id="set-import"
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
              onClick={handleImport}
            >
              Import JSON
            </button>
          </div>
        </div>
      )}
    </ModalDialog>
  );
}
