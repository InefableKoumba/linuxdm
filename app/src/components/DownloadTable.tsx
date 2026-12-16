import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  Copy,
  Download as DownloadIcon,
  ExternalLink,
  FolderOpen,
  Info,
  Link2,
  MoreVertical,
  Pause,
  Play,
  Plus,
  RotateCcw,
  Trash2,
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
  hasActiveFilter: boolean;
  onSelect: (id: number | null) => void;
  onOpenProgress: (dl: Download) => void;
  onPause: (id: number) => void;
  onResume: (id: number) => void;
  onRestart: (id: number) => void;
  onDelete: (dl: Download) => void;
  onRefreshAddress: (dl: Download) => void;
  onOpenFile: (id: number) => void;
  onOpenFolder: (id: number) => void;
  onCopyUrl: (url: string) => void;
  onReorderQueue: (queueId: number, orderedIds: number[]) => void;
  onAddNew: () => void;
  onClearFilters: () => void;
}

const ROW_HEIGHT = 52;
const OVERSCAN = 12;
const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

function SortGlyph({ active, dir }: { active: boolean; dir: "ascending" | "descending" }) {
  if (!active) {
    return <ArrowUpDown size={12} strokeWidth={1.75} className="sort-icon" aria-hidden="true" />;
  }
  return dir === "ascending" ? (
    <ArrowUp size={12} strokeWidth={2.2} className="sort-icon" aria-hidden="true" />
  ) : (
    <ArrowDown size={12} strokeWidth={2.2} className="sort-icon" aria-hidden="true" />
  );
}

function hostFromUrl(raw: string): string {
  try {
    return new URL(raw).hostname;
  } catch {
    return raw;
  }
}

