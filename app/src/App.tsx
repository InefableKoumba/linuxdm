import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Gauge,
  Pause,
  Play,
  Plus,
  Search,
  Settings,
  Trash2,
  PauseCircle,
  PlayCircle,
} from "lucide-react";
import { api } from "./api";
import { BatchPickerModal } from "./components/BatchPickerModal";
import { DownloadTable } from "./components/DownloadTable";
import { ModalDialog } from "./components/ModalDialog";
import { NewDownloadModal } from "./components/NewDownloadModal";
import { ProgressModal } from "./components/ProgressModal";
import { QueueModal } from "./components/QueueModal";
import { RefreshLinkModal } from "./components/RefreshLinkModal";
import { SettingsModal } from "./components/SettingsModal";
import { Sidebar, type FilterSelection } from "./components/Sidebar";
import { formatSpeed } from "./format";
import type {
  AddDownloadRequest,
  AppSettings,
  BatchCapturePayload,
  Download,
  OnCompleteAction,
  ProgressSnapshot,
  Queue,
} from "./types";

const DEFAULT_SETTINGS: AppSettings = {
  default_save_dir: "~/Downloads",
  category_rules: [],
  default_connections: 8,
  max_simultaneous_downloads: 3,
  global_speed_limit: null,
  start_at_login: false,
  conflict_policy: "rename",
  silent_capture: false,
  close_to_tray: true,
  clipboard_watch: false,
  theme: "system",
  max_retries_per_segment: 10,
  max_retry_backoff_secs: 60,
  proxy: { mode: "system", url: null, username: null, password: null },
};

