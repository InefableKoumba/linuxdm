import { useEffect, useState } from "react";
import { api } from "../api";
import { formatBytes } from "../format";
import type {
  AddDownloadRequest,
  AppSettings,
  ChecksumType,
  ProbeResult,
  Queue,
  StreamInfo,
  StreamVariant,
} from "../types";
import { ModalDialog } from "./ModalDialog";

/** HLS / DASH manifests are downloaded as streams with a quality choice (ENG-16). */
function looksLikeStream(url: string, mime?: string | null): boolean {
  const m = (mime ?? "").toLowerCase();
  if (m.includes("mpegurl") || m.includes("dash+xml")) return true;
  try {
    const path = new URL(url).pathname.toLowerCase();
    return path.endsWith(".m3u8") || path.endsWith(".m3u") || path.endsWith(".mpd");
  } catch {
    return false;
  }
}

function variantDetails(v: StreamVariant): string {
  const parts: string[] = [];
  if (v.width && v.height) parts.push(`${v.width}×${v.height}`);
  if (v.bandwidth) parts.push(`${(v.bandwidth / 1_000_000).toFixed(v.bandwidth < 1_000_000 ? 2 : 1)} Mbps`);
  if (v.codecs) parts.push(v.codecs.split(",").map((c) => c.trim().split(".")[0]).join(" + "));
  if (v.audio_label) parts.push(`audio: ${v.audio_label}`);
  return parts.join(" • ");
}

