use crate::checksum::verify_file_checksum;
use crate::db::Database;
use crate::disk::{ensure_disk_space, finalize_part_file, open_and_preallocate_part_file, write_all_at};
use crate::error::{is_disk_full_io, LinuxDmError, Result};
use crate::filename::{resolve_filename_conflict, safe_destination_path};
use crate::models::{
    AppSettings, Download, DownloadSecrets, DownloadStatus, ProgressSnapshot, Segment,
    SegmentSnapshot,
};
use crate::probe::{apply_request_context, build_http_client, probe_url};
use crate::rate_limit::RateLimiter;
use chrono::Utc;
use futures_util::StreamExt;
use reqwest::header::{RANGE, RETRY_AFTER};
use reqwest::{Client, StatusCode};
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};
use tracing::{debug, info, warn};

/// Minimum segment size for initial splitting and dynamic half-splitting (128 KiB).
pub const MIN_SEGMENT_SIZE: u64 = 128 * 1024;
/// How often segment progress is persisted to SQLite (ENG-07 / NFR-R2: <= 2 s).
const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(1);
/// How often live UI progress snapshots are emitted.
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlSignal {
    Run,
    Pause,
    Cancel,
}

struct SegmentBounds {
    end: u64,
    done: u64,
    reserved: u64,
    in_use: bool,
}

struct LiveSegment {
    index: u32,
    start: u64,
    bounds: Mutex<SegmentBounds>,
}

impl LiveSegment {
    fn new(index: u32, start: u64, end: u64, done: u64) -> Self {
        Self {
            index,
            start,
            bounds: Mutex::new(SegmentBounds {
                end,
                done,
                reserved: done,
                in_use: false,
            }),
        }
    }

    fn snapshot(&self, download_id: i64) -> (Segment, bool) {
        let b = self.bounds.lock().unwrap_or_else(|e| e.into_inner());
        (
            Segment {
                download_id,
                index: self.index,
                start: self.start,
                end: b.end,
                done: b.done,
                updated_at: Utc::now(),
            },
            b.in_use,
        )
    }

    fn remaining_unreserved(&self) -> u64 {
        let b = self.bounds.lock().unwrap_or_else(|e| e.into_inner());
        let total = if b.end >= self.start {
            b.end - self.start + 1
        } else {
            0
        };
        total.saturating_sub(b.reserved)
    }
}

/// Coordinates segments across worker tasks, including IDM-style dynamic segmentation (ENG-04).
pub struct SegmentCoordinator {
    download_id: i64,
    segments: Mutex<Vec<Arc<LiveSegment>>>,
    total_downloaded: AtomicU64,
    active_workers: AtomicU64,
}

impl SegmentCoordinator {
    pub fn from_existing(download_id: i64, existing: Vec<Segment>) -> Self {
        let mut total_done = 0u64;
        let live: Vec<Arc<LiveSegment>> = existing
            .into_iter()
            .map(|s| {
                total_done = total_done.saturating_add(s.done);
                Arc::new(LiveSegment::new(s.index, s.start, s.end, s.done))
            })
            .collect();
        Self {
            download_id,
            segments: Mutex::new(live),
            total_downloaded: AtomicU64::new(total_done),
            active_workers: AtomicU64::new(0),
        }
    }

    pub fn initial(download_id: i64, total_size: u64, connections: u32) -> Self {
        let count = compute_initial_segment_count(total_size, connections);
        let chunk = total_size / count as u64;
        let mut segs = Vec::with_capacity(count as usize);
        let mut start = 0u64;
        for i in 0..count {
            let end = if i + 1 == count {
                total_size - 1
            } else {
                start + chunk - 1
            };
            segs.push(Arc::new(LiveSegment::new(i, start, end, 0)));
            start = end + 1;
        }
        Self {
            download_id,
            segments: Mutex::new(segs),
            total_downloaded: AtomicU64::new(0),
            active_workers: AtomicU64::new(0),
        }
    }

