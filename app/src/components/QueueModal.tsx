import { useEffect, useState } from "react";
import type { OnCompleteAction, Queue, ScheduleConfig } from "../types";
import { ModalDialog } from "./ModalDialog";

interface QueueModalProps {
  open: boolean;
  editing: Queue | null;
  onClose: () => void;
  onSave: (queue: Queue, isNew: boolean) => Promise<void>;
  onDelete: (queueId: number) => Promise<void>;
}

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

export function QueueModal({
  open,
  editing,
  onClose,
  onSave,
  onDelete,
}: QueueModalProps) {
  const [name, setName] = useState("");
  const [maxParallel, setMaxParallel] = useState(3);
  const [speedKbps, setSpeedKbps] = useState("");
  const [onComplete, setOnComplete] = useState<OnCompleteAction>("none");
  const [schedEnabled, setSchedEnabled] = useState(false);
  const [startTime, setStartTime] = useState("01:00");
  const [stopTime, setStopTime] = useState("07:00");
  const [days, setDays] = useState<number[]>([]);
  const [oneOff, setOneOff] = useState(false);

  useEffect(() => {
    if (!open) return;
    if (editing) {
      setName(editing.name);
      setMaxParallel(editing.max_parallel);
      setSpeedKbps(editing.speed_limit ? String(Math.round(editing.speed_limit / 1024)) : "");
      setOnComplete(editing.on_complete);
      setSchedEnabled(editing.schedule?.enabled ?? false);
      setStartTime(editing.schedule?.start_time ?? "01:00");
      setStopTime(editing.schedule?.stop_time ?? "07:00");
      setDays(editing.schedule?.days_of_week ?? []);
      setOneOff(editing.schedule?.one_off ?? false);
    } else {
      setName("Night Queue");
      setMaxParallel(2);
      setSpeedKbps("");
      setOnComplete("notify");
      setSchedEnabled(false);
      setStartTime("01:00");
      setStopTime("07:00");
      setDays([]);
      setOneOff(false);
    }
  }, [open, editing]);

  const toggleDay = (d: number) => {
    setDays((prev) => (prev.includes(d) ? prev.filter((x) => x !== d) : [...prev, d].sort()));
  };

  const handleSave = async () => {
    if (!name.trim()) return;
    const schedule: ScheduleConfig | null = schedEnabled
      ? {
          enabled: true,
          start_time: startTime || null,
          stop_time: stopTime || null,
          days_of_week: days,
          one_off: oneOff,
        }
      : null;
    const bps = Number(speedKbps) > 0 ? Math.round(Number(speedKbps) * 1024) : null;
    await onSave(
      {
        id: editing?.id ?? 0,
        name: name.trim(),
        max_parallel: maxParallel,
        speed_limit: bps,
        schedule,
        on_complete: onComplete,
      },
      !editing,
    );
    onClose();
  };

  return (
    <ModalDialog
      open={open}
      title={editing ? `Edit Queue — ${editing.name}` : "Create New Queue"}
      onClose={onClose}
      footer={
        <>
          {editing && editing.id !== 1 && (
            <button
              type="button"
              className="btn btn-danger dialog-footer-start"
              onClick={async () => {
                await onDelete(editing.id);
                onClose();
              }}
            >
              Delete Queue
            </button>
          )}
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
          <button type="button" className="btn btn-primary" onClick={() => void handleSave()}>
            Save Queue
          </button>
        </>
      }
    >
      <div className="form-grid">
        <div className="field full">
          <label htmlFor="q-name">Queue Name</label>
          <input
            id="q-name"
            autoFocus
            value={name}
            disabled={editing?.id === 1}
            onChange={(e) => setName(e.target.value)}
          />
        </div>
        <div className="field">
          <label htmlFor="q-par">Simultaneous Downloads</label>
          <input
            id="q-par"
            className="tabular"
            type="number"
            min={1}
            max={20}
            value={maxParallel}
            onChange={(e) => setMaxParallel(Math.max(1, Number(e.target.value) || 1))}
          />
        </div>
        <div className="field">
          <label htmlFor="q-speed">Queue Speed Limit (KiB/s)</label>
          <input
            id="q-speed"
            className="tabular"
            type="number"
            min={0}
            placeholder="Unlimited"
            value={speedKbps}
            onChange={(e) => setSpeedKbps(e.target.value)}
          />
        </div>
        <div className="field full">
          <label htmlFor="q-done">When Queue Finishes</label>
          <select
            id="q-done"
            value={onComplete}
            onChange={(e) => setOnComplete(e.target.value as OnCompleteAction)}
          >
            <option value="none">Do nothing</option>
            <option value="notify">Show desktop notification</option>
            <option value="quit">Quit LinuxDM (60 s countdown)</option>
            <option value="suspend">Suspend computer via logind (60 s countdown)</option>
            <option value="shutdown">Shut down computer via logind (60 s countdown)</option>
          </select>
        </div>
      </div>

      <label className="checkbox-row">
        <input
          type="checkbox"
          checked={schedEnabled}
          onChange={(e) => setSchedEnabled(e.target.checked)}
        />
        <span>Enable schedule for this queue</span>
      </label>

      {schedEnabled && (
        <div className="form-grid">
          <div className="field">
            <label htmlFor="q-start">Start Time</label>
            <input
              id="q-start"
              className="tabular"
              type="time"
              value={startTime}
              onChange={(e) => setStartTime(e.target.value)}
            />
          </div>
          <div className="field">
            <label htmlFor="q-stop">Stop Time</label>
            <input
              id="q-stop"
              className="tabular"
              type="time"
              value={stopTime}
              onChange={(e) => setStopTime(e.target.value)}
            />
          </div>
          <div className="field full">
            <label>Days of Week (empty = every day)</label>
            <div className="day-picker" role="group" aria-label="Scheduled days">
              {DAYS.map((label, i) => (
                <button
                  key={label}
                  type="button"
                  className="btn btn-compact"
                  aria-pressed={days.includes(i)}
                  onClick={() => toggleDay(i)}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>
          <div className="field full">
            <label className="checkbox-row">
              <input
                type="checkbox"
                checked={oneOff}
                onChange={(e) => setOneOff(e.target.checked)}
              />
              <span>One-off schedule (disable after firing once)</span>
            </label>
          </div>
        </div>
      )}
    </ModalDialog>
  );
}
