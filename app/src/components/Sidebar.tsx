import {
  Archive,
  CheckCircle2,
  Clock,
  Download as DownloadIcon,
  FileText,
  Film,
  Folder,
  Layers,
  ListChecks,
  Music,
  Package,
  PauseCircle,
  Plus,
  Settings2,
} from "lucide-react";
import { formatSpeed } from "../format";
import type { Category, Download, Queue } from "../types";
import { BrandMark } from "./BrandMark";

export type FilterSelection =
  | { kind: "all" }
  | { kind: "status"; status: "downloading" | "finished" | "unfinished" | "queued" }
  | { kind: "category"; category: Category }
  | { kind: "queue"; queueId: number };

interface SidebarProps {
  downloads: Download[];
  queues: Queue[];
  filter: FilterSelection;
  activeCount: number;
  maxSimultaneous: number;
  totalSpeed: number;
  totalConnections: number;
  speedHistory: number[];
  globalSpeedLimit: number | null;
  onSelectFilter: (f: FilterSelection) => void;
  onCreateQueue: () => void;
  onEditQueue: (q: Queue) => void;
  onJumpActive: () => void;
}

const CATEGORIES: { id: Category; label: string; icon: typeof Folder }[] = [
  { id: "compressed", label: "Compressed", icon: Archive },
  { id: "documents", label: "Documents", icon: FileText },
  { id: "music", label: "Music", icon: Music },
  { id: "video", label: "Video", icon: Film },
  { id: "programs", label: "Programs", icon: Package },
  { id: "other", label: "Other", icon: Folder },
];

function filterToKey(f: FilterSelection): string {
  if (f.kind === "all") return "all";
  if (f.kind === "status") return `status:${f.status}`;
  if (f.kind === "category") return `category:${f.category}`;
  return `queue:${f.queueId}`;
}

function keyToFilter(key: string): FilterSelection {
  if (key === "all") return { kind: "all" };
  const [kind, value] = key.split(":");
  if (kind === "status") {
    return {
      kind: "status",
      status: value as "downloading" | "finished" | "unfinished" | "queued",
    };
  }
  if (kind === "category") {
    return { kind: "category", category: value as Category };
  }
  return { kind: "queue", queueId: Number(value) };
}