    /// Acquire either an unassigned incomplete segment OR dynamically split the largest
    /// remaining segment in half (ENG-04). Returns `None` when all work is claimed/done.
    fn acquire_or_split(&self) -> Option<Arc<LiveSegment>> {
        let mut list = self.segments.lock().unwrap_or_else(|e| e.into_inner());

        // 1. First pick any unassigned segment that still has remaining bytes.
        for seg in list.iter() {
            let mut b = seg.bounds.lock().unwrap_or_else(|e| e.into_inner());
            let total = if b.end >= seg.start {
                b.end - seg.start + 1
            } else {
                0
            };
            if !b.in_use && b.done < total {
                b.reserved = b.done;
                b.in_use = true;
                return Some(seg.clone());
            }
        }

        // 2. Dynamic segmentation: find the active segment with the largest remaining range.
        let mut best_idx: Option<usize> = None;
        let mut best_remaining: u64 = 0;

        for (i, seg) in list.iter().enumerate() {
            let rem = seg.remaining_unreserved();
            if rem >= 2 * MIN_SEGMENT_SIZE && rem > best_remaining {
                best_remaining = rem;
                best_idx = Some(i);
            }
        }

        let victim_idx = best_idx?;
        let victim = list[victim_idx].clone();
        let new_index = list.len() as u32;

        let new_seg = {
            let mut vb = victim.bounds.lock().unwrap_or_else(|e| e.into_inner());
            let current_pos = victim.start + vb.reserved;
            if vb.end <= current_pos {
                return None;
            }
            let rem = vb.end - current_pos + 1;
            if rem < 2 * MIN_SEGMENT_SIZE {
                return None;
            }
            let mid = current_pos + (rem / 2) - 1;
            let old_end = vb.end;
            vb.end = mid;

            let seg = Arc::new(LiveSegment::new(new_index, mid + 1, old_end, 0));
            {
                let mut nb = seg.bounds.lock().unwrap_or_else(|e| e.into_inner());
                nb.in_use = true;
            }
            seg
        };

        debug!(
            download_id = self.download_id,
            victim_idx,
            new_index = new_seg.index,
            start = new_seg.start,
            "Dynamically split largest remaining segment"
        );
        list.push(new_seg.clone());
        Some(new_seg)
    }

    pub fn snapshot_segments(&self) -> (Vec<Segment>, Vec<SegmentSnapshot>) {
        let list = self.segments.lock().unwrap_or_else(|e| e.into_inner());
        let mut db_segs = Vec::with_capacity(list.len());
        let mut ui_segs = Vec::with_capacity(list.len());
        for seg in list.iter() {
            let (s, active) = seg.snapshot(self.download_id);
            ui_segs.push(SegmentSnapshot {
                index: s.index,
                start: s.start,
                end: s.end,
                done: s.done,
                active,
            });
            db_segs.push(s);
        }
        (db_segs, ui_segs)
    }

    pub fn is_all_complete(&self) -> bool {
        let list = self.segments.lock().unwrap_or_else(|e| e.into_inner());
        list.iter().all(|seg| {
            let b = seg.bounds.lock().unwrap_or_else(|e| e.into_inner());
            let total = if b.end >= seg.start {
                b.end - seg.start + 1
            } else {
                0
            };
            b.done >= total
        })
    }

    pub fn total_downloaded(&self) -> u64 {
        self.total_downloaded.load(Ordering::Relaxed)
    }
}

pub fn compute_initial_segment_count(total_size: u64, requested_connections: u32) -> u32 {
    if total_size == 0 {
        return 1;
    }
    let max_by_size = (total_size / MIN_SEGMENT_SIZE).max(1) as u32;
    requested_connections.clamp(1, 32).min(max_by_size).max(1)
}

pub struct RunDownloadContext {
    pub db: Database,
    pub settings: AppSettings,
    pub global_limiter: Arc<RateLimiter>,
    pub queue_limiter: Arc<RateLimiter>,
    pub download_limiter: Arc<RateLimiter>,
    pub control_rx: watch::Receiver<ControlSignal>,
    pub progress_tx: broadcast::Sender<ProgressSnapshot>,
    pub extraction_cache: Arc<crate::extract::ExtractionCache>,
}

