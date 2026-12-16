import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Clock,
  Pause,
  PauseCircle,
  Play,
  PlayCircle,
  Plus,
  Search,
  Settings,
  Trash2,
  X,
} from "lucide-react";
import { api } from "./api";
import { BatchPickerModal } from "./components/BatchPickerModal";
import { DownloadTable } from "./components/DownloadTable";
import { LiveTrackDock } from "./components/LiveTrackDock";
import { ModalDialog } from "./components/ModalDialog";
import { NewDownloadModal } from "./components/NewDownloadModal";
import { ProgressModal } from "./components/ProgressModal";
import { QueueModal } from "./components/QueueModal";
import { RefreshLinkModal } from "./components/RefreshLinkModal";
import { SettingsModal } from "./components/SettingsModal";
import { Sidebar, type FilterSelection } from "./components/Sidebar";
import { formatSpeed } from "./format";
import {
  DEMO_DOWNLOADS,
  DEMO_PROGRESS,
  DEMO_QUEUES,
  DEMO_SETTINGS,
  DEMO_SPEED_HISTORY,
  isDemoPreviewMode,
} from "./previewData";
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

const SPEED_DETENTS: { label: string; title: string; bps: number | null }[] = [
  { label: "∞", title: "Unlimited speed", bps: null },
  { label: "512K", title: "Limit to 512 KiB/s", bps: 512 * 1024 },
  { label: "2M", title: "Limit to 2 MiB/s", bps: 2 * 1024 * 1024 },
  { label: "10M", title: "Limit to 10 MiB/s", bps: 10 * 1024 * 1024 },
];

