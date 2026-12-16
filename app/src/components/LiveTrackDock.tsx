import { useEffect, useState } from "react";
import {
  AlertCircle,
  ChevronDown,
  ChevronUp,
  Copy,
  FolderOpen,
  Info,
  Link2,
  Pause,
  Play,
  RotateCcw,
} from "lucide-react";
import { api } from "../api";
import { formatBytes, formatEta, formatSpeed, percent } from "../format";
import type { Download, ProgressSnapshot, SegmentSnapshot } from "../types";

interface LiveTrackDockProps {
  download: Download | null;
  liveProgress: ProgressSnapshot | null;
  collapsed: boolean;
  onToggleCollapse: () => void;
  onPause: (id: number) => void;
  onResume: (id: number) => void;
  onRestart: (id: number) => void;
  onRefreshAddress: (dl: Download) => void;
  onOpenFolder: (id: number) => void;
  onOpenDetails: (dl: Download) => void;
  onSetSpeedLimit: (id: number, bps: number | null) => Promise<void>;
  onCopyUrl: (url: string) => void;
}

export function LiveTrackDock({
  download,
  liveProgress,
  collapsed,
  onToggleCollapse,
  onPause,
  onResume,
  onRestart,
  onRefreshAddress,
  onOpenFolder,
  onOpenDetails,
  onSetSpeedLimit,
  onCopyUrl,
}: LiveTrackDockProps) {
  const [savedSegments, setSavedSegments] = useState<SegmentSnapshot[]>([]);
  const [limitKbps, setLimitKbps] = useState("");
  const [savingLimit, setSavingLimit] = useState(false);

  useEffect(() => {
    if (!download) {
      setSavedSegments([]);
      setLimitKbps("");
      return;
    }
    setLimitKbps(download.speed_limit ? String(Math.round(download.speed_limit / 1024)) : "");
    api
      .getSegments(download.id)
      .then(setSavedSegments)
      .catch(() => setSavedSegments([]));
  }, [download]);

  if (!download) {
    return (
      <section className="track-dock empty" aria-label="Live Track Monitor">
        <span>Select any transfer to inspect live segment lanes, speed cap, and destination path.</span>
        <span className="tabular">Space: Pause / Resume • Double-click: Full Details</span>
      </section>
    );
  }

  const segments = liveProgress?.segments?.length ? liveProgress.segments : savedSegments;
  const downloaded = liveProgress?.downloaded ?? download.downloaded;
  const total = liveProgress?.total ?? download.size;
  const pct = download.status === "finished" ? 100 : percent(downloaded, total);
  const speed = download.status === "downloading" ? (liveProgress?.speed_bps ?? 0) : 0;
  const activeConns = download.status === "downloading" ? (liveProgress?.active_connections ?? 0) : 0;
  const eta = download.status === "downloading" ? liveProgress?.eta_secs : null;

  const modeBadge = download.stream
    ? `${download.stream.kind.toUpperCase()}${download.stream.label ? ` ${download.stream.label}` : ""}`
    : download.resumable
      ? "HTTP Range"
      : "Single Stream";

  const applyLimit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSavingLimit(true);
    try {
      const val = Number(limitKbps);
      await onSetSpeedLimit(download.id, val > 0 ? Math.round(val * 1024) : null);
    } finally {
      setSavingLimit(false);
    }
  };

  return (
    <section className="track-dock" aria-label="Live Track Monitor">
      <div className="track-dock-header">
        <div className="track-dock-identity">
          <button
            type="button"
            className="btn btn-ghost btn-icon btn-compact"
            aria-expanded={!collapsed}
            aria-label={collapsed ? "Expand Live Track Monitor" : "Collapse Live Track Monitor"}
            title={collapsed ? "Expand Live Track Monitor" : "Collapse Live Track Monitor"}
            onClick={onToggleCollapse}
          >
            {collapsed ? <ChevronUp size={15} /> : <ChevronDown size={15} />}
          </button>

          <h2 className="track-dock-title" title={download.file_name}>
            {download.file_name}
          </h2>

          <span className={`status-tag status-${download.status}`}>{download.status}</span>
          <span className="stream-chip">{modeBadge}</span>

          <span className="track-dock-summary">
            {download.status === "downloading"
              ? `${formatSpeed(speed)} • ${activeConns}/${download.connections} lanes • ETA ${formatEta(eta)}`
              : `${formatBytes(downloaded)} / ${formatBytes(total)} (${pct.toFixed(1)}%)`}
          </span>
        </div>

        <div className="track-dock-controls">
          {download.status === "downloading" || download.status === "queued" ? (
            <button
              type="button"
              className="btn btn-compact"
              onClick={() => onPause(download.id)}
            >
              <Pause size={13} aria-hidden="true" /> Pause
            </button>
          ) : (
            download.status !== "finished" && (
              <button
                type="button"
                className={`btn btn-compact${download.status === "error" ? "" : " btn-primary"}`}
                onClick={() => onResume(download.id)}
              >
                <Play size={13} aria-hidden="true" /> Resume
              </button>
            )
          )}

          <button
            type="button"
            className="btn btn-compact"
            onClick={() => onOpenFolder(download.id)}
          >
            <FolderOpen size={13} aria-hidden="true" /> Folder
          </button>

          <button
            type="button"
            className="btn btn-compact"
            onClick={() => onOpenDetails(download)}
          >
            <Info size={13} aria-hidden="true" /> Details
          </button>
        </div>
      </div>

      {!collapsed && (
        <div className="track-dock-body">
          {download.error && (
            <div className="dock-error-strip" role="alert">
              <div className="dock-error-msg">
                <AlertCircle size={15} aria-hidden="true" />
                <span>{download.error}</span>
              </div>
              <div className="track-dock-controls">
                <button
                  type="button"
                  className={`btn btn-compact${/403|410|expired/i.test(download.error) ? " btn-primary" : ""}`}
                  onClick={() => onRefreshAddress(download)}
                >
                  <Link2 size={13} aria-hidden="true" /> Refresh Address
                </button>
                <button
                  type="button"
                  className="btn btn-compact"
                  onClick={() => onRestart(download.id)}
                >
                  <RotateCcw size={13} aria-hidden="true" /> Restart
                </button>
              </div>
            </div>
          )}

          <div className="lane-grid" aria-label="Dynamic segment lanes">
            {segments.length > 0 ? (
              segments.slice(0, 16).map((seg) => {
                const segLen = Math.max(1, seg.end - seg.start + 1);
                const segPct = Math.min(100, (seg.done / segLen) * 100);
                const isDone = segPct >= 99.9 || download.status === "finished";
                const fillClass = isDone
                  ? "done"
                  : download.status === "error"
                    ? "error"
                    : download.status === "paused" || download.status === "queued"
                      ? "paused"
                      : "";
                return (
                  <div
                    key={seg.index}
                    className="lane-card"
                    title={`Lane ${String(seg.index + 1).padStart(2, "0")}: ${formatBytes(seg.done)} / ${formatBytes(segLen)} (${segPct.toFixed(1)}%)`}
                  >
                    <div className="lane-card-top">
                      <span className="lane-card-label">
                        <span
                          className={`lane-dot${isDone ? " done" : seg.active && download.status === "downloading" ? " active" : ""}`}
                          aria-hidden="true"
                        />
                        LANE {String(seg.index + 1).padStart(2, "0")}
                      </span>
                      <span>{Math.round(segPct)}%</span>
                    </div>
                    <div className="lane-bar">
                      <div
                        className={`lane-bar-fill ${fillClass}`}
                        style={{ width: `${segPct.toFixed(1)}%` }}
                      />
                    </div>
                  </div>
                );
              })
            ) : (
              <div className="lane-card">
                <div className="lane-card-top">
                  <span className="lane-card-label">
                    <span
                      className={`lane-dot ${download.status === "finished" ? "done" : download.status === "downloading" ? "active" : download.status}`}
                      aria-hidden="true"
                    />
                    {download.status === "finished"
                      ? "TRANSFER COMPLETE"
                      : download.status === "error"
                        ? "INTERRUPTED — PARTIAL FILE SAVED"
                        : download.status === "paused"
                          ? "PAUSED — PARTIAL FILE SAVED"
                          : download.status === "queued"
                            ? `QUEUED (${download.connections} LANES)`
                            : download.resumable
                              ? `DYNAMIC SEGMENTATION (${download.connections} LANES)`
                              : "SINGLE STREAM"}
                  </span>
                  <span>
                    {formatBytes(downloaded)} / {formatBytes(total)} ({pct.toFixed(1)}%)
                  </span>
                </div>
                <div className="lane-bar">
                  <div
                    className={`lane-bar-fill ${download.status === "finished" ? "done" : download.status}`}
                    style={{ width: `${pct.toFixed(1)}%` }}
                  />
                </div>
              </div>
            )}
          </div>

          <div className="track-dock-footer">
            <span className="track-dock-path selectable" title={`${download.save_dir}/${download.file_name}`}>
              {download.save_dir}/{download.file_name}
            </span>

            <div className="track-dock-controls">
              <button
                type="button"
                className="btn btn-ghost btn-compact"
                onClick={() => onCopyUrl(download.url)}
              >
                <Copy size={12} aria-hidden="true" /> Copy URL
              </button>

              {download.status !== "finished" && (
                <form className="dock-limit-form" onSubmit={applyLimit}>
                  <label htmlFor="dock-dl-limit">Cap (KiB/s)</label>
                  <input
                    id="dock-dl-limit"
                    className="dock-limit-input"
                    type="number"
                    min={0}
                    placeholder="None"
                    value={limitKbps}
                    onChange={(e) => setLimitKbps(e.target.value)}
                  />
                  <button type="submit" className="btn btn-compact" disabled={savingLimit}>
                    Set
                  </button>
                </form>
              )}
            </div>
          </div>
        </div>
      )}
    </section>
  );
}