/// Execute a single download to completion, pause, cancel, or error.
pub async fn run_download(download_id: i64, ctx: RunDownloadContext) -> Result<Download> {
    let mut dl = ctx.db.get_download(download_id)?;
    let secrets = ctx.db.get_secrets(download_id)?;
    let client = build_http_client(&ctx.settings.proxy)?;

    // ENG-16: HLS/DASH streams are fetched chunk by chunk and merged instead of byte-range split.
    if dl.stream.is_some() {
        return crate::stream::run_stream_download(dl, secrets, &client, &ctx).await;
    }

    let target_url = dl.final_url.clone().unwrap_or_else(|| dl.url.clone());
    let existing_segments = ctx.db.get_segments(download_id)?;
    let is_resuming = !existing_segments.is_empty() && dl.part_path().exists();

    // Probe server (ENG-02, ENG-07)
    let probe = probe_url(&client, &target_url, dl.referrer.as_deref(), secrets.as_ref()).await?;

    if is_resuming {
        // ENG-07: verify ETag / Last-Modified / size haven't changed on the server
        if let (Some(old_etag), Some(new_etag)) = (&dl.etag, &probe.etag) {
            if old_etag != new_etag {
                return Err(LinuxDmError::FileChangedOnServer {
                    reason: format!("ETag changed from {old_etag} to {new_etag}"),
                });
            }
        }
        if let (Some(old_lm), Some(new_lm)) = (&dl.last_modified, &probe.last_modified) {
            if old_lm != new_lm {
                return Err(LinuxDmError::FileChangedOnServer {
                    reason: format!("Last-Modified changed from {old_lm} to {new_lm}"),
                });
            }
        }
        if let (Some(old_sz), Some(new_sz)) = (dl.size, probe.size) {
            if old_sz != new_sz {
                return Err(LinuxDmError::FileChangedOnServer {
                    reason: format!("Size changed from {old_sz} to {new_sz}"),
                });
            }
        }
    } else {
        // Fresh start: update metadata & resolve filename from Content-Disposition if needed
        if let Some(ref cd_name) = probe.suggested_filename {
            if dl.file_name.is_empty() || dl.file_name == "download" {
                let resolved = resolve_filename_conflict(
                    Path::new(&dl.save_dir),
                    cd_name,
                    ctx.settings.conflict_policy,
                )?;
                dl.file_name = resolved;
            }
        }
        dl.size = probe.size.or(dl.size);
        dl.resumable = probe.resumable;
        dl.etag = probe.etag.clone().or(dl.etag);
        dl.last_modified = probe.last_modified.clone().or(dl.last_modified);
        dl.mime = probe.mime.clone().or(dl.mime);
    }

    dl.final_url = Some(probe.final_url.clone());
    dl.status = DownloadStatus::Downloading;
    dl.error = None;

    // Validate destination path stays strictly within save_dir (NFR-S3)
    let save_dir_path = Path::new(&dl.save_dir);
    let dest_path = safe_destination_path(save_dir_path, &dl.file_name)?;
    let part_path = dl.part_path();

    // Check free disk space before allocating/downloading (ENG-17)
    if let Some(total_size) = dl.size {
        let already_allocated = if part_path.exists() {
            std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };
        let additional_needed = total_size.saturating_sub(already_allocated);
        if additional_needed > 0 {
            ensure_disk_space(save_dir_path, additional_needed)?;
        }
    }

    ctx.db.update_download(&dl)?;

    // Check pause/cancel before opening file
    check_control(&ctx.control_rx)?;

    // Open & preallocate `.part` file (ENG-05)
    let file = open_and_preallocate_part_file(&part_path, dl.size)?;

    // Handle 0-byte files cleanly
    if dl.size == Some(0) {
        if let (Some(algo), Some(expected)) = (dl.checksum_type, dl.checksum.as_deref()) {
            verify_file_checksum(&part_path, algo, expected).await?;
        }
        finalize_part_file(file, &part_path, &dest_path)?;
        dl.downloaded = 0;
        dl.status = DownloadStatus::Finished;
        dl.finished_at = Some(Utc::now());
        ctx.db.update_download(&dl)?;
        ctx.db.delete_secrets(download_id)?;
        return Ok(dl);
    }

    let file = Arc::new(file);

    // Choose segmented vs single-connection download (ENG-03, ENG-06)
    let run_result = if dl.resumable && dl.size.is_some() {
        let total_size = dl.size.unwrap();
        let coordinator = if is_resuming {
            Arc::new(SegmentCoordinator::from_existing(download_id, existing_segments))
        } else {
            let coord = Arc::new(SegmentCoordinator::initial(
                download_id,
                total_size,
                dl.connections,
            ));
            let (segs, _) = coord.snapshot_segments();
            ctx.db.save_segments(download_id, &segs, 0)?;
            coord
        };

        run_segmented(
            &dl,
            secrets.as_ref(),
            &client,
            file.clone(),
            coordinator,
            &ctx,
        )
        .await
    } else {
        // ENG-06: Single-connection fallback when server does not support Range
        run_single_stream(&dl, secrets.as_ref(), &client, file.clone(), &ctx).await
    };

    match run_result {
        Ok(final_bytes) => {
            // ENG-13 / NFR-R1: verify checksum before atomic rename
            if let (Some(algo), Some(expected)) = (dl.checksum_type, dl.checksum.as_deref()) {
                if !expected.trim().is_empty() {
                    verify_file_checksum(&part_path, algo, expected).await?;
                }
            }

            // Unwrap file Arc so we can sync & atomically rename
            let owned_file = match Arc::try_unwrap(file) {
                Ok(f) => f,
                Err(arc_f) => {
                    arc_f.sync_all()?;
                    drop(arc_f);
                    std::fs::File::open(&part_path)?
                }
            };
            finalize_part_file(owned_file, &part_path, &dest_path)?;

            dl.downloaded = final_bytes;
            if dl.size.is_none() {
                dl.size = Some(final_bytes);
            }
            dl.status = DownloadStatus::Finished;
            dl.error = None;
            dl.finished_at = Some(Utc::now());
            ctx.db.update_download(&dl)?;
            ctx.db.clear_segments(download_id)?;
            // NFR-S2: immediately purge cookies/headers/auth on finish
            ctx.db.delete_secrets(download_id)?;
            info!(download_id, file = %dl.file_name, bytes = final_bytes, "Download finished");
            Ok(dl)
        }
        Err(err) => Err(err),
    }
}