export function App() {
  const demoMode = useMemo(() => isDemoPreviewMode(), []);

  const [downloads, setDownloads] = useState<Download[]>(() => (demoMode ? DEMO_DOWNLOADS : []));
  const [queues, setQueues] = useState<Queue[]>(() => (demoMode ? DEMO_QUEUES : []));
  const [settings, setSettings] = useState<AppSettings>(() =>
    demoMode ? DEMO_SETTINGS : DEFAULT_SETTINGS,
  );
  const [progressMap, setProgressMap] = useState<Record<number, ProgressSnapshot>>(() =>
    demoMode ? DEMO_PROGRESS : {},
  );
  const [totalSpeed, setTotalSpeed] = useState(() =>
    demoMode ? DEMO_SPEED_HISTORY[DEMO_SPEED_HISTORY.length - 1] : 0,
  );
  const [activeCount, setActiveCount] = useState(() => (demoMode ? 2 : 0));
  const [speedHistory, setSpeedHistory] = useState<number[]>(() =>
    demoMode ? DEMO_SPEED_HISTORY : Array(20).fill(0),
  );

  const [filter, setFilter] = useState<FilterSelection>({ kind: "all" });
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<number | null>(() => (demoMode ? 101 : null));
  const [dockCollapsed, setDockCollapsed] = useState(() =>
    typeof window !== "undefined" ? window.innerWidth <= 720 : false,
  );
  const [announcement, setAnnouncement] = useState("");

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

  const announce = useCallback((msg: string) => {
    setAnnouncement("");
    requestAnimationFrame(() => setAnnouncement(msg));
  }, []);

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

  // Support `?theme=light|dark` in dev preview mode for visual verification
  useEffect(() => {
    if (!demoMode) return;
    const t = new URLSearchParams(window.location.search).get("theme");
    if (t === "light" || t === "dark") {
      setSettings((s) => ({ ...s, theme: t }));
    }
  }, [demoMode]);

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
            setDownloads((prev) => [
              event.download,
              ...prev.filter((d) => d.id !== event.download.id),
            ]);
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
            setSpeedHistory((prev) => [...prev.slice(-19), event.speed_bps]);
            break;
          case "prompt_new_download":
            setNewDlPrefill(event.request);
            setNewDlOpen(true);
            break;
          case "prompt_batch_picker":
            setBatchPayload(event.payload);
            break;
          case "queue_action_countdown":
            if (
              event.action === "quit" ||
              event.action === "suspend" ||
              event.action === "shutdown"
            ) {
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

  // Live Track Monitor follows explicit selection, or defaults to the primary active download
  const inspectedDownload = useMemo(() => {
    if (selectedDownload) return selectedDownload;
    return downloads.find((d) => d.status === "downloading") ?? null;
  }, [selectedDownload, downloads]);

  const totalConnections = useMemo(() => {
    let sum = 0;
    for (const dl of downloads) {
      if (dl.status === "downloading") {
        sum += progressMap[dl.id]?.active_connections ?? dl.connections;
      }
    }
    return sum;
  }, [downloads, progressMap]);

  const handlePause = useCallback(
    (id: number) => {
      if (demoMode) {
        setDownloads((prev) =>
          prev.map((d) => (d.id === id ? { ...d, status: "paused" } : d)),
        );
        return;
      }
      void api.pauseDownload(id);
    },
    [demoMode],
  );

  const handleResume = useCallback(
    (id: number) => {
      if (demoMode) {
        setDownloads((prev) =>
          prev.map((d) => (d.id === id ? { ...d, status: "downloading", error: null } : d)),
        );
        return;
      }
      void api.resumeDownload(id);
    },
    [demoMode],
  );

  const handleRestart = useCallback(
    (id: number) => {
      if (demoMode) {
        setDownloads((prev) =>
          prev.map((d) =>
            d.id === id ? { ...d, status: "downloading", downloaded: 0, error: null } : d,
          ),
        );
        return;
      }
      void api.restartDownload(id);
    },
    [demoMode],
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
          handlePause(selectedDownload.id);
        } else if (selectedDownload.status !== "finished") {
          handleResume(selectedDownload.id);
        }
      } else if (!inInput && e.key === "Delete" && selectedDownload) {
        e.preventDefault();
        setDeleteFileOnDisk(false);
        setDeleteTarget(selectedDownload);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectedDownload, handlePause, handleResume]);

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

  const activeQueue = useMemo(
    () => (filter.kind === "queue" ? queues.find((q) => q.id === filter.queueId) ?? null : null),
    [filter, queues],
  );

  const setGlobalSpeedCap = async (bps: number | null) => {
    if (!demoMode) {
      await api.setGlobalSpeedLimit(bps);
    }
    setSettings((s) => ({ ...s, global_speed_limit: bps }));
    announce(bps ? `Global speed limit set to ${formatSpeed(bps)}` : "Global speed limit removed");
  };

  const handleCopyUrl = useCallback(
    async (url: string) => {
      try {
        await navigator.clipboard?.writeText(url);
        announce("Download URL copied to clipboard");
      } catch {
        announce("Could not copy URL");
      }
    },
    [announce],
  );

  const hasCustomSpeedCap =
    settings.global_speed_limit != null &&
    !SPEED_DETENTS.some((d) => d.bps === settings.global_speed_limit);

  const canResumeSelected = Boolean(
    selectedDownload &&
      selectedDownload.status !== "downloading" &&
      selectedDownload.status !== "finished",
  );
  const canPauseSelected = Boolean(
    selectedDownload &&
      (selectedDownload.status === "downloading" || selectedDownload.status === "queued"),
  );

  const hasActiveFilter = filter.kind !== "all" || search.trim().length > 0;

  return (
    <div className="app-shell">
      <div role="status" className="sr-only">
        {announcement}
      </div>

      {/* Committed Alpine-Slate Navigation Rail */}
      <Sidebar
        downloads={downloads}
        queues={queues}
        filter={filter}
        activeCount={activeCount}
        maxSimultaneous={settings.max_simultaneous_downloads}
        totalSpeed={totalSpeed}
        totalConnections={totalConnections}
        speedHistory={speedHistory}
        globalSpeedLimit={settings.global_speed_limit}
        onSelectFilter={setFilter}
        onCreateQueue={() => {
          setEditingQueue(null);
          setQueueModalOpen(true);
        }}
        onEditQueue={(q) => {
          setEditingQueue(q);
          setQueueModalOpen(true);
        }}
        onJumpActive={() => {
          const active = downloads.find((d) => d.status === "downloading");
          if (active) {
            setFilter({ kind: "status", status: "downloading" });
            setSelectedId(active.id);
            setDockCollapsed(false);
          } else {
            setFilter({ kind: "all" });
          }
        }}
      />

      {/* Right Dispatch Column */}
      <div className="workspace-column">
        {/* Top Dispatch Toolbar */}
        <header className="toolbar" role="toolbar" aria-label="Download actions">
          <div className="toolbar-group" role="group" aria-label="Add transfer">
            <button
              type="button"
              className="btn btn-primary"
              title="Add URL (Ctrl+N)"
              onClick={() => {
                setNewDlPrefill(null);
                setNewDlOpen(true);
              }}
            >
              <Plus size={15} strokeWidth={2.2} aria-hidden="true" />
              <span>Add URL</span>
            </button>
          </div>

          <span className="toolbar-sep" role="separator" aria-orientation="vertical" />

          <div className="toolbar-group" role="group" aria-label="Selected download controls">
            <button
              type="button"
              className="btn"
              disabled={!canResumeSelected}
              onClick={() => selectedDownload && handleResume(selectedDownload.id)}
            >
              <Play size={14} strokeWidth={1.85} aria-hidden="true" />
              <span>Resume</span>
            </button>
            <button
              type="button"
              className="btn"
              disabled={!canPauseSelected}
              onClick={() => selectedDownload && handlePause(selectedDownload.id)}
            >
              <Pause size={14} strokeWidth={1.85} aria-hidden="true" />
              <span>Pause</span>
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
              <Trash2 size={14} strokeWidth={1.85} aria-hidden="true" />
              <span>Delete</span>
            </button>
          </div>

          <span className="toolbar-sep" role="separator" aria-orientation="vertical" />

          <div className="toolbar-group" role="group" aria-label="Global controls">
            <button
              type="button"
              className="btn btn-ghost"
              title="Resume All"
              onClick={() => {
                if (demoMode) {
                  setDownloads((prev) =>
                    prev.map((d) => (d.status === "paused" ? { ...d, status: "downloading" } : d)),
                  );
                } else {
                  void api.resumeAll();
                }
              }}
            >
              <PlayCircle size={15} strokeWidth={1.75} aria-hidden="true" />
              <span className="btn-label-optional">Resume All</span>
            </button>
            <button
              type="button"
              className="btn btn-ghost"
              title="Pause All"
              onClick={() => {
                if (demoMode) {
                  setDownloads((prev) =>
                    prev.map((d) => (d.status === "downloading" ? { ...d, status: "paused" } : d)),
                  );
                } else {
                  void api.pauseAll();
                }
              }}
            >
              <PauseCircle size={15} strokeWidth={1.75} aria-hidden="true" />
              <span className="btn-label-optional">Pause All</span>
            </button>
          </div>

          <div className="toolbar-spacer" />

          <label className="search-box">
            <Search size={14} strokeWidth={1.85} aria-hidden="true" />
            <input
              ref={searchRef}
              type="search"
              aria-label="Search downloads"
              placeholder="Search downloads…"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
            {search ? (
              <button
                type="button"
                className="search-clear-btn"
                aria-label="Clear search"
                onClick={() => setSearch("")}
              >
                <X size={13} aria-hidden="true" />
              </button>
            ) : (
              <kbd className="kbd-hint" aria-hidden="true">
                Ctrl+F
              </kbd>
            )}
          </label>

          <button
            type="button"
            className="btn btn-icon"
            title="Settings (Ctrl+,)"
            aria-label="Open Settings"
            onClick={() => setSettingsOpen(true)}
          >
            <Settings size={15} strokeWidth={1.85} aria-hidden="true" />
          </button>
        </header>

        {/* Main Workspace: Queue Banner + Timetable + Live Track Dock */}
        <main className="main-pane">
          {activeQueue && (
            <div className="queue-banner">
              <div className="queue-banner-info">
                <span className="queue-banner-title">{activeQueue.name}</span>
                <span className="queue-banner-meta tabular">
                  Max {activeQueue.max_parallel} parallel
                  {activeQueue.speed_limit
                    ? ` • Cap ${formatSpeed(activeQueue.speed_limit)}`
                    : " • Unlimited"}
                </span>
                {activeQueue.schedule?.enabled && (
                  <span className="status-tag status-queued">
                    <Clock size={11} aria-hidden="true" />
                    {activeQueue.schedule.start_time ?? "00:00"}–{activeQueue.schedule.stop_time ?? "23:59"}
                  </span>
                )}
                <span className="queue-banner-meta">Drag rows to reorder priority</span>
              </div>
              <div className="queue-banner-actions">
                <button
                  type="button"
                  className="btn btn-primary btn-compact"
                  onClick={() => api.startQueue(activeQueue.id).catch(() => {})}
                >
                  <Play size={13} aria-hidden="true" /> Start Queue
                </button>
                <button
                  type="button"
                  className="btn btn-compact"
                  onClick={() => api.stopQueue(activeQueue.id).catch(() => {})}
                >
                  <Pause size={13} aria-hidden="true" /> Stop Queue
                </button>
              </div>
            </div>
          )}

          <DownloadTable
            downloads={filteredDownloads}
            progressMap={progressMap}
            selectedId={selectedId}
            activeQueueId={filter.kind === "queue" ? filter.queueId : null}
            hasActiveFilter={hasActiveFilter}
            onSelect={setSelectedId}
            onOpenProgress={(dl) => setProgressDlId(dl.id)}
            onPause={handlePause}
            onResume={handleResume}
            onRestart={handleRestart}
            onDelete={(dl) => {
              setDeleteFileOnDisk(false);
              setDeleteTarget(dl);
            }}
            onRefreshAddress={(dl) => setRefreshDl(dl)}
            onOpenFile={(id) => api.openFile(id).catch(() => {})}
            onOpenFolder={(id) => api.openContainingFolder(id).catch(() => {})}
            onCopyUrl={handleCopyUrl}
            onReorderQueue={async (qId, orderedIds) => {
              if (!demoMode) {
                await api.reorderQueue(qId, orderedIds);
                loadAll();
              }
            }}
            onAddNew={() => {
              setNewDlPrefill(null);
              setNewDlOpen(true);
            }}
            onClearFilters={() => {
              setFilter({ kind: "all" });
              setSearch("");
            }}
          />

          <LiveTrackDock
            download={inspectedDownload}
            liveProgress={inspectedDownload ? (progressMap[inspectedDownload.id] ?? null) : null}
            collapsed={dockCollapsed}
            onToggleCollapse={() => setDockCollapsed((c) => !c)}
            onPause={handlePause}
            onResume={handleResume}
            onRestart={handleRestart}
            onRefreshAddress={(dl) => setRefreshDl(dl)}
            onOpenFolder={(id) => api.openContainingFolder(id).catch(() => {})}
            onOpenDetails={(dl) => setProgressDlId(dl.id)}
            onSetSpeedLimit={async (id, bps) => {
              if (!demoMode) {
                await api.setDownloadSpeedLimit(id, bps);
              }
              setDownloads((prev) =>
                prev.map((d) => (d.id === id ? { ...d, speed_limit: bps } : d)),
              );
              announce(bps ? `Download speed capped at ${formatSpeed(bps)}` : "Download speed cap cleared");
            }}
            onCopyUrl={handleCopyUrl}
          />
        </main>

        {/* Bottom Status Bar */}
        <footer className="statusbar">
          <div className="statusbar-left">
            <span>
              {filteredDownloads.length} shown • {downloads.length} total • {activeCount} /{" "}
              {settings.max_simultaneous_downloads} active
            </span>
          </div>

          <div className="statusbar-right">
            <div className="speed-detents" role="group" aria-label="Global speed limit presets">
              <span className="speed-detents-label">Cap</span>
              {SPEED_DETENTS.map((d) => (
                <button
                  key={d.label}
                  type="button"
                  className="detent-btn"
                  title={d.title}
                  aria-pressed={settings.global_speed_limit === d.bps}
                  onClick={() => void setGlobalSpeedCap(d.bps)}
                >
                  {d.label}
                </button>
              ))}
              {hasCustomSpeedCap && settings.global_speed_limit && (
                <button
                  type="button"
                  className="detent-btn"
                  aria-pressed="true"
                  title="Custom speed cap configured in Settings — click to clear"
                  onClick={() => void setGlobalSpeedCap(null)}
                >
                  {formatSpeed(settings.global_speed_limit)}
                </button>
              )}
            </div>

            <strong className="statusbar-speed">
              {totalSpeed > 0 ? formatSpeed(totalSpeed) : "0 B/s"}
            </strong>
          </div>
        </footer>
      </div>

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
            if (!demoMode) await api.saveSettings(next);
            setSettings(next);
          }
          if (!demoMode) {
            await api.addDownload(req);
          }
        }}
      />

      <ProgressModal
        download={progressDownload}
        liveProgress={progressDownload ? (progressMap[progressDownload.id] ?? null) : null}
        onClose={() => setProgressDlId(null)}
        onPause={handlePause}
        onResume={handleResume}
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
          if (!demoMode) await api.addBatchDownloads(reqs);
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
          if (!demoMode) await api.saveSettings(next);
          setSettings(next);
        }}
        onImported={loadAll}
      />

      <QueueModal
        open={queueModalOpen}
        editing={editingQueue}
        onClose={() => setQueueModalOpen(false)}
        onSave={async (q, isNew) => {
          if (demoMode) {
            if (isNew) {
              setQueues((prev) => [...prev, { ...q, id: Date.now() }]);
            } else {
              setQueues((prev) => prev.map((item) => (item.id === q.id ? q : item)));
            }
            return;
          }
          if (isNew) {
            await api.createQueue(q.name, q.max_parallel, q.speed_limit, q.schedule, q.on_complete);
          } else {
            await api.updateQueue(q);
          }
          loadAll();
        }}
        onDelete={async (qId) => {
          if (demoMode) {
            setQueues((prev) => prev.filter((q) => q.id !== qId));
            setFilter({ kind: "all" });
            return;
          }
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
            <button
              type="button"
              className="btn"
              data-autofocus=""
              autoFocus
              onClick={() => setDeleteTarget(null)}
            >
              Cancel
            </button>
            <button
              type="button"
              className="btn btn-danger"
              onClick={async () => {
                if (!deleteTarget) return;
                if (demoMode) {
                  setDownloads((prev) => prev.filter((d) => d.id !== deleteTarget.id));
                  setSelectedId((prev) => (prev === deleteTarget.id ? null : prev));
                } else {
                  await api.deleteDownload(deleteTarget.id, deleteFileOnDisk);
                }
                setDeleteTarget(null);
              }}
            >
              Delete
            </button>
          </>
        }
      >
        <p className="dialog-copy">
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
          <button
            type="button"
            className="btn btn-primary"
            autoFocus
            onClick={() => setCountdown(null)}
          >
            Cancel Action
          </button>
        }
      >
        <p className="dialog-copy">
          Scheduled action <strong>{countdown?.action}</strong> will run in{" "}
          <strong className="tabular">{countdown?.remaining}s</strong>.
        </p>
      </ModalDialog>
    </div>
  );
}