export function Sidebar({
  downloads,
  queues,
  filter,
  activeCount,
  maxSimultaneous,
  totalSpeed,
  totalConnections,
  speedHistory,
  globalSpeedLimit,
  onSelectFilter,
  onCreateQueue,
  onEditQueue,
  onJumpActive,
}: SidebarProps) {
  const countByStatus = (s: "downloading" | "finished" | "unfinished" | "queued") => {
    if (s === "unfinished") {
      return downloads.filter((d) => d.status !== "finished").length;
    }
    return downloads.filter((d) => d.status === s).length;
  };

  const bars = speedHistory.length > 0 ? speedHistory.slice(-20) : Array(20).fill(0);
  const paddedBars =
    bars.length < 20 ? [...Array(20 - bars.length).fill(0), ...bars] : bars;
  const maxSample = Math.max(...paddedBars, 1);

  return (
    <aside className="sidebar" aria-label="Download filters and queues">
      <div className="sidebar-brand">
        <div className="sidebar-brand-left">
          <BrandMark size={28} />
          <h1 className="sidebar-brand-title">LinuxDM</h1>
        </div>
        <span className="sidebar-brand-tag">v1.0</span>
      </div>

      {/* Compact single-row filter selector for narrow viewports (<= 720px) */}
      <select
        className="sidebar-mobile-select"
        aria-label="Filter transfers"
        value={filterToKey(filter)}
        onChange={(e) => onSelectFilter(keyToFilter(e.target.value))}
      >
        <optgroup label="Status">
          <option value="all">All Downloads ({downloads.length})</option>
          <option value="status:downloading">Downloading ({countByStatus("downloading")})</option>
          <option value="status:queued">Queued ({countByStatus("queued")})</option>
          <option value="status:unfinished">Unfinished ({countByStatus("unfinished")})</option>
          <option value="status:finished">Finished ({countByStatus("finished")})</option>
        </optgroup>
        <optgroup label="Categories">
          {CATEGORIES.map(({ id, label }) => (
            <option key={id} value={`category:${id}`}>
              {label} ({downloads.filter((d) => d.category === id).length})
            </option>
          ))}
        </optgroup>
        {queues.length > 0 && (
          <optgroup label="Queues">
            {queues.map((q) => (
              <option key={q.id} value={`queue:${q.id}`}>
                {q.name} ({downloads.filter((d) => d.queue_id === q.id).length})
              </option>
            ))}
          </optgroup>
        )}
      </select>

      <span className="sidebar-mobile-rate" aria-hidden="true">
        {totalSpeed > 0 ? formatSpeed(totalSpeed) : "0 B/s"}
      </span>

      {/* Scrollable Navigation Sections (keeps telemetry card pinned at bottom) */}
      <div className="sidebar-scroll">
        <section className="sidebar-section" aria-label="Transfer status filters">
          <div className="sidebar-section-header">
            <h2 className="sidebar-section-title">Status</h2>
            <span className="sidebar-capacity" title="Active downloads vs maximum simultaneous slots">
              {activeCount} / {maxSimultaneous}
            </span>
          </div>
          <ul className="sidebar-list">
            <li>
              <button
                type="button"
                className={`sidebar-item${filter.kind === "all" ? " active" : ""}`}
                aria-current={filter.kind === "all" ? "page" : undefined}
                onClick={() => onSelectFilter({ kind: "all" })}
              >
                <span className="sidebar-item-left">
                  <Layers size={15} strokeWidth={1.75} className="sidebar-item-icon" aria-hidden="true" />
                  <span className="sidebar-item-label">All Downloads</span>
                </span>
                <span className="rail-count">{downloads.length}</span>
              </button>
            </li>
            <li>
              <button
                type="button"
                className={`sidebar-item${filter.kind === "status" && filter.status === "downloading" ? " active" : ""}`}
                aria-current={
                  filter.kind === "status" && filter.status === "downloading" ? "page" : undefined
                }
                onClick={() => onSelectFilter({ kind: "status", status: "downloading" })}
              >
                <span className="sidebar-item-left">
                  <DownloadIcon size={15} strokeWidth={1.75} className="sidebar-item-icon" aria-hidden="true" />
                  <span className="sidebar-item-label">Downloading</span>
                </span>
                <span className="rail-count">{countByStatus("downloading")}</span>
              </button>
            </li>
            <li>
              <button
                type="button"
                className={`sidebar-item${filter.kind === "status" && filter.status === "queued" ? " active" : ""}`}
                aria-current={
                  filter.kind === "status" && filter.status === "queued" ? "page" : undefined
                }
                onClick={() => onSelectFilter({ kind: "status", status: "queued" })}
              >
                <span className="sidebar-item-left">
                  <Clock size={15} strokeWidth={1.75} className="sidebar-item-icon" aria-hidden="true" />
                  <span className="sidebar-item-label">Queued</span>
                </span>
                <span className="rail-count">{countByStatus("queued")}</span>
              </button>
            </li>
            <li>
              <button
                type="button"
                className={`sidebar-item${filter.kind === "status" && filter.status === "unfinished" ? " active" : ""}`}
                aria-current={
                  filter.kind === "status" && filter.status === "unfinished" ? "page" : undefined
                }
                onClick={() => onSelectFilter({ kind: "status", status: "unfinished" })}
              >
                <span className="sidebar-item-left">
                  <PauseCircle size={15} strokeWidth={1.75} className="sidebar-item-icon" aria-hidden="true" />
                  <span className="sidebar-item-label">Unfinished</span>
                </span>
                <span className="rail-count">{countByStatus("unfinished")}</span>
              </button>
            </li>
            <li>
              <button
                type="button"
                className={`sidebar-item${filter.kind === "status" && filter.status === "finished" ? " active" : ""}`}
                aria-current={
                  filter.kind === "status" && filter.status === "finished" ? "page" : undefined
                }
                onClick={() => onSelectFilter({ kind: "status", status: "finished" })}
              >
                <span className="sidebar-item-left">
                  <CheckCircle2 size={15} strokeWidth={1.75} className="sidebar-item-icon" aria-hidden="true" />
                  <span className="sidebar-item-label">Finished</span>
                </span>
                <span className="rail-count">{countByStatus("finished")}</span>
              </button>
            </li>
          </ul>
        </section>

        <section className="sidebar-section" aria-label="Category filters">
          <div className="sidebar-section-header">
            <h2 className="sidebar-section-title">Categories</h2>
          </div>
          <ul className="sidebar-list">
            {CATEGORIES.map(({ id, label, icon: Icon }) => {
              const count = downloads.filter((d) => d.category === id).length;
              const active = filter.kind === "category" && filter.category === id;
              return (
                <li key={id}>
                  <button
                    type="button"
                    className={`sidebar-item${active ? " active" : ""}`}
                    aria-current={active ? "page" : undefined}
                    onClick={() => onSelectFilter({ kind: "category", category: id })}
                  >
                    <span className="sidebar-item-left">
                      <Icon size={15} strokeWidth={1.75} className="sidebar-item-icon" aria-hidden="true" />
                      <span className="sidebar-item-label">{label}</span>
                    </span>
                    <span className="rail-count">{count}</span>
                  </button>
                </li>
              );
            })}
          </ul>
        </section>

        <section className="sidebar-section" aria-label="Download queues">
          <div className="sidebar-section-header">
            <h2 className="sidebar-section-title">Queues</h2>
            <button
              type="button"
              className="rail-icon-btn"
              title="New Queue"
              aria-label="Create new queue"
              onClick={onCreateQueue}
            >
              <Plus size={14} strokeWidth={2} aria-hidden="true" />
            </button>
          </div>
          <ul className="sidebar-list">
            {queues.map((q) => {
              const count = downloads.filter((d) => d.queue_id === q.id).length;
              const active = filter.kind === "queue" && filter.queueId === q.id;
              return (
                <li key={q.id} className="sidebar-queue-row">
                  <button
                    type="button"
                    className={`sidebar-item${active ? " active" : ""}`}
                    aria-current={active ? "page" : undefined}
                    onClick={() => onSelectFilter({ kind: "queue", queueId: q.id })}
                  >
                    <span className="sidebar-item-left">
                      <ListChecks size={15} strokeWidth={1.75} className="sidebar-item-icon" aria-hidden="true" />
                      <span className="sidebar-item-label">{q.name}</span>
                      {q.schedule?.enabled && (
                        <Clock
                          size={12}
                          strokeWidth={2}
                          className="sidebar-sched-icon"
                          aria-label="Scheduled queue"
                        />
                      )}
                    </span>
                    <span className="rail-count">{count}</span>
                  </button>
                  <button
                    type="button"
                    className="rail-icon-btn"
                    title={`Edit queue ${q.name}`}
                    aria-label={`Edit queue ${q.name}`}
                    onClick={() => onEditQueue(q)}
                  >
                    <Settings2 size={13} strokeWidth={1.75} aria-hidden="true" />
                  </button>
                </li>
              );
            })}
          </ul>
        </section>
      </div>

      {/* Always-pinned Aggregate Throughput Telemetry Card */}
      <button
        type="button"
        className="rail-telemetry"
        onClick={onJumpActive}
        title="Jump to active transfers"
      >
        <div className="rail-telemetry-head">
          <span>Aggregate Speed</span>
          <span className="rail-telemetry-conns">{totalConnections} conns</span>
        </div>
        <div className={`rail-telemetry-rate${totalSpeed <= 0 ? " idle" : ""}`}>
          {totalSpeed > 0 ? formatSpeed(totalSpeed) : "Idle • 0 B/s"}
        </div>
        <div className="rail-spark-bars" aria-hidden="true">
          {paddedBars.map((val, idx) => {
            const ratio = totalSpeed > 0 && val > 0 ? Math.max(0.14, val / maxSample) : 0.08;
            const isCapped = Boolean(globalSpeedLimit && val >= globalSpeedLimit * 0.92);
            return (
              <span
                key={idx}
                className={`rail-spark-bar${val <= 0 ? " idle" : isCapped ? " capped" : ""}`}
                style={{ height: `${Math.round(ratio * 100)}%` }}
              />
            );
          })}
        </div>
        <div className="rail-telemetry-meta">
          <span>
            {activeCount > 0
              ? `${activeCount} active ${activeCount === 1 ? "transfer" : "transfers"}`
              : "Ready for links"}
          </span>
          <span>{globalSpeedLimit ? `Cap ${formatSpeed(globalSpeedLimit)}` : "Unlimited"}</span>
        </div>
      </button>
    </aside>
  );
}
