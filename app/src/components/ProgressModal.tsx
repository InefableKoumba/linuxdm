import { useEffect, useState } from "react";
import { Pause, Play, Trash2 } from "lucide-react";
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
    await api.setDownloadSpeedLimit(download.id, val > 0 ? Math.round(val * 1024) : null);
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
              <Pause size={14} /> Pause
            </button>
          ) : (
            download.status !== "finished" && (
              <button type="button" className="btn btn-primary" onClick={() => onResume(download.id)}>
                <Play size={14} /> Resume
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
            <Trash2 size={14} /> Cancel / Delete
          </button>
          <button type="button" className="btn" autoFocus onClick={onClose}>
            Close
          </button>
        </>
      }
    >
      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 10 }}>
        <div>
          <div style={{ fontSize: 11, color: "var(--text-muted)" }}>Downloaded</div>
          <strong>
            {formatBytes(downloaded)} / {formatBytes(total)} ({pct.toFixed(1)}%)
          </strong>
        </div>
        <div>
          <div style={{ fontSize: 11, color: "var(--text-muted)" }}>Transfer Rate</div>
          <strong>
            {formatSpeed(liveProgress?.speed_bps ?? 0)} ({liveProgress?.active_connections ?? 0} conns)
          </strong>
        </div>
        <div>
          <div style={{ fontSize: 11, color: "var(--text-muted)" }}>Time Left</div>
          <strong>{formatEta(liveProgress?.eta_secs)}</strong>
        </div>
      </div>

      <div className="progress-track" style={{ height: 10 }}>
        <div
          className={`progress-fill ${download.status}`}
          style={{ width: `${pct.toFixed(1)}%` }}
        />
      </div>

      <div>
        <div style={{ fontSize: 12, fontWeight: 600, marginBottom: 6 }}>
          {download.stream
            ? `Stream (${download.stream.kind.toUpperCase()}${download.stream.label ? ` • ${download.stream.label}` : ""}) — ${liveProgress?.active_connections ?? 0} chunk connection(s)`
            : `Segment Map (${segments.length} parts${download.resumable ? " — dynamic segmentation" : " — single stream"})`}
        </div>
        <div className="segment-map" aria-label="Per-segment progress visualization">
          {segments.length === 0 ? (
            <div className="segment-bar-cell">
              <div
                className={`segment-bar-fill${download.status === "finished" ? " done" : ""}`}
                style={{ width: `${pct}%` }}
              />
            </div>
          ) : (
            segments.map((seg) => {
              const segLen = Math.max(1, seg.end - seg.start + 1);
              const segPct = Math.min(100, (seg.done / segLen) * 100);
              return (
                <div
                  key={seg.index}
                  className="segment-bar-cell"
                  title={`Part #${seg.index + 1}: ${formatBytes(seg.done)} / ${formatBytes(segLen)} (${segPct.toFixed(1)}%)`}
                >
                  <div
                    className={`segment-bar-fill${segPct >= 99.9 ? " done" : ""}`}
                    style={{ width: `${segPct}%` }}
                  />
                </div>
              );
            })
          )}
        </div>
      </div>

      <div className="form-grid">
        <div className="field full">
          <label>Source URL</label>
          <input readOnly value={download.url} />
        </div>
        <div className="field full">
          <label>Destination</label>
          <input readOnly value={`${download.save_dir}/${download.file_name}`} />
        </div>
        <div className="field">
          <label htmlFor="dl-speed-limit">Per-Download Speed Limit (KiB/s, blank = unlimited)</label>
          <div style={{ display: "flex", gap: 6 }}>
            <input
              id="dl-speed-limit"
              type="number"
              min={0}
              placeholder="Unlimited"
              value={limitKbps}
              onChange={(e) => setLimitKbps(e.target.value)}
            />
            <button type="button" className="btn" onClick={applySpeedLimit}>
              Apply
            </button>
          </div>
        </div>
        <div className="field">
          <label>Resume Capability</label>
          <input
            readOnly
            value={download.resumable ? "Supported (HTTP Range)" : "Resume not supported"}
          />
        </div>
      </div>

      {download.error && <div className="notice-box">{download.error}</div>}
    </ModalDialog>
  );
}