export function DownloadTable({
  downloads,
  progressMap,
  selectedId,
  activeQueueId,
  hasActiveFilter,
  onSelect,
  onOpenProgress,
  onPause,
  onResume,
  onRestart,
  onDelete,
  onRefreshAddress,
  onOpenFile,
  onOpenFolder,
  onCopyUrl,
  onReorderQueue,
  onAddNew,
  onClearFilters,
}: DownloadTableProps) {
  const [sortCol, setSortCol] = useState<SortColumn>("created_at");
  const [sortDir, setSortDir] = useState<"ascending" | "descending">("descending");
  const [sortStatusText, setSortStatusText] = useState("");
  const [scrollTop, setScrollTop] = useState(0);
  const [dragId, setDragId] = useState<number | null>(null);
  const [ctxMenu, setCtxMenu] = useState<{ x: number; y: number; dl: Download } | null>(null);
  const scrollerRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!ctxMenu) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setCtxMenu(null);
    };
    const onPointerDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setCtxMenu(null);
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mousedown", onPointerDown);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mousedown", onPointerDown);
    };
  }, [ctxMenu]);

  const toggleSort = (col: SortColumn, label: string) => {
    const nextDir =
      sortCol === col && sortDir === "ascending" ? "descending" : "ascending";
    setSortCol(col);
    setSortDir(nextDir);
    setSortStatusText(`Sorted by ${label}, ${nextDir}, ${downloads.length} rows`);
  };

  const sorted = useMemo(() => {
    if (activeQueueId != null) {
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
        <div className="empty-state-icon" aria-hidden="true">
          <DownloadIcon size={20} strokeWidth={1.75} />
        </div>
        <h2>{hasActiveFilter ? "No transfers match this filter" : "Ready for your first download"}</h2>
        <p>
          {hasActiveFilter
            ? "Try a different search query or switch back to All Downloads."
            : "Press Ctrl+N to add a URL or HLS/DASH stream, or click any download link in your browser."}
        </p>
        <div className="empty-state-actions">
          {hasActiveFilter ? (
            <button type="button" className="btn" onClick={onClearFilters}>
              Show All Downloads
            </button>
          ) : (
            <button type="button" className="btn btn-primary" onClick={onAddNew}>
              <Plus size={14} aria-hidden="true" /> Add URL
            </button>
          )}
        </div>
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
          <colgroup>
            <col className="col-name" />
            <col className="col-size col-hide-md col-hide-sm" />
            <col className="col-progress" />
            <col className="col-speed col-hide-sm" />
            <col className="col-eta col-hide-md col-hide-sm" />
            <col className="col-status col-hide-sm" />
            <col className="col-added col-hide-md col-hide-sm" />
            <col className="col-actions" />
          </colgroup>
          <thead>
            <tr>
              <th
                scope="col"
                aria-sort={activeQueueId == null && sortCol === "file_name" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("file_name", "File Name")}
                >
                  <span>File Name</span>
                  <SortGlyph active={activeQueueId == null && sortCol === "file_name"} dir={sortDir} />
                </button>
              </th>
              <th
                scope="col"
                className="col-num col-hide-md col-hide-sm"
                aria-sort={activeQueueId == null && sortCol === "size" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("size", "Size")}
                >
                  <span>Size</span>
                  <SortGlyph active={activeQueueId == null && sortCol === "size"} dir={sortDir} />
                </button>
              </th>
              <th
                scope="col"
                aria-sort={activeQueueId == null && sortCol === "progress" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("progress", "Progress")}
                >
                  <span>Progress</span>
                  <SortGlyph active={activeQueueId == null && sortCol === "progress"} dir={sortDir} />
                </button>
              </th>
              <th
                scope="col"
                className="col-num col-hide-sm"
                aria-sort={activeQueueId == null && sortCol === "speed" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("speed", "Speed")}
                >
                  <span>Speed</span>
                  <SortGlyph active={activeQueueId == null && sortCol === "speed"} dir={sortDir} />
                </button>
              </th>
              <th scope="col" className="col-num col-hide-md col-hide-sm">
                ETA
              </th>
              <th
                scope="col"
                className="col-hide-sm"
                aria-sort={activeQueueId == null && sortCol === "status" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("status", "Status")}
                >
                  <span>Status</span>
                  <SortGlyph active={activeQueueId == null && sortCol === "status"} dir={sortDir} />
                </button>
              </th>
              <th
                scope="col"
                className="col-hide-md col-hide-sm"
                aria-sort={activeQueueId == null && sortCol === "created_at" ? sortDir : undefined}
              >
                <button
                  type="button"
                  className="sort-btn"
                  aria-description="Sortable"
                  onClick={() => toggleSort("created_at", "Date Added")}
                >
                  <span>Added</span>
                  <SortGlyph active={activeQueueId == null && sortCol === "created_at"} dir={sortDir} />
                </button>
              </th>
              <th scope="col" className="col-actions">
                <span className="sr-only">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {topSpacer > 0 && (
              <tr style={{ height: topSpacer }} aria-hidden="true">
                <td colSpan={8} />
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
              const liveSegs = live?.segments?.length ? live.segments.slice(0, 8) : null;
              const host = hostFromUrl(dl.url);
              const subText = dl.error
                ? dl.error
                : dl.stream
                  ? `${host} • ${dl.stream.kind.toUpperCase()}${dl.stream.label ? ` ${dl.stream.label}` : ""}`
                  : !dl.resumable && dl.status !== "finished"
                    ? `${host} • Resume not supported`
                    : `${host} • ${dl.connections} ${dl.connections === 1 ? "lane" : "lanes"}`;

              return (
                <tr
                  key={dl.id}
                  className={`${selected ? "selected" : ""}${dragId === dl.id ? " dragging" : ""}`.trim() || undefined}
                  draggable={activeQueueId != null}
                  onDragStart={() => setDragId(dl.id)}
                  onDragEnd={() => setDragId(null)}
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
                      <span className={`file-row-dot ${dl.status}`} aria-hidden="true" />
                      <div className="file-cell-text">
                        <div className="file-name-row">
                          <span className="file-name" title={dl.file_name}>
                            {dl.file_name}
                          </span>
                          {dl.stream && (
                            <span className="stream-chip">
                              {dl.stream.label ?? dl.stream.kind.toUpperCase()}
                            </span>
                          )}
                          <span className={`status-tag status-inline-sm status-${dl.status}`}>
                            {dl.status}
                          </span>
                        </div>
                        <span
                          className={`file-sub${dl.error ? " error-text" : ""}`}
                          title={dl.error ?? dl.url}
                        >
                          {subText}
                          {!dl.error && total != null && (
                            <span className="size-inline-md tabular"> • {formatBytes(total)}</span>
                          )}
                        </span>
                      </div>
                    </div>
                  </td>
                  <td className="col-num col-hide-md col-hide-sm">{formatBytes(total)}</td>
                  <td>
                    <div className="progress-wrap">
                      <div className="micro-track" aria-hidden="true">
                        {liveSegs ? (
                          liveSegs.map((seg) => {
                            const len = Math.max(1, seg.end - seg.start + 1);
                            const sp = Math.min(100, (seg.done / len) * 100);
                            return (
                              <span key={seg.index} className="micro-track-cell">
                                <span
                                  className={`micro-track-fill${sp >= 99.9 ? " finished" : ""}`}
                                  style={{ display: "block", width: `${sp.toFixed(1)}%` }}
                                />
                              </span>
                            );
                          })
                        ) : (
                          <span className="micro-track-cell">
                            <span
                              className={`micro-track-fill ${dl.status}`}
                              style={{ display: "block", width: `${pct.toFixed(1)}%` }}
                            />
                          </span>
                        )}
                      </div>
                      <div className="progress-meta">
                        <span>{pct.toFixed(1)}%</span>
                        <span className="progress-bytes">{formatBytes(downloaded)}</span>
                        {speed > 0 && (
                          <span className="progress-speed-sm">{formatSpeed(speed)}</span>
                        )}
                      </div>
                    </div>
                  </td>
                  <td className="col-num col-hide-sm">
                    <span className={`speed-val${speed <= 0 ? " idle" : ""}`}>
                      {formatSpeed(speed)}
                    </span>
                  </td>
                  <td className="col-num col-hide-md col-hide-sm">{formatEta(eta)}</td>
                  <td className="col-hide-sm">
                    <span className={`status-tag status-${dl.status}`}>{dl.status}</span>
                  </td>
                  <td className="date-cell col-hide-md col-hide-sm">{formatDate(dl.created_at)}</td>
                  <td className="col-actions">
                    <button
                      type="button"
                      className="row-menu-btn"
                      aria-label={`Actions for ${dl.file_name}`}
                      aria-haspopup="menu"
                      aria-expanded={ctxMenu?.dl.id === dl.id}
                      onClick={(e) => {
                        e.stopPropagation();
                        onSelect(dl.id);
                        const rect = e.currentTarget.getBoundingClientRect();
                        setCtxMenu({ x: rect.right - 210, y: rect.bottom + 4, dl });
                      }}
                    >
                      <MoreVertical size={14} strokeWidth={1.75} aria-hidden="true" />
                    </button>
                  </td>
                </tr>
              );
            })}
            {bottomSpacer > 0 && (
              <tr style={{ height: bottomSpacer }} aria-hidden="true">
                <td colSpan={8} />
              </tr>
            )}
          </tbody>
        </table>
      </div>

      {ctxMenu && (
        <div
          ref={menuRef}
          className="context-menu"
          role="menu"
          aria-label={`Actions for ${ctxMenu.dl.file_name}`}
          style={{
            left: Math.max(8, Math.min(ctxMenu.x, window.innerWidth - 224)),
            top: Math.max(8, Math.min(ctxMenu.y, window.innerHeight - 300)),
          }}
          onClick={() => setCtxMenu(null)}
        >
          {ctxMenu.dl.status === "downloading" || ctxMenu.dl.status === "queued" ? (
            <button type="button" role="menuitem" onClick={() => onPause(ctxMenu.dl.id)}>
              <Pause size={14} aria-hidden="true" /> Pause
            </button>
          ) : (
            ctxMenu.dl.status !== "finished" && (
              <button type="button" role="menuitem" onClick={() => onResume(ctxMenu.dl.id)}>
                <Play size={14} aria-hidden="true" /> Resume
              </button>
            )
          )}
          <button type="button" role="menuitem" onClick={() => onOpenProgress(ctxMenu.dl)}>
            <Info size={14} aria-hidden="true" /> Progress &amp; Segments
          </button>
          <button type="button" role="menuitem" onClick={() => onRestart(ctxMenu.dl.id)}>
            <RotateCcw size={14} aria-hidden="true" /> Restart Download
          </button>
          {ctxMenu.dl.status !== "finished" && (
            <button type="button" role="menuitem" onClick={() => onRefreshAddress(ctxMenu.dl)}>
              <Link2 size={14} aria-hidden="true" /> Refresh Address…
            </button>
          )}
          <hr />
          {ctxMenu.dl.status === "finished" && (
            <button type="button" role="menuitem" onClick={() => onOpenFile(ctxMenu.dl.id)}>
              <ExternalLink size={14} aria-hidden="true" /> Open File
            </button>
          )}
          <button type="button" role="menuitem" onClick={() => onOpenFolder(ctxMenu.dl.id)}>
            <FolderOpen size={14} aria-hidden="true" /> Open Containing Folder
          </button>
          <button type="button" role="menuitem" onClick={() => onCopyUrl(ctxMenu.dl.url)}>
            <Copy size={14} aria-hidden="true" /> Copy URL
          </button>
          <hr />
          <button type="button" role="menuitem" className="danger" onClick={() => onDelete(ctxMenu.dl)}>
            <Trash2 size={14} aria-hidden="true" /> Delete…
          </button>
        </div>
      )}
    </>
  );
}