async fn run_segmented(
    dl: &Download,
    secrets: Option<&DownloadSecrets>,
    client: &Client,
    file: Arc<File>,
    coordinator: Arc<SegmentCoordinator>,
    ctx: &RunDownloadContext,
) -> Result<u64> {
    let total_size = dl.size.unwrap();
    let worker_count = dl.connections.clamp(1, 32).min(
        (total_size / MIN_SEGMENT_SIZE).max(1).min(32) as u32,
    );
    let url = dl.final_url.clone().unwrap_or_else(|| dl.url.clone());
    let referrer = dl.referrer.clone();
    let secrets_cloned = secrets.cloned();

    let stop_flag = Arc::new(AtomicBool::new(false));
    let first_error: Arc<Mutex<Option<LinuxDmError>>> = Arc::new(Mutex::new(None));

    // Spawn periodic checkpoint & progress reporter task (ENG-07, NFR-R2)
    let cp_coord = coordinator.clone();
    let cp_db = ctx.db.clone();
    let cp_stop = stop_flag.clone();
    let cp_tx = ctx.progress_tx.clone();
    let dl_id = dl.id;

    let reporter_handle = tokio::spawn(async move {
        let mut last_cp = Instant::now();
        let mut last_bytes = cp_coord.total_downloaded();
        let mut last_tick = Instant::now();
        let mut smooth_speed: f64 = 0.0;

        loop {
            tokio::time::sleep(PROGRESS_EMIT_INTERVAL).await;
            if cp_stop.load(Ordering::Relaxed) {
                break;
            }

            let now = Instant::now();
            let cur_bytes = cp_coord.total_downloaded();
            let dt = now.duration_since(last_tick).as_secs_f64().max(0.001);
            let inst_speed = cur_bytes.saturating_sub(last_bytes) as f64 / dt;
            smooth_speed = if smooth_speed == 0.0 {
                inst_speed
            } else {
                smooth_speed * 0.65 + inst_speed * 0.35
            };
            last_bytes = cur_bytes;
            last_tick = now;

            let speed_bps = smooth_speed as u64;
            let eta_secs = if speed_bps > 0 && total_size > cur_bytes {
                Some((total_size - cur_bytes) / speed_bps)
            } else {
                None
            };

            let (db_segs, ui_segs) = cp_coord.snapshot_segments();
            let active_conns = cp_coord.active_workers.load(Ordering::Relaxed) as u32;

            let _ = cp_tx.send(ProgressSnapshot {
                download_id: dl_id,
                downloaded: cur_bytes,
                total: Some(total_size),
                speed_bps,
                eta_secs,
                active_connections: active_conns,
                segments: ui_segs,
            });

            if now.duration_since(last_cp) >= CHECKPOINT_INTERVAL {
                if let Err(e) = cp_db.save_segments(dl_id, &db_segs, cur_bytes) {
                    warn!(download_id = dl_id, error = %e, "Failed periodic segment checkpoint");
                }
                last_cp = now;
            }
        }
    });

    // Spawn worker tasks
    let mut handles = Vec::with_capacity(worker_count as usize);
    for worker_id in 0..worker_count {
        let client = client.clone();
        let url = url.clone();
        let referrer = referrer.clone();
        let secrets = secrets_cloned.clone();
        let file = file.clone();
        let coordinator = coordinator.clone();
        let global_limiter = ctx.global_limiter.clone();
        let queue_limiter = ctx.queue_limiter.clone();
        let download_limiter = ctx.download_limiter.clone();
        let control_rx = ctx.control_rx.clone();
        let stop_flag = stop_flag.clone();
        let first_error = first_error.clone();
        let max_retries = ctx.settings.max_retries_per_segment;
        let max_backoff = ctx.settings.max_retry_backoff_secs;

        handles.push(tokio::spawn(async move {
            loop {
                if stop_flag.load(Ordering::Relaxed) {
                    break;
                }
                if let Err(sig_err) = check_control(&control_rx) {
                    record_error(&first_error, &stop_flag, sig_err);
                    break;
                }

                let Some(seg) = coordinator.acquire_or_split() else {
                    break;
                };

                coordinator.active_workers.fetch_add(1, Ordering::Relaxed);
                let res = download_segment_with_retries(
                    worker_id,
                    &client,
                    &url,
                    referrer.as_deref(),
                    secrets.as_ref(),
                    &file,
                    &coordinator,
                    &seg,
                    &global_limiter,
                    &queue_limiter,
                    &download_limiter,
                    &control_rx,
                    &stop_flag,
                    max_retries,
                    max_backoff,
                )
                .await;
                coordinator.active_workers.fetch_sub(1, Ordering::Relaxed);

                // Release segment lock
                {
                    let mut b = seg.bounds.lock().unwrap_or_else(|e| e.into_inner());
                    b.in_use = false;
                    b.reserved = b.done;
                }

                if let Err(e) = res {
                    record_error(&first_error, &stop_flag, e);
                    break;
                }
            }
        }));
    }

    for h in handles {
        let _ = h.await;
    }

    stop_flag.store(true, Ordering::Relaxed);
    let _ = reporter_handle.await;

    // Persist exact final segment state on pause/error/completion (ENG-07)
    let (final_segs, ui_segs) = coordinator.snapshot_segments();
    let total_done = coordinator.total_downloaded();
    let _ = ctx.db.save_segments(dl.id, &final_segs, total_done);
    let _ = ctx.progress_tx.send(ProgressSnapshot {
        download_id: dl.id,
        downloaded: total_done,
        total: Some(total_size),
        speed_bps: 0,
        eta_secs: None,
        active_connections: 0,
        segments: ui_segs,
    });

    if let Some(err) = first_error.lock().unwrap_or_else(|e| e.into_inner()).take() {
        return Err(err);
    }

    check_control(&ctx.control_rx)?;

    if !coordinator.is_all_complete() || total_done != total_size {
        return Err(LinuxDmError::Internal(format!(
            "Incomplete download after workers exited: {total_done}/{total_size} bytes"
        )));
    }

    Ok(total_done)
}

