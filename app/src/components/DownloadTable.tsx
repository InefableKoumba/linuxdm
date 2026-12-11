import { useMemo, useRef, useState } from "react";
import {
  Copy,
  FolderOpen,
  Info,
  Link2,
  Pause,
  Play,
  RotateCcw,
  Trash2,
  ExternalLink,
} from "lucide-react";
import { formatBytes, formatDate, formatEta, formatSpeed, percent } from "../format";
import type { Download, ProgressSnapshot } from "../types";

export type SortColumn =
  | "file_name"
  | "size"
  | "progress"
  | "speed"
  | "status"
  | "created_at";

interface DownloadTableProps {
  downloads: Download[];
  progressMap: Record<number, ProgressSnapshot>;
  selectedId: number | null;
  activeQueueId: number | null;
  onSelect: (id: number | null) => void;
  onOpenProgress: (dl: Download) => void;
  onPause: (id: number) => void;
  onResume: (id: number) => void;
  onRestart: (id: number) => void;
  onDelete: (dl: Download) => void;
  onRefreshAddress: (dl: Download) => void;
  onOpenFile: (id: number) => void;
  onOpenFolder: (id: number) => void;
  onReorderQueue: (queueId: number, orderedIds: number[]) => void;
}

const ROW_HEIGHT = 44;
const OVERSCAN = 12;
const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

