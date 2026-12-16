import { useEffect, useState } from "react";
import { AlertCircle, Info } from "lucide-react";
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
      setError("Enter a valid fresh download URL.");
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
            onClick={() => void handleSubmit()}
          >
            {busy ? "Verifying…" : "Update & Resume"}
          </button>
        </>
      }
    >
      <div className="notice-box info">
        <Info size={15} aria-hidden="true" />
        <span>
          Paste a fresh download URL for <strong>{download.file_name}</strong>. LinuxDM verifies
          matching file size or ETag and continues the partial file without losing progress.
        </span>
      </div>

      {error && (
        <div className="notice-box error" role="alert">
          <AlertCircle size={15} aria-hidden="true" />
          <span>{error}</span>
        </div>
      )}

      <div className="field">
        <label htmlFor="rf-url">New Download URL</label>
        <input
          id="rf-url"
          className="mono"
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
          className="mono"
          placeholder="session=...; token=..."
          value={cookies}
          onChange={(e) => setCookies(e.target.value)}
        />
      </div>
    </ModalDialog>
  );
}