#[allow(clippy::too_many_arguments)]
async fn download_segment_with_retries(
    worker_id: u32,
    client: &Client,
    url: &str,
    referrer: Option<&str>,
    secrets: Option<&DownloadSecrets>,
    file: &File,
    coordinator: &SegmentCoordinator,
    seg: &LiveSegment,
    global_limiter: &RateLimiter,
    queue_limiter: &RateLimiter,
    download_limiter: &RateLimiter,
    control_rx: &watch::Receiver<ControlSignal>,
    stop_flag: &AtomicBool,
    max_retries: u32,
    max_backoff_secs: u64,
) -> Result<()> {
    let mut attempt: u32 = 0;

    loop {
        if stop_flag.load(Ordering::Relaxed) {
            return Ok(());
        }
        check_control(control_rx)?;

        let (req_start, req_end) = {
            let b = seg.bounds.lock().unwrap_or_else(|e| e.into_inner());
            let cur = seg.start + b.done;
            if cur > b.end {
                return Ok(());
            }
            (cur, b.end)
        };

        let range_header = format!("bytes={req_start}-{req_end}");
        let req = apply_request_context(client.get(url), referrer, secrets)
            .header(RANGE, range_header);

        let send_res = tokio::select! {
            r = req.send() => r,
            _ = wait_for_stop(control_rx.clone()) => {
                return Err(control_error(control_rx));
            }
        };

        match send_res {
            Ok(resp) => {
                let status = resp.status();
                if status == StatusCode::PARTIAL_CONTENT || (status == StatusCode::OK && req_start == 0) {
                    match stream_segment_body(
                        resp,
                        file,
                        coordinator,
                        seg,
                        global_limiter,
                        queue_limiter,
                        download_limiter,
                        control_rx,
                        stop_flag,
                    )
                    .await
                    {
                        Ok(progress_made) => {
                            // Verify if segment is now complete; if dynamic split shrunk end, we're done!
                            let done_now = {
                                let b = seg.bounds.lock().unwrap_or_else(|e| e.into_inner());
                                seg.start + b.done > b.end
                            };
                            if done_now || stop_flag.load(Ordering::Relaxed) {
                                return Ok(());
                            }
                            // Server closed connection early — retry with reset counter if progress was made
                            if progress_made {
                                attempt = 0;
                            } else {
                                attempt += 1;
                                if attempt > max_retries {
                                    return Err(LinuxDmError::Internal(
                                        "Server closed stream prematurely after max retries".into(),
                                    ));
                                }
                                let delay = backoff_duration(attempt, max_backoff_secs, None);
                                sleep_interruptible(delay, control_rx).await?;
                            }
                        }
                        Err(err) => {
                            if matches!(err, LinuxDmError::Paused | LinuxDmError::Cancelled)
                                || err.is_disk_full()
                            {
                                return Err(err);
                            }
                            attempt += 1;
                            if attempt > max_retries {
                                return Err(err);
                            }
                            let delay = backoff_duration(attempt, max_backoff_secs, None);
                            warn!(
                                worker_id,
                                seg = seg.index,
                                attempt,
                                delay_ms = delay.as_millis(),
                                error = %err,
                                "Segment stream failed; retrying"
                            );
                            sleep_interruptible(delay, control_rx).await?;
                        }
                    }
                } else if is_retryable_status(status) {
                    attempt += 1;
                    if attempt > max_retries {
                        return Err(LinuxDmError::HttpStatus {
                            status: status.as_u16(),
                            message: status.canonical_reason().unwrap_or("HTTP error").to_string(),
                        });
                    }
                    let retry_after = parse_retry_after(resp.headers().get(RETRY_AFTER));
                    let delay = backoff_duration(attempt, max_backoff_secs, retry_after);
                    warn!(
                        worker_id,
                        seg = seg.index,
                        status = status.as_u16(),
                        attempt,
                        delay_ms = delay.as_millis(),
                        "Retryable HTTP status; backing off"
                    );
                    sleep_interruptible(delay, control_rx).await?;
                } else {
                    // ENG-08: do NOT retry non-408/429 4xx errors
                    return Err(LinuxDmError::HttpStatus {
                        status: status.as_u16(),
                        message: status.canonical_reason().unwrap_or("HTTP error").to_string(),
                    });
                }
            }
            Err(net_err) => {
                attempt += 1;
                if attempt > max_retries {
                    return Err(LinuxDmError::Network(net_err));
                }
                let delay = backoff_duration(attempt, max_backoff_secs, None);
                warn!(
                    worker_id,
                    seg = seg.index,
                    attempt,
                    delay_ms = delay.as_millis(),
                    error = %net_err,
                    "Network error; retrying segment"
                );
                sleep_interruptible(delay, control_rx).await?;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn stream_segment_body(
    resp: reqwest::Response,
    file: &File,
    coordinator: &SegmentCoordinator,
    seg: &LiveSegment,
    global_limiter: &RateLimiter,
    queue_limiter: &RateLimiter,
    download_limiter: &RateLimiter,
    control_rx: &watch::Receiver<ControlSignal>,
    stop_flag: &AtomicBool,
) -> Result<bool> {
    let mut stream = resp.bytes_stream();
    let mut made_progress = false;
    let mut ctrl_wait = control_rx.clone();

    loop {
        if stop_flag.load(Ordering::Relaxed) {
            return Ok(made_progress);
        }
        check_control(control_rx)?;

        let next_chunk = tokio::select! {
            item = stream.next() => item,
            _ = wait_for_stop(ctrl_wait.clone()) => {
                return Err(control_error(control_rx));
            }
        };

        let Some(chunk_res) = next_chunk else {
            return Ok(made_progress);
        };

        let chunk = chunk_res?;
        if chunk.is_empty() {
            continue;
        }

        // Reserve exact slice within current dynamic segment bounds so dynamic split never overlaps
        let (write_offset, to_write, hit_bound) = {
            let mut b = seg.bounds.lock().unwrap_or_else(|e| e.into_inner());
            let offset = seg.start + b.done;
            if offset > b.end {
                return Ok(made_progress);
            }
            let max_rem = b.end - offset + 1;
            let take = (chunk.len() as u64).min(max_rem) as usize;
            b.reserved = b.done + take as u64;
            let hit = (take as u64) >= max_rem;
            (offset, take, hit)
        };

        // Apply smooth token-bucket rate limits (ENG-09)
        global_limiter.acquire(to_write).await;
        queue_limiter.acquire(to_write).await;
        download_limiter.acquire(to_write).await;

        // Positional write directly to `.part` file without seeking contention (ENG-05)
        write_all_at(&file, &chunk[..to_write], write_offset)
            .map_err(|e| {
                if is_disk_full_io(&e) {
                    LinuxDmError::DiskFull
                } else {
                    LinuxDmError::Io(e)
                }
            })?;

        {
            let mut b = seg.bounds.lock().unwrap_or_else(|e| e.into_inner());
            b.done += to_write as u64;
            b.reserved = b.done;
        }
        coordinator
            .total_downloaded
            .fetch_add(to_write as u64, Ordering::Relaxed);
        made_progress = true;

        if hit_bound {
            // Reached segment end (either natural end or dynamically shrunk end!)
            return Ok(made_progress);
        }

        // Refresh ctrl_wait view
        let _ = ctrl_wait.borrow_and_update();
    }
}

/// Single-connection fallback for servers that don't support `Range` requests (ENG-06).
async fn run_single_stream(
    dl: &Download,
    secrets: Option<&DownloadSecrets>,
    client: &Client,
    file: Arc<File>,
    ctx: &RunDownloadContext,
) -> Result<u64> {
    let url = dl.final_url.clone().unwrap_or_else(|| dl.url.clone());
    let mut attempt: u32 = 0;

    loop {
        check_control(&ctx.control_rx)?;

        let req = apply_request_context(client.get(&url), dl.referrer.as_deref(), secrets);
        let resp = tokio::select! {
            r = req.send() => r?,
            _ = wait_for_stop(ctx.control_rx.clone()) => return Err(control_error(&ctx.control_rx)),
        };

        let status = resp.status();
        if !status.is_success() {
            if is_retryable_status(status) && attempt < ctx.settings.max_retries_per_segment {
                attempt += 1;
                let ra = parse_retry_after(resp.headers().get(RETRY_AFTER));
                let delay = backoff_duration(attempt, ctx.settings.max_retry_backoff_secs, ra);
                sleep_interruptible(delay, &ctx.control_rx).await?;
                continue;
            }
            return Err(LinuxDmError::HttpStatus {
                status: status.as_u16(),
                message: status.canonical_reason().unwrap_or("HTTP error").to_string(),
            });
        }

        // Truncate part file to 0 since non-resumable download starts from offset 0
        file.set_len(0)?;

        let mut stream = resp.bytes_stream();
        let mut written: u64 = 0;
        let mut last_tick = Instant::now();
        let mut last_bytes: u64 = 0;
        let mut last_cp = Instant::now();
        let mut smooth_speed: f64 = 0.0;

        let stream_result: Result<()> = loop {
            check_control(&ctx.control_rx)?;
            let next_chunk = tokio::select! {
                item = stream.next() => item,
                _ = wait_for_stop(ctx.control_rx.clone()) => {
                    break Err(control_error(&ctx.control_rx));
                }
            };

            let Some(chunk_res) = next_chunk else {
                break Ok(());
            };
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => break Err(LinuxDmError::Network(e)),
            };
            if chunk.is_empty() {
                continue;
            }

            ctx.global_limiter.acquire(chunk.len()).await;
            ctx.queue_limiter.acquire(chunk.len()).await;
            ctx.download_limiter.acquire(chunk.len()).await;

            write_all_at(&file, &chunk, written).map_err(|e| {
                if is_disk_full_io(&e) {
                    LinuxDmError::DiskFull
                } else {
                    LinuxDmError::Io(e)
                }
            })?;
            written += chunk.len() as u64;

            let now = Instant::now();
            if now.duration_since(last_tick) >= PROGRESS_EMIT_INTERVAL {
                let dt = now.duration_since(last_tick).as_secs_f64().max(0.001);
                let inst = written.saturating_sub(last_bytes) as f64 / dt;
                smooth_speed = if smooth_speed == 0.0 {
                    inst
                } else {
                    smooth_speed * 0.65 + inst * 0.35
                };
                last_bytes = written;
                last_tick = now;

                let speed_bps = smooth_speed as u64;
                let eta_secs = dl.size.and_then(|tot| {
                    if speed_bps > 0 && tot > written {
                        Some((tot - written) / speed_bps)
                    } else {
                        None
                    }
                });

                let _ = ctx.progress_tx.send(ProgressSnapshot {
                    download_id: dl.id,
                    downloaded: written,
                    total: dl.size,
                    speed_bps,
                    eta_secs,
                    active_connections: 1,
                    segments: vec![SegmentSnapshot {
                        index: 0,
                        start: 0,
                        end: dl.size.map(|s| s.saturating_sub(1)).unwrap_or(written),
                        done: written,
                        active: true,
                    }],
                });
            }

            if now.duration_since(last_cp) >= CHECKPOINT_INTERVAL {
                let mut dl_copy = dl.clone();
                dl_copy.downloaded = written;
                let _ = ctx.db.update_download(&dl_copy);
                last_cp = now;
            }
        };

        match stream_result {
            Ok(()) => return Ok(written),
            Err(e) => {
                if matches!(e, LinuxDmError::Paused | LinuxDmError::Cancelled) || e.is_disk_full() {
                    return Err(e);
                }
                attempt += 1;
                if attempt > ctx.settings.max_retries_per_segment {
                    return Err(e);
                }
                let delay = backoff_duration(attempt, ctx.settings.max_retry_backoff_secs, None);
                sleep_interruptible(delay, &ctx.control_rx).await?;
            }
        }
    }
}

pub fn is_retryable_status(status: StatusCode) -> bool {
    status.is_server_error()
        || status == StatusCode::REQUEST_TIMEOUT
        || status == StatusCode::TOO_MANY_REQUESTS
}

pub fn parse_retry_after(val: Option<&reqwest::header::HeaderValue>) -> Option<Duration> {
    let s = val?.to_str().ok()?.trim();
    if let Ok(secs) = s.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }
    if let Ok(target_time) = httpdate::parse_http_date(s) {
        if let Ok(dur) = target_time.duration_since(std::time::SystemTime::now()) {
            return Some(dur);
        }
    }
    None
}

pub fn backoff_duration(attempt: u32, max_secs: u64, retry_after: Option<Duration>) -> Duration {
    if let Some(ra) = retry_after {
        return ra.min(Duration::from_secs(max_secs.max(1)));
    }
    // Exponential backoff: 0.5s, 1s, 2s, 4s, 8s... capped at max_secs
    let exp_ms = 500u64.saturating_mul(1u64.checked_shl(attempt.saturating_sub(1).min(16)).unwrap_or(u64::MAX));
    Duration::from_millis(exp_ms).min(Duration::from_secs(max_secs.max(1)))
}

pub(crate) fn check_control(rx: &watch::Receiver<ControlSignal>) -> Result<()> {
    match *rx.borrow() {
        ControlSignal::Run => Ok(()),
        ControlSignal::Pause => Err(LinuxDmError::Paused),
        ControlSignal::Cancel => Err(LinuxDmError::Cancelled),
    }
}

pub(crate) fn control_error(rx: &watch::Receiver<ControlSignal>) -> LinuxDmError {
    match *rx.borrow() {
        ControlSignal::Pause => LinuxDmError::Paused,
        ControlSignal::Cancel => LinuxDmError::Cancelled,
        ControlSignal::Run => LinuxDmError::Paused,
    }
}

pub(crate) async fn wait_for_stop(mut rx: watch::Receiver<ControlSignal>) {
    loop {
        if *rx.borrow() != ControlSignal::Run {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

pub(crate) async fn sleep_interruptible(dur: Duration, control_rx: &watch::Receiver<ControlSignal>) -> Result<()> {
    tokio::select! {
        _ = tokio::time::sleep(dur) => check_control(control_rx),
        _ = wait_for_stop(control_rx.clone()) => Err(control_error(control_rx)),
    }
}

fn record_error(slot: &Mutex<Option<LinuxDmError>>, stop_flag: &AtomicBool, err: LinuxDmError) {
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(err);
    }
    stop_flag.store(true, Ordering::Relaxed);
}
