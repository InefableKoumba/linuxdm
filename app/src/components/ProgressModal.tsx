import { useEffect, useState } from "react";
import { AlertCircle, Pause, Play, Trash2 } from "lucide-react";
import { api } from "../api";
import { formatBytes, formatEta, formatSpeed, percent } from "../format";
import type { Download, ProgressSnapshot, SegmentSnapshot } from "../types";
import { ModalDialog } from "./ModalDialog";

interface ProgressModalProps {
  download: Download | null;
  liveProgress: ProgressSnapshot | null;
  onClose: () => void;
  onPause: (id: number) => void;
  onResume: (id: number) => void;
  onDelete: (dl: Download) => void;
}

export function ProgressModal({
  download,
  liveProgress,
  onClose,
  onPause,
  onResume,
  onDelete,
}: ProgressModalProps) {
  const [savedSegments, setSavedSegments] = useState<SegmentSnapshot[]>([]);
  const [limitKbps, setLimitKbps] = useState<string>("");

  useEffect(() => {
    if (!download) return;
    setLimitKbps(download.speed_limit ? String(Math.round(download.speed_limit / 1024)) : "");
    api.getSegments(download.id).then(setSavedSegments).catch(() => setSavedSegments([]));
  }, [download]);

  if (!download) return null;

  const segments = liveProgress?.segments?.length ? liveProgress.segments : savedSegments;
  const downloaded = liveProgress?.downloaded ?? download.downloaded;
  const total = liveProgress?.total ?? download.size;
  const pct = download.status === "finished" ? 100 : percent(downloaded, total);

  const applySpeedLimit = async () => {
    const val = Number(limitKbps);
    await api.setDownloadSpeedLimit(download.id, val > 0 ? Math.round(val * 1024) : null).catch(() => {});
  };

  return (
    <ModalDialog
      open={Boolean(download)}
      title={`Download Details — ${download.file_name}`}
      wide
      onClose={onClose}
      footer={
        <>
          {download.status === "downloading" || download.status === "queued" ? (
            <button type="button" className="btn" onClick={() => onPause(download.id)}>
              <Pause size={14} aria-hidden="true" /> Pause
            </button>
          ) : (
            download.status !== "finished" && (
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => onResume(download.id)}
              >
                <Play size={14} aria-hidden="true" /> Resume
              </button>
            )
          )}
          <button
            type="button"
            className="btn btn-danger"
            onClick={() => {
              onClose();
              onDelete(download);
            }}
          >
            <Trash2 size={14} aria-hidden="true" /> Cancel / Delete
          </button>
          <button type="button" className="btn" autoFocus onClick={onClose}>
            Close
          </button>
        </>
      }
    >
      <div className="modal-stats-band">
        <div className="modal-stat-item">
          <div className="modal-stat-label">Downloaded</div>
          <div className="modal-stat-value">
            {formatBytes(downloaded)} / {formatBytes(total)} ({pct.toFixed(1)}%)
          </div>
        </div>
        <div className="modal-stat-item">
          <div className="modal-stat-label">Transfer Rate</div>
          <div className="modal-stat-value">
            {formatSpeed(liveProgress?.speed_bps ?? 0)} ({liveProgress?.active_connections ?? 0} conns)
          </div>
        </div>
        <div className="modal-stat-item">
          <div className="modal-stat-label">Time Left</div>
          <div className="modal-stat-value">{formatEta(liveProgress?.eta_secs)}</div>
        </div>
      </div>

      <div className="modal-progress-bar">
        <div
          className={`lane-bar-fill ${download.status === "finished" ? "done" : download.status}`}
          style={{ width: `${pct.toFixed(1)}%` }}
        />
      </div>

      <div>
        <h2 className="modal-section-heading">
          {download.stream
            ? (() => {
                const conns = liveProgress?.active_connections ?? 0;
                return `Stream (${download.stream.kind.toUpperCase()}${download.stream.label ? ` • ${download.stream.label}` : ""}) — ${conns} chunk ${conns === 1 ? "connection" : "connections"}`;
              })()
            : `Segment Lanes (${segments.length} ${segments.length === 1 ? "part" : "parts"}${download.resumable ? " — dynamic segmentation" : " — single stream"})`}
        </h2>

        <div className="lane-grid" aria-label="Per-segment progress visualization">
          {segments.length === 0 ? (
            <div className="lane-card">
              <div className="lane-card-top">
                <span className="lane-card-label">
                  <span
                    className={`lane-dot ${download.status === "finished" ? "done" : download.status === "downloading" ? "active" : download.status}`}
                    aria-hidden="true"
                  />
                  SINGLE STREAM
                </span>
                <span>{pct.toFixed(1)}%</span>
              </div>
              <div className="lane-bar">
                <div
                  className={`lane-bar-fill ${download.status === "finished" ? "done" : download.status}`}
                  style={{ width: `${pct.toFixed(1)}%` }}
                />
              </div>
            </div>
          ) : (
            segments.map((seg) => {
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
              const dotClass = isDone
                ? "done"
                : download.status === "error"
                  ? "error"
                  : download.status === "paused" || download.status === "queued"
                    ? "paused"
                    : seg.active && download.status === "downloading"
                      ? "active"
                      : "";
              return (
                <div
                  key={seg.index}
                  className="lane-card"
                  title={`Part #${seg.index + 1}: ${formatBytes(seg.done)} / ${formatBytes(segLen)} (${segPct.toFixed(1)}%)`}
                >
                  <div className="lane-card-top">
                    <span className="lane-card-label">
                      <span className={`lane-dot ${dotClass}`.trim()} aria-hidden="true" />
                      LANE {String(seg.index + 1).padStart(2, "0")}
                    </span>
                    <span>{Math.round(segPct)}%</span>
                  </div>
                  <div className="lane-bar">
                    <div
                      className={`lane-bar-fill ${fillClass}`.trim()}
                      style={{ width: `${segPct.toFixed(1)}%` }}
                    />
                  </div>
                </div>
              );
            })
          )}
        </div>
      </div>

      <div className="form-grid">
        <div className="field full">
          <label htmlFor="pm-source-url">Source URL</label>
          <input id="pm-source-url" className="mono" readOnly value={download.url} />
        </div>
        <div className="field full">
          <label htmlFor="pm-dest">Destination</label>
          <input
            id="pm-dest"
            className="mono"
            readOnly
            value={`${download.save_dir}/${download.file_name}`}
          />
        </div>
        <div className="field">
          <label htmlFor="dl-speed-limit">Per-Download Speed Limit (KiB/s, blank = unlimited)</label>
          <div className="field-inline">
            <input
              id="dl-speed-limit"
              className="tabular"
              type="number"
              min={0}
              placeholder="Unlimited"
              value={limitKbps}
              onChange={(e) => setLimitKbps(e.target.value)}
            />
            <button type="button" className="btn" onClick={() => void applySpeedLimit()}>
              Apply
            </button>
          </div>
        </div>
        <div className="field">
          <label htmlFor="pm-resume">Resume Capability</label>
          <input
            id="pm-resume"
            readOnly
            value={download.resumable ? "Supported (HTTP Range)" : "Resume not supported"}
          />
        </div>
      </div>

      {download.error && (
        <div className="notice-box error" role="alert">
          <AlertCircle size={15} aria-hidden="true" />
          <span>{download.error}</span>
        </div>
      )}
    </ModalDialog>
  );
}