export function DownloadTable({
  downloads,
  progressMap,
  selectedId,
  activeQueueId,
  onSelect,
  onOpenProgress,
  onPause,
  onResume,
  onRestart,
  onDelete,
  onRefreshAddress,
  onOpenFile,
  onOpenFolder,
  onReorderQueue,
}: DownloadTableProps) {
  const [sortCol, setSortCol] = useState<SortColumn>("created_at");
  const [sortDir, setSortDir] = useState<"ascending" | "descending">("descending");
  const [sortStatusText, setSortStatusText] = useState("");
  const [scrollTop, setScrollTop] = useState(0);
  const [dragId, setDragId] = useState<number | null>(null);
  const [ctxMenu, setCtxMenu] = useState<{ x: number; y: number; dl: Download } | null>(null);
  const scrollerRef = useRef<HTMLDivElement>(null);

  const toggleSort = (col: SortColumn, label: string) => {
    const nextDir =
      sortCol === col && sortDir === "ascending" ? "descending" : "ascending";
    setSortCol(col);
    setSortDir(nextDir);
    setSortStatusText(`Sorted by ${label}, ${nextDir}, ${downloads.length} rows`);
  };

  const sorted = useMemo(() => {
    if (activeQueueId != null) {
      // Queue view preserves explicit drag-and-drop queue_position ordering by default
      return [...downloads].sort((a, b) => a.queue_position - b.queue_position);
    }
    const factor = sortDir === "ascending" ? 1 : -1;
    return [...downloads].sort((a, b) => {
      switch (sortCol) {
        case "file_name":
          return factor * collator.compare(a.file_name, b.file_name);
        case "size":
          return factor * ((a.size ?? -1) - (b.size ?? -1));
        case "progress": {
          const pa = percent(progressMap[a.id]?.downloaded ?? a.downloaded, a.size);
          const pb = percent(progressMap[b.id]?.downloaded ?? b.downloaded, b.size);
          return factor * (pa - pb);
        }
        case "speed": {
          const sa = progressMap[a.id]?.speed_bps ?? 0;
          const sb = progressMap[b.id]?.speed_bps ?? 0;
          return factor * (sa - sb);
        }
        case "status":
          return factor * collator.compare(a.status, b.status);
        case "created_at":
        default:
          return factor * (Date.parse(a.created_at) - Date.parse(b.created_at));
      }
    });
  }, [downloads, sortCol, sortDir, progressMap, activeQueueId]);

  // Row virtualization keeps UI < 100ms responsive even with 10,000 items (NFR-P4)
  const viewportHeight = scrollerRef.current?.clientHeight ?? 640;
  const startIdx = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN);
  const visibleCount = Math.ceil(viewportHeight / ROW_HEIGHT) + OVERSCAN * 2;
  const endIdx = Math.min(sorted.length, startIdx + visibleCount);
  const visibleRows = sorted.slice(startIdx, endIdx);
  const topSpacer = startIdx * ROW_HEIGHT;
  const bottomSpacer = Math.max(0, (sorted.length - endIdx) * ROW_HEIGHT);

  const handleDropOn = (targetId: number) => {
    if (activeQueueId == null || dragId == null || dragId === targetId) return;
    const ids = sorted.map((d) => d.id);
    const fromIdx = ids.indexOf(dragId);
    const toIdx = ids.indexOf(targetId);
    if (fromIdx < 0 || toIdx < 0) return;
    ids.splice(fromIdx, 1);
    ids.splice(toIdx, 0, dragId);
    onReorderQueue(activeQueueId, ids);
    setDragId(null);
  };

  if (sorted.length === 0) {
    return (
      <div className="empty-state">
        <strong>No downloads match this view</strong>
        <span>Press Ctrl+N to add a URL, or click a download link in your browser.</span>
      </div>
    );
  }

  return (
    <>
      <div
        ref={scrollerRef}
        className="table-scroll"
        role="region"
        aria-label="Downloads list"
        tabIndex={0}
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
        onClick={() => setCtxMenu(null)}
      >
        <div role="status" className="sr-only">
          {sortStatusText}
        </div>
        <table className="dl-table">
          <caption className="sr-only">LinuxDM Downloads</caption>
          <thead>
            <tr>
              <th
                scope="col"
                style={{ width: "32%" }}
                aria-sort={sortCol === "file_name" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("file_name", "Name")}
                >
                  <span>File Name</span>
                  <span className="sort-indicator" aria-hidden="true" />
                </button>
              </th>
              <th
                scope="col"
                style={{ width: "11%" }}
                aria-sort={sortCol === "size" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("size", "Size")}
                >
                  <span>Size</span>
                  <span className="sort-indicator" aria-hidden="true" />
                </button>
              </th>
              <th
                scope="col"
                style={{ width: "17%" }}
                aria-sort={sortCol === "progress" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("progress", "Progress")}
                >
                  <span>Progress</span>
                  <span className="sort-indicator" aria-hidden="true" />
                </button>
              </th>
              <th
                scope="col"
                style={{ width: "11%" }}
                aria-sort={sortCol === "speed" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("speed", "Speed")}
                >
                  <span>Speed</span>
                  <span className="sort-indicator" aria-hidden="true" />
                </button>
              </th>
              <th scope="col" style={{ width: "8%" }}>
                Time Left
              </th>
              <th
                scope="col"
                style={{ width: "11%" }}
                aria-sort={sortCol === "status" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("status", "Status")}
                >
                  <span>Status</span>
                  <span className="sort-indicator" aria-hidden="true" />
                </button>
              </th>
              <th
                scope="col"
                style={{ width: "10%" }}
                aria-sort={sortCol === "created_at" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("created_at", "Date Added")}
                >
                  <span>Added</span>
                  <span className="sort-indicator" aria-hidden="true" />
                </button>
              </th>
            </tr>
          </thead>
          <tbody>
            {topSpacer > 0 && (
              <tr style={{ height: topSpacer }} aria-hidden="true">
                <td colSpan={7} />
              </tr>
            )}
            {visibleRows.map((dl) => {
              const live = progressMap[dl.id];
              const downloaded = live?.downloaded ?? dl.downloaded;
              const total = live?.total ?? dl.size;
              const pct = dl.status === "finished" ? 100 : percent(downloaded, total);
              const speed = dl.status === "downloading" ? (live?.speed_bps ?? 0) : 0;
              const eta = dl.status === "downloading" ? live?.eta_secs : null;
              const selected = selectedId === dl.id;

              return (
                <tr
                  key={dl.id}
                  className={selected ? "selected" : undefined}
                  draggable={activeQueueId != null}
                  onDragStart={() => setDragId(dl.id)}
                  onDragOver={(e) => {
                    if (activeQueueId != null) e.preventDefault();
                  }}
                  onDrop={() => handleDropOn(dl.id)}
                  onClick={() => onSelect(dl.id)}
                  onDoubleClick={() =>
                    dl.status === "finished" ? onOpenFile(dl.id) : onOpenProgress(dl)
                  }
                  onContextMenu={(e) => {
                    e.preventDefault();
                    onSelect(dl.id);
                    setCtxMenu({ x: e.clientX, y: e.clientY, dl });
                  }}
                >
                  <td>
                    <div className="file-cell">
                      <span className="file-name" title={dl.file_name}>
                        {dl.file_name}
                      </span>
                      <span className="file-sub" title={dl.error ?? dl.url}>
                        {dl.error
                          ? dl.error
                          : !dl.resumable && dl.status !== "finished"
                            ? "Resume not supported • " + dl.url
                            : dl.url}
                      </span>
                    </div>
                  </td>
                  <td>{formatBytes(total)}</td>
                  <td>
                    <div className="progress-wrap">
                      <div className="progress-track">
                        <div
                          className={`progress-fill ${dl.status}`}
                          style={{ width: `${pct.toFixed(1)}%` }}
                        />
                      </div>
                      <span style={{ fontSize: 11, color: "var(--text-muted)" }}>
                        {pct.toFixed(1)}% ({formatBytes(downloaded)})
                      </span>
                    </div>
                  </td>
                  <td>{formatSpeed(speed)}</td>
                  <td>{formatEta(eta)}</td>
                  <td>
                    <span className={`status-pill status-${dl.status}`}>{dl.status}</span>
                  </td>
                  <td style={{ color: "var(--text-muted)", fontSize: 12 }}>
                    {formatDate(dl.created_at)}
                  </td>
                </tr>
              );
            })}
            {bottomSpacer > 0 && (
              <tr style={{ height: bottomSpacer }} aria-hidden="true">
                <td colSpan={7} />
              </tr>
            )}
          </tbody>
        </table>
      </div>

      {ctxMenu && (
        <div
          className="context-menu"
          style={{ left: Math.min(ctxMenu.x, window.innerWidth - 210), top: Math.min(ctxMenu.y, window.innerHeight - 280) }}
          onClick={() => setCtxMenu(null)}
        >
          {ctxMenu.dl.status === "downloading" || ctxMenu.dl.status === "queued" ? (
            <button type="button" onClick={() => onPause(ctxMenu.dl.id)}>
              <Pause size={14} /> Pause
            </button>
          ) : (
            ctxMenu.dl.status !== "finished" && (
              <button type="button" onClick={() => onResume(ctxMenu.dl.id)}>
                <Play size={14} /> Resume
              </button>
            )
          )}
          <button type="button" onClick={() => onOpenProgress(ctxMenu.dl)}>
            <Info size={14} /> Progress &amp; Segments
          </button>
          <button type="button" onClick={() => onRestart(ctxMenu.dl.id)}>
            <RotateCcw size={14} /> Restart Download
          </button>
          {ctxMenu.dl.status !== "finished" && (
            <button type="button" onClick={() => onRefreshAddress(ctxMenu.dl)}>
              <Link2 size={14} /> Refresh Address…
            </button>
          )}
          <hr />
          {ctxMenu.dl.status === "finished" && (
            <button type="button" onClick={() => onOpenFile(ctxMenu.dl.id)}>
              <ExternalLink size={14} /> Open File
            </button>
          )}
          <button type="button" onClick={() => onOpenFolder(ctxMenu.dl.id)}>
            <FolderOpen size={14} /> Open Containing Folder
          </button>
          <button
            type="button"
            onClick={() => navigator.clipboard?.writeText(ctxMenu.dl.url)}
          >
            <Copy size={14} /> Copy URL
          </button>
          <hr />
          <button type="button" className="danger" onClick={() => onDelete(ctxMenu.dl)}>
            <Trash2 size={14} /> Delete…
          </button>
        </div>
      )}
    </>
  );
}