function formatDuration(secs: number | null): string {
  if (secs == null || secs <= 0) return "";
  const s = Math.round(secs);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}` : `${m}:${String(r).padStart(2, "0")}`;
}

interface NewDownloadModalProps {
  open: boolean;
  initialRequest: AddDownloadRequest | null;
  settings: AppSettings;
  queues: Queue[];
  onClose: () => void;
  onSubmit: (req: AddDownloadRequest, enableSilent: boolean) => Promise<void>;
}

export function NewDownloadModal({
  open,
  initialRequest,
  settings,
  queues,
  onClose,
  onSubmit,
}: NewDownloadModalProps) {
  const [url, setUrl] = useState("");
  const [fileName, setFileName] = useState("");
  const [saveDir, setSaveDir] = useState(settings.default_save_dir);
  const [connections, setConnections] = useState(settings.default_connections);
  const [queueId, setQueueId] = useState<number>(1);
  const [checksumType, setChecksumType] = useState<ChecksumType | "">("");
  const [checksum, setChecksum] = useState("");
  const [authUser, setAuthUser] = useState("");
  const [authPass, setAuthPass] = useState("");
  const [dontAskAgain, setDontAskAgain] = useState(false);
  const [probe, setProbe] = useState<ProbeResult | null>(null);
  const [probing, setProbing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [streamInfo, setStreamInfo] = useState<StreamInfo | null>(null);
  const [variantIdx, setVariantIdx] = useState(0);

  useEffect(() => {
    if (!open) return;
    setError(null);
    setProbe(null);
    setUrl(initialRequest?.url ?? "");
    setFileName(initialRequest?.file_name ?? "");
    setSaveDir(initialRequest?.save_dir ?? settings.default_save_dir);
    setConnections(initialRequest?.connections ?? settings.default_connections);
    setQueueId(initialRequest?.queue_id ?? 1);
    setChecksumType(initialRequest?.checksum_type ?? "");
    setChecksum(initialRequest?.checksum ?? "");
    setAuthUser("");
    setAuthPass("");
    setDontAskAgain(false);
    setStreamInfo(null);
    setVariantIdx(0);
    const initialUrl = initialRequest?.url ?? "";
    if (initialUrl && (initialRequest?.stream || looksLikeStream(initialUrl, initialRequest?.mime))) {
      void loadStream(initialUrl);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, initialRequest, settings]);

  /** Returns false when the URL has no stream (the caller may fall back to a plain file). */
  const loadStream = async (target: string, quiet = false): Promise<boolean> => {
    setProbing(true);
    setError(null);
    try {
      const info = await api.probeStream(
        target,
        initialRequest?.referrer,
        initialRequest?.cookies,
        initialRequest?.user_agent,
        initialRequest?.headers,
      );
      setStreamInfo(info);
      setProbe(null);
      // Keep the quality the browser already picked, if any.
      const wanted = initialRequest?.stream;
      const idx = wanted
        ? info.variants.findIndex(
            (v) => v.video_id === (wanted.video_id ?? null) && v.audio_id === (wanted.audio_id ?? null),
          )
        : -1;
      setVariantIdx(idx >= 0 ? idx : 0);
      if (info.title) setFileName((cur) => cur || info.title || "");
      return true;
    } catch (e) {
      if (!quiet) setError(`Could not read the stream: ${String(e)}`);
      return false;
    } finally {
      setProbing(false);
    }
  };

  const handleProbe = async () => {
    if (!url.trim()) return;
    if (looksLikeStream(url.trim())) {
      await loadStream(url.trim());
      return;
    }
    setStreamInfo(null);
    setProbing(true);
    setError(null);
    try {
      const res = await api.probeUrl(
        url.trim(),
        initialRequest?.referrer,
        initialRequest?.cookies,
        initialRequest?.user_agent,
      );
      if (looksLikeStream(res.final_url, res.mime)) {
        setProbing(false);
        await loadStream(url.trim());
        return;
      }
      // A web page (e.g. YouTube): ask for its video formats (needs yt-dlp), else keep the file info.
      if ((res.mime ?? "").startsWith("text/html")) {
        setProbing(false);
        if (await loadStream(url.trim(), true)) return;
        setProbing(true);
      }
      setProbe(res);
      if (res.suggested_filename && !fileName.trim()) {
        setFileName(res.suggested_filename);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setProbing(false);
    }
  };

  const submitWith = async (startNow: boolean) => {
    if (!url.trim()) {
      setError("Please enter a valid HTTP or HTTPS URL.");
      return;
    }
    const variant = streamInfo?.variants[variantIdx];
    if (streamInfo && (streamInfo.drm_protected || streamInfo.is_live || !variant)) {
      setError("This stream can't be downloaded.");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      const req: AddDownloadRequest = {
        ...initialRequest,
        url: url.trim(),
        final_url: probe?.final_url ?? initialRequest?.final_url ?? null,
        file_name: fileName.trim() || null,
        save_dir: saveDir.trim() || null,
        file_size: probe?.size ?? initialRequest?.file_size ?? null,
        mime: probe?.mime ?? initialRequest?.mime ?? null,
        connections,
        queue_id: queueId,
        checksum_type: checksumType || null,
        checksum: checksum.trim() || null,
        auth: authUser ? { username: authUser, password: authPass } : null,
        start_now: startNow,
        silent: dontAskAgain,
        stream:
          streamInfo && variant
            ? {
                kind: streamInfo.kind,
                video_id: variant.video_id,
                audio_id: variant.audio_id,
                label: variant.label,
              }
            : null,
      };
      if (streamInfo) {
        req.final_url = null;
        req.file_size = null;
        req.mime = null;
        req.checksum_type = null;
        req.checksum = null;
      }
      await onSubmit(req, dontAskAgain);
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <ModalDialog
      open={open}
      title="New Download"
      onClose={onClose}
      footer={
        <>
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="btn"
            disabled={submitting}
            onClick={() => submitWith(false)}
          >
            Download Later
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={submitting}
            onClick={() => submitWith(true)}
          >
            Start Now
          </button>
        </>
      }
    >
      {error && <div className="notice-box">{error}</div>}
      <div className="form-grid">
        <div className="field full">
          <label htmlFor="nd-url">Download URL</label>
          <div style={{ display: "flex", gap: 6 }}>
            <input
              id="nd-url"
              type="url"
              autoFocus
              placeholder="https://example.com/archive.iso"
              value={url}
              onChange={(e) => {
                setUrl(e.target.value);
                setStreamInfo(null);
                setProbe(null);
              }}
            />
            <button
              type="button"
              className="btn"
              disabled={probing || !url.trim()}
              onClick={handleProbe}
            >
              {probing ? "Probing…" : "Check"}
            </button>
          </div>
        </div>

        {probe && (
          <div className="field full">
            <div className="notice-box info">
              Size: <strong>{formatBytes(probe.size)}</strong> •{" "}
              {probe.resumable ? "Multi-connection resume supported" : "Resume not supported (single connection)"}
            </div>
          </div>
        )}

        {streamInfo && (
          <div className="field full">
            <label>
              {streamInfo.kind === "page"
                ? `Video${streamInfo.title ? `: ${streamInfo.title}` : ""}`
                : `${streamInfo.kind === "hls" ? "HLS" : "DASH"} stream`}{" "}
              — choose quality
              {streamInfo.duration_secs ? ` (${formatDuration(streamInfo.duration_secs)})` : ""}
            </label>
            {streamInfo.drm_protected ? (
              <div className="notice-box">
                This stream is DRM-protected. LinuxDM does not download DRM-protected media.
              </div>
            ) : streamInfo.is_live ? (
              <div className="notice-box">Live streams can&apos;t be downloaded yet; only finished videos can.</div>
            ) : (
              <div className="quality-list" role="radiogroup" aria-label="Stream quality">
                {streamInfo.variants.map((v, i) => (
                  <label key={`${v.video_id}-${v.audio_id}-${i}`} className={`quality-option${i === variantIdx ? " selected" : ""}`}>
                    <input
                      type="radio"
                      name="nd-quality"
                      checked={i === variantIdx}
                      onChange={() => setVariantIdx(i)}
                    />
                    <span className="quality-label">{v.label}</span>
                    <span className="quality-details">{variantDetails(v)}</span>
                    <span className="quality-size">
                      {v.estimated_size ? `≈ ${formatBytes(v.estimated_size)}` : ""}
                    </span>
                  </label>
                ))}
              </div>
            )}
            {!streamInfo.ffmpeg_available &&
              streamInfo.variants[variantIdx]?.video_id &&
              streamInfo.variants[variantIdx]?.audio_id && (
                <div className="notice-box">
                  This quality has separate video and audio tracks. Install <code>ffmpeg</code> so LinuxDM
                  can merge them.
                </div>
              )}
          </div>
        )}

        <div className="field">
          <label htmlFor="nd-filename">File Name (optional)</label>
          <input
            id="nd-filename"
            placeholder={streamInfo ? "Page title + quality" : "Auto-detect from server"}
            value={fileName}
            onChange={(e) => setFileName(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor="nd-savedir">Save Folder</label>
          <input
            id="nd-savedir"
            value={saveDir}
            onChange={(e) => setSaveDir(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor="nd-conns">{streamInfo ? "Parallel chunk downloads (1–16)" : "Connections (1–32)"}</label>
          <input
            id="nd-conns"
            type="number"
            min={1}
            max={32}
            value={connections}
            onChange={(e) => setConnections(Math.max(1, Math.min(32, Number(e.target.value) || 1)))}
          />
        </div>

        <div className="field">
          <label htmlFor="nd-queue">Queue</label>
          <select
            id="nd-queue"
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

        <div className="field">
          <label htmlFor="nd-csum-type">Checksum Verification</label>
          <select
            id="nd-csum-type"
            value={checksumType}
            disabled={Boolean(streamInfo)}
            onChange={(e) => setChecksumType(e.target.value as ChecksumType | "")}
          >
            <option value="">None</option>
            <option value="sha256">SHA-256</option>
            <option value="sha1">SHA-1</option>
            <option value="md5">MD5</option>
          </select>
        </div>

        <div className="field">
          <label htmlFor="nd-csum">Expected Hex Digest</label>
          <input
            id="nd-csum"
            placeholder="Optional hex checksum"
            value={checksum}
            disabled={!checksumType}
            onChange={(e) => setChecksum(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor="nd-auth-u">HTTP Auth Username</label>
          <input
            id="nd-auth-u"
            placeholder="Optional"
            value={authUser}
            onChange={(e) => setAuthUser(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor="nd-auth-p">HTTP Auth Password</label>
          <input
            id="nd-auth-p"
            type="password"
            placeholder="Optional"
            value={authPass}
            onChange={(e) => setAuthPass(e.target.value)}
          />
        </div>
      </div>

      {initialRequest && (
        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={dontAskAgain}
            onChange={(e) => setDontAskAgain(e.target.checked)}
          />
          <span>Don&apos;t ask again (start browser-captured downloads silently)</span>
        </label>
      )}
    </ModalDialog>
  );
}
