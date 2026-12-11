import { useEffect, useState } from "react";
import { api } from "../api";
import type { Download } from "../types";
import { ModalDialog } from "./ModalDialog";

interface RefreshLinkModalProps {
  download: Download | null;
  onClose: () => void;
  onRefreshed: () => void;
}

export function RefreshLinkModal({
  download,
  onClose,
  onRefreshed,
}: RefreshLinkModalProps) {
  const [newUrl, setNewUrl] = useState("");
  const [cookies, setCookies] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!download) return;
    setNewUrl(download.url);
    setCookies("");
    setError(null);
  }, [download]);

  if (!download) return null;

  const handleSubmit = async () => {
    if (!newUrl.trim()) {
      setError("Enter a valid fresh URL.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.refreshAddress({
        download_id: download.id,
        new_url: newUrl.trim(),
        cookies: cookies.trim() || null,
      });
      onRefreshed();
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <ModalDialog
      open={Boolean(download)}
      title={`Refresh Address — ${download.file_name}`}
      onClose={onClose}
      footer={
        <>
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy}
            onClick={handleSubmit}
          >
            {busy ? "Verifying…" : "Update & Resume"}
          </button>
        </>
      }
    >
      <div className="notice-box info">
        Paste a fresh download URL for <strong>{download.file_name}</strong>. LinuxDM will verify
        matching file size/ETag and continue the existing partial file without losing progress.
      </div>
      {error && <div className="notice-box">{error}</div>}
      <div className="field">
        <label htmlFor="rf-url">New Download URL</label>
        <input
          id="rf-url"
          type="url"
          autoFocus
          value={newUrl}
          onChange={(e) => setNewUrl(e.target.value)}
        />
      </div>
      <div className="field">
        <label htmlFor="rf-cookies">Updated Cookies (optional)</label>
        <input
          id="rf-cookies"
          placeholder="session=...; token=..."
          value={cookies}
          onChange={(e) => setCookies(e.target.value)}
        />
      </div>
    </ModalDialog>
  );
}
