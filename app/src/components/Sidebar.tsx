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
import type { Category, Download, Queue } from "../types";

export type FilterSelection =
  | { kind: "all" }
  | { kind: "status"; status: "downloading" | "finished" | "unfinished" | "queued" }
  | { kind: "category"; category: Category }
  | { kind: "queue"; queueId: number };

interface SidebarProps {
  downloads: Download[];
  queues: Queue[];
  filter: FilterSelection;
  onSelectFilter: (f: FilterSelection) => void;
  onCreateQueue: () => void;
  onEditQueue: (q: Queue) => void;
}

const CATEGORIES: { id: Category; label: string; icon: typeof Folder }[] = [
  { id: "compressed", label: "Compressed", icon: Archive },
  { id: "documents", label: "Documents", icon: FileText },
  { id: "music", label: "Music", icon: Music },
  { id: "video", label: "Video", icon: Film },
  { id: "programs", label: "Programs", icon: Package },
  { id: "other", label: "Other", icon: Folder },
];

export function Sidebar({
  downloads,
  queues,
  filter,
  onSelectFilter,
  onCreateQueue,
  onEditQueue,
}: SidebarProps) {
  const countByStatus = (s: "downloading" | "finished" | "unfinished" | "queued") => {
    if (s === "unfinished") {
      return downloads.filter((d) => d.status !== "finished").length;
    }
    return downloads.filter((d) => d.status === s).length;
  };

  return (
    <aside className="sidebar" aria-label="Download filters and queues">
      <div>
        <div className="sidebar-section-title">Status</div>
        <ul className="sidebar-list">
          <li>
            <button
              type="button"
              className={`sidebar-item${filter.kind === "all" ? " active" : ""}`}
              onClick={() => onSelectFilter({ kind: "all" })}
            >
              <span className="sidebar-item-left">
                <Layers size={15} />
                <span className="sidebar-item-label">All Downloads</span>
              </span>
              <span className="badge-count">{downloads.length}</span>
            </button>
          </li>
          <li>
            <button
              type="button"
              className={`sidebar-item${filter.kind === "status" && filter.status === "downloading" ? " active" : ""}`}
              onClick={() => onSelectFilter({ kind: "status", status: "downloading" })}
            >
              <span className="sidebar-item-left">
                <DownloadIcon size={15} />
                <span className="sidebar-item-label">Downloading</span>
              </span>
              <span className="badge-count">{countByStatus("downloading")}</span>
            </button>
          </li>
          <li>
            <button
              type="button"
              className={`sidebar-item${filter.kind === "status" && filter.status === "queued" ? " active" : ""}`}
              onClick={() => onSelectFilter({ kind: "status", status: "queued" })}
            >
              <span className="sidebar-item-left">
                <Clock size={15} />
                <span className="sidebar-item-label">Queued</span>
              </span>
              <span className="badge-count">{countByStatus("queued")}</span>
            </button>
          </li>
          <li>
            <button
              type="button"
              className={`sidebar-item${filter.kind === "status" && filter.status === "unfinished" ? " active" : ""}`}
              onClick={() => onSelectFilter({ kind: "status", status: "unfinished" })}
            >
              <span className="sidebar-item-left">
                <PauseCircle size={15} />
                <span className="sidebar-item-label">Unfinished</span>
              </span>
              <span className="badge-count">{countByStatus("unfinished")}</span>
            </button>
          </li>
          <li>
            <button
              type="button"
              className={`sidebar-item${filter.kind === "status" && filter.status === "finished" ? " active" : ""}`}
              onClick={() => onSelectFilter({ kind: "status", status: "finished" })}
            >
              <span className="sidebar-item-left">
                <CheckCircle2 size={15} />
                <span className="sidebar-item-label">Finished</span>
              </span>
              <span className="badge-count">{countByStatus("finished")}</span>
            </button>
          </li>
        </ul>
      </div>

      <div>
        <div className="sidebar-section-title">Categories</div>
        <ul className="sidebar-list">
          {CATEGORIES.map(({ id, label, icon: Icon }) => {
            const count = downloads.filter((d) => d.category === id).length;
            const active = filter.kind === "category" && filter.category === id;
            return (
              <li key={id}>
                <button
                  type="button"
                  className={`sidebar-item${active ? " active" : ""}`}
                  onClick={() => onSelectFilter({ kind: "category", category: id })}
                >
                  <span className="sidebar-item-left">
                    <Icon size={15} />
                    <span className="sidebar-item-label">{label}</span>
                  </span>
                  <span className="badge-count">{count}</span>
                </button>
              </li>
            );
          })}
        </ul>
      </div>

      <div>
        <div className="sidebar-section-title">
          <span>Queues</span>
          <button
            type="button"
            className="btn btn-icon btn-ghost"
            title="New Queue"
            aria-label="Create new queue"
            onClick={onCreateQueue}
          >
            <Plus size={14} />
          </button>
        </div>
        <ul className="sidebar-list">
          {queues.map((q) => {
            const count = downloads.filter((d) => d.queue_id === q.id).length;
            const active = filter.kind === "queue" && filter.queueId === q.id;
            return (
              <li key={q.id} style={{ display: "flex", alignItems: "center", gap: 2 }}>
                <button
                  type="button"
                  className={`sidebar-item${active ? " active" : ""}`}
                  style={{ flex: 1 }}
                  onClick={() => onSelectFilter({ kind: "queue", queueId: q.id })}
                >
                  <span className="sidebar-item-left">
                    <ListChecks size={15} />
                    <span className="sidebar-item-label">
                      {q.name}
                      {q.schedule?.enabled ? " ⏰" : ""}
                    </span>
                  </span>
                  <span className="badge-count">{count}</span>
                </button>
                <button
                  type="button"
                  className="btn btn-icon btn-ghost"
                  title={`Edit queue ${q.name}`}
                  aria-label={`Edit queue ${q.name}`}
                  onClick={() => onEditQueue(q)}
                >
                  <Settings2 size={13} />
                </button>
              </li>
            );
          })}
        </ul>
      </div>
    </aside>
  );
}