export function App() {
  const [downloads, setDownloads] = useState<Download[]>([]);
  const [queues, setQueues] = useState<Queue[]>([]);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [progressMap, setProgressMap] = useState<Record<number, ProgressSnapshot>>({});
  const [totalSpeed, setTotalSpeed] = useState(0);
  const [activeCount, setActiveCount] = useState(0);

  const [filter, setFilter] = useState<FilterSelection>({ kind: "all" });
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<number | null>(null);

  const [newDlOpen, setNewDlOpen] = useState(false);
  const [newDlPrefill, setNewDlPrefill] = useState<AddDownloadRequest | null>(null);
  const [progressDlId, setProgressDlId] = useState<number | null>(null);
  const [batchPayload, setBatchPayload] = useState<BatchCapturePayload | null>(null);
  const [refreshDl, setRefreshDl] = useState<Download | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Download | null>(null);
  const [deleteFileOnDisk, setDeleteFileOnDisk] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [queueModalOpen, setQueueModalOpen] = useState(false);
  const [editingQueue, setEditingQueue] = useState<Queue | null>(null);
  const [countdown, setCountdown] = useState<{
    queueName: string;
    action: OnCompleteAction;
    remaining: number;
  } | null>(null);

  const searchRef = useRef<HTMLInputElement>(null);

  const loadAll = useCallback(async () => {
    try {
      const [dls, qs, st] = await Promise.all([
        api.listDownloads(),
        api.listQueues(),
        api.getSettings(),
      ]);
      setDownloads(dls);
      setQueues(qs);
      setSettings(st);
    } catch {
      // Running in browser preview without Tauri runtime
    }
  }, []);

  useEffect(() => {
    loadAll();
  }, [loadAll]);

  // Apply light/dark/system theme override on :root
  useEffect(() => {
    const root = document.documentElement;
    if (settings.theme === "system") {
      root.removeAttribute("data-theme");
    } else {
      root.setAttribute("data-theme", settings.theme);
    }
  }, [settings.theme]);

  // Subscribe to core engine events pushed by Tauri backend
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    api
      .onEngineEvent((event) => {
        switch (event.type) {
          case "download_added":
            setDownloads((prev) => [event.download, ...prev.filter((d) => d.id !== event.download.id)]);
            break;
          case "download_updated":
          case "download_finished":
          case "download_error":
            setDownloads((prev) =>
              prev.map((d) => (d.id === event.download.id ? event.download : d)),
            );
            break;
          case "download_deleted":
            setDownloads((prev) => prev.filter((d) => d.id !== event.download_id));
            setSelectedId((prev) => (prev === event.download_id ? null : prev));
            break;
          case "download_progress":
            setProgressMap((prev) => ({
              ...prev,
              [event.progress.download_id]: event.progress,
            }));
            break;
          case "total_speed":
            setTotalSpeed(event.speed_bps);
            setActiveCount(event.active_count);
            break;
          case "prompt_new_download":
            setNewDlPrefill(event.request);
            setNewDlOpen(true);
            break;
          case "prompt_batch_picker":
            setBatchPayload(event.payload);
            break;
          case "queue_action_countdown":
            if (event.action === "quit" || event.action === "suspend" || event.action === "shutdown") {
              setCountdown({
                queueName: event.queue_name,
                action: event.action,
                remaining: event.seconds,
              });
            }
            break;
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      unlisten?.();
    };
  }, []);

  // Cancellable 60-second countdown for queue post-completion power actions (Q-04)
  useEffect(() => {
    if (!countdown) return;
    if (countdown.remaining <= 0) {
      const action = countdown.action;
      setCountdown(null);
      api.executeQueueAction(action).catch(() => {});
      return;
    }
    const t = setTimeout(() => {
      setCountdown((prev) => (prev ? { ...prev, remaining: prev.remaining - 1 } : null));
    }, 1000);
    return () => clearTimeout(t);
  }, [countdown]);

  const selectedDownload = useMemo(
    () => downloads.find((d) => d.id === selectedId) ?? null,
    [downloads, selectedId],
  );

  // Global keyboard shortcuts (UI-10: Ctrl+N, Space, Delete, Ctrl+F, Ctrl+,)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      const inInput = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "n") {
        e.preventDefault();
        setNewDlPrefill(null);
        setNewDlOpen(true);
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        searchRef.current?.focus();
      } else if ((e.ctrlKey || e.metaKey) && e.key === ",") {
        e.preventDefault();
        setSettingsOpen(true);
      } else if (!inInput && e.code === "Space" && selectedDownload) {
        e.preventDefault();
        if (selectedDownload.status === "downloading" || selectedDownload.status === "queued") {
          api.pauseDownload(selectedDownload.id);
        } else if (selectedDownload.status !== "finished") {
          api.resumeDownload(selectedDownload.id);
        }
      } else if (!inInput && e.key === "Delete" && selectedDownload) {
        e.preventDefault();
        setDeleteFileOnDisk(false);
        setDeleteTarget(selectedDownload);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectedDownload]);

  const filteredDownloads = useMemo(() => {
    const q = search.trim().toLowerCase();
    return downloads.filter((dl) => {
      if (filter.kind === "status") {
        if (filter.status === "unfinished") {
          if (dl.status === "finished") return false;
        } else if (dl.status !== filter.status) {
          return false;
        }
      } else if (filter.kind === "category" && dl.category !== filter.category) {
        return false;
      } else if (filter.kind === "queue" && dl.queue_id !== filter.queueId) {
        return false;
      }
      if (!q) return true;
      return (
        dl.file_name.toLowerCase().includes(q) ||
        dl.url.toLowerCase().includes(q) ||
        dl.category.toLowerCase().includes(q)
      );
    });
  }, [downloads, filter, search]);

  const progressDownload = useMemo(
    () => downloads.find((d) => d.id === progressDlId) ?? null,
    [downloads, progressDlId],
  );

  const cycleGlobalSpeedLimit = async () => {
    const presets: (number | null)[] = [null, 512 * 1024, 2 * 1024 * 1024, 10 * 1024 * 1024];
    const idx = presets.findIndex((p) => p === settings.global_speed_limit);
    const next = presets[(idx + 1) % presets.length];
    await api.setGlobalSpeedLimit(next);
    setSettings((s) => ({ ...s, global_speed_limit: next }));
  };

  return (
    <div className="app-shell">
      {/* Top Toolbar */}
      <header className="toolbar">
        <div className="toolbar-group">
          <button
            type="button"
            className="btn btn-primary"
            title="Add URL (Ctrl+N)"
            onClick={() => {
              setNewDlPrefill(null);
              setNewDlOpen(true);
            }}
          >
            <Plus size={15} /> Add URL
          </button>
        </div>

        <div className="toolbar-sep" />

        <div className="toolbar-group">
          <button
            type="button"
            className="btn"
            disabled={
              !selectedDownload ||
              selectedDownload.status === "downloading" ||
              selectedDownload.status === "finished"
            }
            onClick={() => selectedDownload && api.resumeDownload(selectedDownload.id)}
          >
            <Play size={14} /> Resume
          </button>
          <button
            type="button"
            className="btn"
            disabled={
              !selectedDownload ||
              (selectedDownload.status !== "downloading" && selectedDownload.status !== "queued")
            }
            onClick={() => selectedDownload && api.pauseDownload(selectedDownload.id)}
          >
            <Pause size={14} /> Pause
          </button>
          <button
            type="button"
            className="btn btn-danger"
            disabled={!selectedDownload}
            onClick={() => {
              if (!selectedDownload) return;
              setDeleteFileOnDisk(false);
              setDeleteTarget(selectedDownload);
            }}
          >
            <Trash2 size={14} /> Delete
          </button>
        </div>

        <div className="toolbar-sep" />

        <div className="toolbar-group">
          <button type="button" className="btn btn-ghost" title="Resume All" onClick={() => api.resumeAll()}>
            <PlayCircle size={15} /> Resume All
          </button>
          <button type="button" className="btn btn-ghost" title="Pause All" onClick={() => api.pauseAll()}>
            <PauseCircle size={15} /> Pause All
          </button>
        </div>

        <div className="toolbar-spacer" />

        <label className="search-box">
          <Search size={14} color="var(--text-muted)" />
          <input
            ref={searchRef}
            type="search"
            aria-label="Search downloads"
            placeholder="Search downloads (Ctrl+F)"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        </label>

        <button
          type="button"
          className="btn btn-icon"
          title="Settings (Ctrl+,)"
          aria-label="Open Settings"
          onClick={() => setSettingsOpen(true)}
        >
          <Settings size={15} />
        </button>
      </header>

      {/* Main Split Workspace */}
      <div className="workspace">
        <Sidebar
          downloads={downloads}
          queues={queues}
          filter={filter}
          onSelectFilter={setFilter}
          onCreateQueue={() => {
            setEditingQueue(null);
            setQueueModalOpen(true);
          }}
          onEditQueue={(q) => {
            setEditingQueue(q);
            setQueueModalOpen(true);
          }}
        />

        <main className="main-pane">
          {filter.kind === "queue" && (
            <div
              style={{
                display: "flex",
                alignItems: "center",
                gap: 8,
                padding: "8px 12px",
                borderBottom: "1px solid var(--border)",
                background: "var(--bg-window)",
              }}
            >
              <strong>
                Queue: {queues.find((q) => q.id === filter.queueId)?.name ?? "Queue"}
              </strong>
              <span style={{ fontSize: 11.5, color: "var(--text-muted)" }}>
                Drag rows to reorder queue priority
              </span>
              <div style={{ marginLeft: "auto", display: "flex", gap: 6 }}>
                <button
                  type="button"
                  className="btn"
                  onClick={() => api.startQueue(filter.queueId)}
                >
                  Start Queue
                </button>
                <button
                  type="button"
                  className="btn"
                  onClick={() => api.stopQueue(filter.queueId)}
                >
                  Stop Queue
                </button>
              </div>
            </div>
          )}

          <DownloadTable
            downloads={filteredDownloads}
            progressMap={progressMap}
            selectedId={selectedId}
            activeQueueId={filter.kind === "queue" ? filter.queueId : null}
            onSelect={setSelectedId}
            onOpenProgress={(dl) => setProgressDlId(dl.id)}
            onPause={(id) => api.pauseDownload(id)}
            onResume={(id) => api.resumeDownload(id)}
            onRestart={(id) => api.restartDownload(id)}
            onDelete={(dl) => {
              setDeleteFileOnDisk(false);
              setDeleteTarget(dl);
            }}
            onRefreshAddress={(dl) => setRefreshDl(dl)}
            onOpenFile={(id) => api.openFile(id)}
            onOpenFolder={(id) => api.openContainingFolder(id)}
            onReorderQueue={async (qId, orderedIds) => {
              await api.reorderQueue(qId, orderedIds);
              loadAll();
            }}
          />
        </main>
      </div>

      {/* Bottom Status Bar */}
      <footer className="statusbar">
        <span>
          {filteredDownloads.length} shown • {downloads.length} total • {activeCount} active
        </span>
        <div className="statusbar-right">
          <button
            type="button"
            className="btn btn-ghost"
            style={{ padding: "2px 6px", fontSize: 12 }}
            title="Click to cycle global speed limit"
            onClick={cycleGlobalSpeedLimit}
          >
            <Gauge size={13} />
            Limit:{" "}
            {settings.global_speed_limit
              ? formatSpeed(settings.global_speed_limit)
              : "Unlimited"}
          </button>
          <strong>Speed: {totalSpeed > 0 ? formatSpeed(totalSpeed) : "0 B/s"}</strong>
        </div>
      </footer>

      {/* Modals */}
      <NewDownloadModal
        open={newDlOpen}
        initialRequest={newDlPrefill}
        settings={settings}
        queues={queues}
        onClose={() => {
          setNewDlOpen(false);
          setNewDlPrefill(null);
        }}
        onSubmit={async (req, enableSilent) => {
          if (enableSilent && !settings.silent_capture) {
            const next = { ...settings, silent_capture: true };
            await api.saveSettings(next);
            setSettings(next);
          }
          await api.addDownload(req);
        }}
      />

      <ProgressModal
        download={progressDownload}
        liveProgress={progressDownload ? (progressMap[progressDownload.id] ?? null) : null}
        onClose={() => setProgressDlId(null)}
        onPause={(id) => api.pauseDownload(id)}
        onResume={(id) => api.resumeDownload(id)}
        onDelete={(dl) => {
          setDeleteFileOnDisk(false);
          setDeleteTarget(dl);
        }}
      />

      <BatchPickerModal
        payload={batchPayload}
        settings={settings}
        queues={queues}
        onClose={() => setBatchPayload(null)}
        onAddBatch={async (reqs) => {
          await api.addBatchDownloads(reqs);
        }}
      />

      <RefreshLinkModal
        download={refreshDl}
        onClose={() => setRefreshDl(null)}
        onRefreshed={loadAll}
      />

      <SettingsModal
        open={settingsOpen}
        settings={settings}
        onClose={() => setSettingsOpen(false)}
        onSave={async (next) => {
          await api.saveSettings(next);
          setSettings(next);
        }}
        onImported={loadAll}
      />

      <QueueModal
        open={queueModalOpen}
        editing={editingQueue}
        onClose={() => setQueueModalOpen(false)}
        onSave={async (q, isNew) => {
          if (isNew) {
            await api.createQueue(q.name, q.max_parallel, q.speed_limit, q.schedule, q.on_complete);
          } else {
            await api.updateQueue(q);
          }
          loadAll();
        }}
        onDelete={async (qId) => {
          await api.deleteQueue(qId);
          setFilter({ kind: "all" });
          loadAll();
        }}
      />

      {/* Delete Confirmation Modal */}
      <ModalDialog
        open={Boolean(deleteTarget)}
        title="Delete Download"
        onClose={() => setDeleteTarget(null)}
        footer={
          <>
            <button type="button" className="btn" autoFocus onClick={() => setDeleteTarget(null)}>
              Cancel
            </button>
            <button
              type="button"
              className="btn btn-danger"
              onClick={async () => {
                if (!deleteTarget) return;
                await api.deleteDownload(deleteTarget.id, deleteFileOnDisk);
                setDeleteTarget(null);
              }}
            >
              Delete
            </button>
          </>
        }
      >
        <p style={{ margin: 0 }}>
          Remove <strong>{deleteTarget?.file_name}</strong> from LinuxDM?
        </p>
        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={deleteFileOnDisk}
            onChange={(e) => setDeleteFileOnDisk(e.target.checked)}
          />
          <span>Also delete downloaded file from disk</span>
        </label>
      </ModalDialog>

      {/* Queue Completion Power Action 60s Countdown Modal (Q-04) */}
      <ModalDialog
        open={Boolean(countdown)}
        title={`Queue "${countdown?.queueName}" Finished`}
        onClose={() => setCountdown(null)}
        footer={
          <button type="button" className="btn btn-primary" autoFocus onClick={() => setCountdown(null)}>
            Cancel Action
          </button>
        }
      >
        <p style={{ margin: 0 }}>
          Scheduled action <strong>{countdown?.action}</strong> will run in{" "}
          <strong>{countdown?.remaining}s</strong>.
        </p>
      </ModalDialog>
    </div>
  );
}
