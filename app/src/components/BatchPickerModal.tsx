import { useEffect, useMemo, useState } from "react";
import type {
  AddDownloadRequest,
  AppSettings,
  BatchCapturePayload,
  Queue,
} from "../types";
import { ModalDialog } from "./ModalDialog";

interface BatchPickerModalProps {
  payload: BatchCapturePayload | null;
  settings: AppSettings;
  queues: Queue[];
  onClose: () => void;
  onAddBatch: (requests: AddDownloadRequest[]) => Promise<void>;
}

function extOf(url: string): string {
  try {
    const pathname = new URL(url).pathname;
    const dot = pathname.lastIndexOf(".");
    if (dot > pathname.lastIndexOf("/") + 1) {
      return pathname.slice(dot + 1).toLowerCase();
    }
  } catch {
    // ignore
  }
  return "";
}

export function BatchPickerModal({
  payload,
  settings,
  queues,
  onClose,
  onAddBatch,
}: BatchPickerModalProps) {
  const [pattern, setPattern] = useState("");
  const [extFilter, setExtFilter] = useState<string>("all");
  const [selected, setSelected] = useState<Record<string, boolean>>({});
  const [queueId, setQueueId] = useState(1);
  const [saveDir, setSaveDir] = useState(settings.default_save_dir);
  const [startNow, setStartNow] = useState(true);

  useEffect(() => {
    if (!payload) return;
    setPattern("");
    setExtFilter("all");
    setSaveDir(settings.default_save_dir);
    const initial: Record<string, boolean> = {};
    for (const item of payload.items) {
      initial[item.url] = true;
    }
    setSelected(initial);
  }, [payload, settings.default_save_dir]);

  const extensions = useMemo(() => {
    if (!payload) return [];
    const set = new Set<string>();
    for (const it of payload.items) {
      const e = extOf(it.url);
      if (e) set.add(e);
    }
    return [...set].sort();
  }, [payload]);

  const filtered = useMemo(() => {
    if (!payload) return [];
    const q = pattern.trim().toLowerCase();
    return payload.items.filter((it) => {
      if (extFilter !== "all" && extOf(it.url) !== extFilter) return false;
      if (!q) return true;
      return (
        it.url.toLowerCase().includes(q) ||
        (it.text?.toLowerCase().includes(q) ?? false) ||
        (it.filename?.toLowerCase().includes(q) ?? false)
      );
    });
  }, [payload, pattern, extFilter]);

  if (!payload) return null;

  const selectedVisible = filtered.filter((it) => selected[it.url]);

  const setAllFiltered = (checked: boolean) => {
    setSelected((prev) => {
      const next = { ...prev };
      for (const it of filtered) next[it.url] = checked;
      return next;
    });
  };

  const handleConfirm = async () => {
    const requests: AddDownloadRequest[] = selectedVisible.map((it) => {
      let origin = "";
      try {
        origin = new URL(it.url).origin;
      } catch {
        origin = "";
      }
      return {
        url: it.url,
        referrer: payload.page_url,
        page_url: payload.page_url,
        file_name: it.filename,
        save_dir: saveDir.trim() || null,
        cookies: payload.cookies_by_origin[origin] ?? null,
        user_agent: payload.user_agent,
        queue_id: queueId,
        start_now: startNow,
        silent: true,
      };
    });
    if (requests.length > 0) {
      await onAddBatch(requests);
    }
    onClose();
  };

  return (
    <ModalDialog
      open={Boolean(payload)}
      title={`Download All Links (${selectedVisible.length} selected)`}
      wide
      onClose={onClose}
      footer={
        <>
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={selectedVisible.length === 0}
            onClick={handleConfirm}
          >
            Add {selectedVisible.length} Download{selectedVisible.length === 1 ? "" : "s"}
          </button>
        </>
      }
    >
      <div className="form-grid">
        <div className="field">
          <label htmlFor="bp-filter">Filter by text or URL</label>
          <input
            id="bp-filter"
            autoFocus
            placeholder="e.g. ubuntu, .iso, 2026"
            value={pattern}
            onChange={(e) => setPattern(e.target.value)}
          />
        </div>
        <div className="field">
          <label htmlFor="bp-ext">File Extension</label>
          <select
            id="bp-ext"
            value={extFilter}
            onChange={(e) => setExtFilter(e.target.value)}
          >
            <option value="all">All extensions ({payload.items.length})</option>
            {extensions.map((ext) => (
              <option key={ext} value={ext}>
                .{ext}
              </option>
            ))}
          </select>
        </div>
        <div className="field">
          <label htmlFor="bp-dir">Save Folder</label>
          <input
            id="bp-dir"
            value={saveDir}
            onChange={(e) => setSaveDir(e.target.value)}
          />
        </div>
        <div className="field">
          <label htmlFor="bp-queue">Target Queue</label>
          <select
            id="bp-queue"
            value={queueId}
            onChange={(e) => setQueueId(Number(e.target.value))}
          >
            {queues.map((q) => (
              <option key={q.id} value={q.id}>
                {q.name}
              </option>
            ))}
          </select>
        </div>
      </div>

      <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
        <button type="button" className="btn" onClick={() => setAllFiltered(true)}>
          Select All Shown
        </button>
        <button type="button" className="btn" onClick={() => setAllFiltered(false)}>
          Select None
        </button>
        <label className="checkbox-row" style={{ marginLeft: "auto" }}>
          <input
            type="checkbox"
            checked={startNow}
            onChange={(e) => setStartNow(e.target.checked)}
          />
          <span>Start queue immediately</span>
        </label>
      </div>

      <div
        style={{
          maxHeight: 280,
          overflowY: "auto",
          border: "1px solid var(--border)",
          borderRadius: 6,
        }}
      >
        {filtered.map((it) => (
          <label
            key={it.url}
            className="checkbox-row"
            style={{
              padding: "6px 10px",
              borderBottom: "1px solid color-mix(in srgb, var(--border) 50%, transparent)",
            }}
          >
            <input
              type="checkbox"
              checked={Boolean(selected[it.url])}
              onChange={(e) =>
                setSelected((prev) => ({ ...prev, [it.url]: e.target.checked }))
              }
            />
            <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
              <strong>{it.filename || it.text || it.url}</strong>
              <span style={{ display: "block", fontSize: 11, color: "var(--text-muted)" }}>
                {it.url}
              </span>
            </span>
          </label>
        ))}
      </div>
    </ModalDialog>
  );
}
