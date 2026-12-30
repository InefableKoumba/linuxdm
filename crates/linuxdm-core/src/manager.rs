use crate::db::Database;
use crate::engine::{run_download, ControlSignal, RunDownloadContext};
use crate::error::{LinuxDmError, Result};
use crate::extract::ExtractionCache;
use crate::filename::{classify_file, filename_from_url, resolve_filename_conflict, sanitize_filename};
use crate::models::{
    AddDownloadRequest, AppSettings, BatchCapturePayload, Download, DownloadSecrets,
    DownloadStatus, EngineEvent, OnCompleteAction, ProbeResult, ProgressSnapshot, Queue,
    RefreshLinkRequest, ScheduleConfig, StreamInfo, StreamSpec,
};
use crate::probe::{build_http_client, probe_url};
use crate::stream::{detect_stream_kind, stream_file_name};
use crate::rate_limit::RateLimiter;
use chrono::{Datelike, Local, Timelike, Utc};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tracing::{error, info};

struct ActiveTask {
    control_tx: watch::Sender<ControlSignal>,
    limiter: Arc<RateLimiter>,
    queue_id: i64,
    last_speed: u64,
}

pub struct DownloadManager {
    rt_handle: tokio::runtime::Handle,
    db: Database,
    settings: Mutex<AppSettings>,
    global_limiter: Arc<RateLimiter>,
    queue_limiters: Mutex<HashMap<i64, Arc<RateLimiter>>>,
    active: Mutex<HashMap<i64, ActiveTask>>,
    /// Downloads paused automatically due to sleep or network loss so we can resume them on wake/reconnect
    auto_paused_ids: Mutex<HashSet<i64>>,
    events_tx: broadcast::Sender<EngineEvent>,
    progress_tx: broadcast::Sender<ProgressSnapshot>,
    /// Tracks scheduler trigger minute to avoid firing twice in the same minute
    last_schedule_tick: Mutex<HashMap<i64, String>>,
    /// In-memory cache + in-flight coalescer for yt-dlp page extractions
    extraction_cache: Arc<ExtractionCache>,
}

impl DownloadManager {
    pub fn new(db: Database) -> Result<Arc<Self>> {
        let settings = db.load_settings()?;
        let global_limiter = Arc::new(RateLimiter::new(settings.global_speed_limit));
        let (events_tx, _) = broadcast::channel(512);
        let (progress_tx, _) = broadcast::channel(512);

        // Recover any downloads that were mid-flight during a crash / kill -9 (NFR-R2)
        let recovered = db.recover_interrupted_downloads()?;
        if !recovered.is_empty() {
            info!(count = recovered.len(), "Recovered interrupted downloads to paused state");
        }

        let rt_handle = tokio::runtime::Handle::current();
        let mgr = Arc::new(Self {
            rt_handle,
            db,
            settings: Mutex::new(settings),
            global_limiter,
            queue_limiters: Mutex::new(HashMap::new()),
            active: Mutex::new(HashMap::new()),
            auto_paused_ids: Mutex::new(HashSet::new()),
            events_tx,
            progress_tx,
            last_schedule_tick: Mutex::new(HashMap::new()),
            extraction_cache: Arc::new(ExtractionCache::new()),
        });

        mgr.spawn_progress_forwarder();
        mgr.spawn_scheduler_loop();
        Ok(mgr)
    }

    pub fn db(&self) -> &Database {
        &self.db
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<EngineEvent> {
        self.events_tx.subscribe()
    }

    pub fn emit_event(&self, event: EngineEvent) {
        let _ = self.events_tx.send(event);
    }

    pub fn get_settings(&self) -> AppSettings {
        self.settings.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn update_settings(self: &Arc<Self>, new_settings: AppSettings) -> Result<()> {
        self.db.save_settings(&new_settings)?;
        self.global_limiter.set_limit(new_settings.global_speed_limit);
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = new_settings;
        self.schedule_queued();
        Ok(())
    }

    pub fn set_global_speed_limit(&self, limit_bps: Option<u64>) -> Result<()> {
        let mut s = self.get_settings();
        s.global_speed_limit = limit_bps;
        self.db.save_settings(&s)?;
        self.global_limiter.set_limit(limit_bps);
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = s;
        Ok(())
    }

    pub fn set_download_speed_limit(&self, download_id: i64, limit_bps: Option<u64>) -> Result<()> {
        let mut dl = self.db.get_download(download_id)?;
        dl.speed_limit = limit_bps;
        self.db.update_download(&dl)?;
        if let Some(task) = self.active.lock().unwrap_or_else(|e| e.into_inner()).get(&download_id) {
            task.limiter.set_limit(limit_bps);
        }
        self.emit_event(EngineEvent::DownloadUpdated { download: dl });
        Ok(())
    }

    pub fn list_downloads(&self) -> Result<Vec<Download>> {
        self.db.list_downloads()
    }

    pub fn get_download(&self, id: i64) -> Result<Download> {
        self.db.get_download(id)
    }

    pub fn get_segments(&self, id: i64) -> Result<Vec<crate::models::Segment>> {
        self.db.get_segments(id)
    }

    pub fn list_queues(&self) -> Result<Vec<Queue>> {
        self.db.list_queues()
    }

    pub fn create_queue(
        &self,
        name: &str,
        max_parallel: u32,
        speed_limit: Option<u64>,
        schedule: Option<ScheduleConfig>,
        on_complete: OnCompleteAction,
    ) -> Result<Queue> {
        let q = self
            .db
            .create_queue(name, max_parallel, speed_limit, schedule.as_ref(), on_complete)?;
        self.get_or_create_queue_limiter(q.id, q.speed_limit);
        Ok(q)
    }

    pub fn update_queue(self: &Arc<Self>, queue: Queue) -> Result<()> {
        self.db.update_queue(&queue)?;
        let limiter = self.get_or_create_queue_limiter(queue.id, queue.speed_limit);
        limiter.set_limit(queue.speed_limit);
        self.schedule_queued();
        Ok(())
    }

    pub fn delete_queue(&self, queue_id: i64) -> Result<()> {
        self.db.delete_queue(queue_id)?;
        self.queue_limiters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&queue_id);
        Ok(())
    }

    pub fn reorder_queue(&self, queue_id: i64, ordered_ids: &[i64]) -> Result<()> {
        self.db.reorder_queue(queue_id, ordered_ids)
    }

    pub async fn probe(&self, url: &str, referrer: Option<&str>, cookies: Option<&str>, user_agent: Option<&str>) -> Result<ProbeResult> {
        let settings = self.get_settings();
        let client = build_http_client(&settings.proxy)?;
        let sec = if cookies.is_some() || user_agent.is_some() {
            Some(DownloadSecrets {
                download_id: 0,
                cookies: cookies.map(String::from),
                user_agent: user_agent.map(String::from),
                headers: HashMap::new(),
                auth: None,
            })
        } else {
            None
        };
        probe_url(&client, url, referrer, sec.as_ref()).await
    }

    /// ENG-16: list the qualities of an HLS/DASH manifest, or of a web page through yt-dlp.
    pub async fn probe_stream(
        &self,
        url: &str,
        referrer: Option<&str>,
        cookies: Option<&str>,
        user_agent: Option<&str>,
        headers: HashMap<String, String>,
    ) -> Result<StreamInfo> {
        self.probe_stream_with_hint(url, None, referrer, cookies, user_agent, headers)
            .await
    }

    pub async fn probe_stream_with_hint(
        &self,
        url: &str,
        kind_hint: Option<crate::models::StreamKind>,
        referrer: Option<&str>,
        cookies: Option<&str>,
        user_agent: Option<&str>,
        headers: HashMap<String, String>,
    ) -> Result<StreamInfo> {
        let settings = self.get_settings();
        let client = build_http_client(&settings.proxy)?;
        let sec = DownloadSecrets {
            download_id: 0,
            cookies: cookies.map(String::from),
            user_agent: user_agent.map(String::from),
            headers,
            auth: None,
        };
        crate::extract::probe_media_cached(
            &client,
            &settings,
            url,
            kind_hint,
            referrer,
            Some(&sec),
            Some(&self.extraction_cache),
        )
        .await
    }

    /// Start warming yt-dlp extraction for a web page in the background (coalesced & cached).
    pub fn warm_page_extraction(
        &self,
        url: &str,
        cookies: Option<&str>,
        user_agent: Option<&str>,
        headers: HashMap<String, String>,
    ) {
        if detect_stream_kind(url, None).is_some() {
            return;
        }
        let settings = self.get_settings();
        let sec = DownloadSecrets {
            download_id: 0,
            cookies: cookies.map(String::from),
            user_agent: user_agent.map(String::from),
            headers,
            auth: None,
        };
        self.extraction_cache
            .warm_in_background(settings, url.to_string(), Some(sec));
    }

    /// Clear cached page extractions (e.g. for tests or manual refresh).
    pub fn clear_extraction_cache(&self) {
        self.extraction_cache.clear();
    }

    /// Inspect `yt-dlp`, JS runtime, and `ffmpeg` availability for web-page video extraction.
    pub async fn ytdlp_status(&self) -> crate::extract::YtdlpStatus {
        crate::extract::ytdlp_status().await
    }

    /// Download (or update) LinuxDM's managed `yt-dlp` binary using current proxy settings.
    pub async fn install_or_update_ytdlp(&self) -> Result<crate::extract::YtdlpStatus> {
        let settings = self.get_settings();
        let status = crate::extract::install_or_update_ytdlp(&settings).await?;
        self.extraction_cache.clear();
        Ok(status)
    }

    /// Add a new download to the database and optionally start/queue it.
    pub fn add_download(self: &Arc<Self>, req: AddDownloadRequest) -> Result<Download> {
        let settings = self.get_settings();
        let raw_url = req.url.trim();
        let parsed = url::Url::parse(raw_url)
            .map_err(|e| LinuxDmError::InvalidUrl(format!("{raw_url}: {e}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(LinuxDmError::InvalidUrl(format!(
                "Only http:// and https:// URLs are supported (got {})",
                parsed.scheme()
            )));
        }

        // ENG-16: stream manifests, given explicitly or recognised from the URL / MIME type
        let stream = req.stream.clone().or_else(|| {
            detect_stream_kind(req.final_url.as_deref().unwrap_or(raw_url), req.mime.as_deref())
                .map(|kind| StreamSpec { kind, video_id: None, audio_id: None, label: None })
        });

        let initial_name = match &stream {
            Some(spec) => stream_file_name(
                req.file_name.as_deref(),
                req.page_title.as_deref(),
                req.final_url.as_deref().unwrap_or(raw_url),
                spec,
            ),
            None => req
                .file_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(sanitize_filename)
                .unwrap_or_else(|| filename_from_url(req.final_url.as_deref().unwrap_or(raw_url))),
        };

        let (detected_cat, detected_dir) = classify_file(&initial_name, &settings);
        let category = req.category.unwrap_or(detected_cat);
        let save_dir = req
            .save_dir
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(String::from)
            .unwrap_or(detected_dir);

        let save_dir_path = Path::new(&save_dir);
        std::fs::create_dir_all(save_dir_path)?;
        let resolved_name =
            resolve_filename_conflict(save_dir_path, &initial_name, settings.conflict_policy)?;

        let queue_id = req.queue_id.unwrap_or(1);
        let connections = req
            .connections
            .unwrap_or(settings.default_connections)
            .clamp(1, 32);

        let initial_status = if req.start_now {
            DownloadStatus::Queued
        } else {
            DownloadStatus::Paused
        };

        let mut dl = Download {
            id: 0,
            url: raw_url.to_string(),
            final_url: req.final_url.clone(),
            referrer: req.referrer.clone(),
            page_url: req.page_url.clone(),
            page_title: req.page_title.clone(),
            file_name: resolved_name,
            save_dir,
            mime: if stream.is_some() { None } else { req.mime.clone() },
            size: if stream.is_some() { None } else { req.file_size },
            downloaded: 0,
            status: initial_status,
            resumable: true,
            etag: None,
            last_modified: None,
            connections,
            speed_limit: req.speed_limit,
            queue_id,
            queue_position: 0,
            category,
            checksum_type: req.checksum_type,
            checksum: req.checksum.clone(),
            error: None,
            created_at: Utc::now(),
            finished_at: None,
            stream,
        };

        let has_secrets = req.cookies.is_some()
            || req.user_agent.is_some()
            || !req.headers.is_empty()
            || req.auth.is_some();

        let secrets = if has_secrets {
            Some(DownloadSecrets {
                download_id: 0,
                cookies: req.cookies,
                user_agent: req.user_agent,
                headers: req.headers,
                auth: req.auth,
            })
        } else {
            None
        };

        let id = self.db.insert_download(&dl, secrets.as_ref())?;
        dl = self.db.get_download(id)?;
        self.emit_event(EngineEvent::DownloadAdded {
            download: dl.clone(),
        });

        if req.start_now {
            self.schedule_queued();
        }
        Ok(dl)
    }

    pub fn handle_browser_download(self: &Arc<Self>, req: AddDownloadRequest, has_ui: bool) -> Result<Option<Download>> {
        let settings = self.get_settings();
        if req.silent || settings.silent_capture || !has_ui {
            let dl = self.add_download(req)?;
            Ok(Some(dl))
        } else {
            self.emit_event(EngineEvent::PromptNewDownload { request: req });
            Ok(None)
        }
    }

    pub fn handle_browser_batch(self: &Arc<Self>, payload: BatchCapturePayload, has_ui: bool) -> Result<usize> {
        if has_ui {
            let count = payload.items.len();
            self.emit_event(EngineEvent::PromptBatchPicker { payload });
            Ok(count)
        } else {
            let mut added = 0usize;
            for item in payload.items {
                let cookies = url::Url::parse(&item.url)
                    .ok()
                    .map(|u| u.origin().ascii_serialization())
                    .and_then(|o| payload.cookies_by_origin.get(&o).cloned());
                let req = AddDownloadRequest {
                    url: item.url,
                    referrer: payload.page_url.clone(),
                    page_url: payload.page_url.clone(),
                    file_name: item.filename,
                    cookies,
                    user_agent: payload.user_agent.clone(),
                    start_now: true,
                    silent: true,
                    ..Default::default()
                };
                if self.add_download(req).is_ok() {
                    added += 1;
                }
            }
            Ok(added)
        }
    }

    pub fn pause_download(self: &Arc<Self>, download_id: i64) -> Result<()> {
        if let Some(task) = self.active.lock().unwrap_or_else(|e| e.into_inner()).get(&download_id) {
            let _ = task.control_tx.send(ControlSignal::Pause);
            return Ok(());
        }
        let dl = self.db.get_download(download_id)?;
        if matches!(dl.status, DownloadStatus::Queued | DownloadStatus::Downloading) {
            self.db.update_download_status(download_id, DownloadStatus::Paused, None)?;
            let updated = self.db.get_download(download_id)?;
            self.emit_event(EngineEvent::DownloadUpdated { download: updated });
        }
        Ok(())
    }

    pub fn resume_download(self: &Arc<Self>, download_id: i64) -> Result<()> {
        let dl = self.db.get_download(download_id)?;
        if dl.status == DownloadStatus::Finished {
            return Ok(());
        }
        if self.active.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&download_id) {
            return Ok(());
        }
        self.db.update_download_status(download_id, DownloadStatus::Queued, None)?;
        let updated = self.db.get_download(download_id)?;
        self.emit_event(EngineEvent::DownloadUpdated { download: updated });
        self.schedule_queued();
        Ok(())
    }

    pub fn restart_download(self: &Arc<Self>, download_id: i64) -> Result<()> {
        let _ = self.pause_download(download_id);
        let mut dl = self.db.get_download(download_id)?;
        let part_path = dl.part_path();
        if part_path.exists() {
            let _ = std::fs::remove_file(&part_path);
        }
        if dl.stream.is_some() {
            let _ = std::fs::remove_dir_all(dl.stream_work_dir());
        }
        self.db.clear_segments(download_id)?;
        dl.downloaded = 0;
        dl.etag = None;
        dl.last_modified = None;
        dl.error = None;
        dl.finished_at = None;
        dl.status = DownloadStatus::Queued;
        self.db.update_download(&dl)?;
        self.emit_event(EngineEvent::DownloadUpdated { download: dl });
        self.schedule_queued();
        Ok(())
    }

    /// UC7 / ENG-14: Refresh expired download URL while preserving existing `.part` and segments.
    pub async fn refresh_address(self: &Arc<Self>, req: RefreshLinkRequest) -> Result<Download> {
        let _ = self.pause_download(req.download_id);
        let mut dl = self.db.get_download(req.download_id)?;
        if dl.status == DownloadStatus::Finished {
            return Err(LinuxDmError::InvalidState(
                "Cannot refresh address of an already finished download".into(),
            ));
        }

        let mut secrets = self
            .db
            .get_secrets(req.download_id)?
            .unwrap_or(DownloadSecrets {
                download_id: req.download_id,
                ..Default::default()
            });
        if req.cookies.is_some() {
            secrets.cookies = req.cookies;
        }
        if req.user_agent.is_some() {
            secrets.user_agent = req.user_agent;
        }
        for (k, v) in req.headers {
            secrets.headers.insert(k, v);
        }
        self.db.save_secrets(&secrets)?;

        // Stream chunks are re-resolved from the new manifest on resume; no byte-level check applies.
        if dl.stream.is_some() {
            dl.url = req.new_url;
            dl.final_url = None;
            if req.referrer.is_some() {
                dl.referrer = req.referrer;
            }
            dl.error = None;
            dl.status = DownloadStatus::Queued;
            self.db.update_download(&dl)?;
            self.emit_event(EngineEvent::DownloadUpdated { download: dl.clone() });
            self.schedule_queued();
            return Ok(dl);
        }

        // Probe the new URL to confirm it matches existing partial file's size/ETag
        let settings = self.get_settings();
        let client = build_http_client(&settings.proxy)?;
        let new_ref = req.referrer.as_deref().or(dl.referrer.as_deref());
        let probe = probe_url(&client, &req.new_url, new_ref, Some(&secrets)).await?;

        if let (Some(old_sz), Some(new_sz)) = (dl.size, probe.size) {
            if old_sz != new_sz {
                return Err(LinuxDmError::FileChangedOnServer {
                    reason: format!(
                        "Refreshed link size ({new_sz}) does not match partial file size ({old_sz})"
                    ),
                });
            }
        }
        if let (Some(old_etag), Some(new_etag)) = (&dl.etag, &probe.etag) {
            if old_etag != new_etag {
                return Err(LinuxDmError::FileChangedOnServer {
                    reason: format!(
                        "Refreshed link ETag ({new_etag}) does not match partial file ETag ({old_etag})"
                    ),
                });
            }
        }

        dl.url = req.new_url;
        dl.final_url = Some(probe.final_url);
        if req.referrer.is_some() {
            dl.referrer = req.referrer;
        }
        dl.error = None;
        dl.status = DownloadStatus::Queued;
        self.db.update_download(&dl)?;
        self.emit_event(EngineEvent::DownloadUpdated {
            download: dl.clone(),
        });
        self.schedule_queued();
        Ok(dl)
    }

    pub fn delete_download(self: &Arc<Self>, download_id: i64, delete_file: bool) -> Result<()> {
        if let Some(task) = self.active.lock().unwrap_or_else(|e| e.into_inner()).get(&download_id) {
            let _ = task.control_tx.send(ControlSignal::Cancel);
        }
        if let Ok(dl) = self.db.get_download(download_id) {
            let part_path = dl.part_path();
            if part_path.exists() {
                let _ = std::fs::remove_file(&part_path);
            }
            if dl.stream.is_some() {
                let _ = std::fs::remove_dir_all(dl.stream_work_dir());
            }
            if delete_file {
                let dest = dl.destination_path();
                if dest.exists() {
                    let _ = std::fs::remove_file(&dest);
                }
            }
        }
        self.db.delete_download(download_id)?;
        self.emit_event(EngineEvent::DownloadDeleted { download_id });
        self.schedule_queued();
        Ok(())
    }

    pub fn pause_all(self: &Arc<Self>) -> Result<()> {
        let downloads = self.db.list_downloads()?;
        for dl in downloads {
            if matches!(dl.status, DownloadStatus::Downloading | DownloadStatus::Queued) {
                let _ = self.pause_download(dl.id);
            }
        }
        Ok(())
    }

    pub fn resume_all(self: &Arc<Self>) -> Result<()> {
        let downloads = self.db.list_downloads()?;
        for dl in downloads {
            if dl.status == DownloadStatus::Paused {
                let _ = self.resume_download(dl.id);
            }
        }
        Ok(())
    }

    pub fn start_queue(self: &Arc<Self>, queue_id: i64) -> Result<()> {
        let downloads = self.db.list_downloads()?;
        for dl in downloads {
            if dl.queue_id == queue_id && dl.status == DownloadStatus::Paused {
                self.db.update_download_status(dl.id, DownloadStatus::Queued, None)?;
            }
        }
        self.schedule_queued();
        Ok(())
    }

    pub fn stop_queue(self: &Arc<Self>, queue_id: i64) -> Result<()> {
        let downloads = self.db.list_downloads()?;
        for dl in downloads {
            if dl.queue_id == queue_id
                && matches!(dl.status, DownloadStatus::Downloading | DownloadStatus::Queued)
            {
                let _ = self.pause_download(dl.id);
            }
        }
        Ok(())
    }

    /// ENG-18: Called when system suspends or network drops.
    pub fn handle_network_or_sleep_pause(self: &Arc<Self>, reason: &str) {
        let active_ids: Vec<i64> = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .copied()
            .collect();
        if active_ids.is_empty() {
            return;
        }
        info!(reason, count = active_ids.len(), "Auto-pausing active downloads");
        {
            let mut auto = self.auto_paused_ids.lock().unwrap_or_else(|e| e.into_inner());
            for id in &active_ids {
                auto.insert(*id);
            }
        }
        for id in active_ids {
            let _ = self.pause_download(id);
        }
    }

    /// ENG-18: Called when system wakes up or network reconnects.
    pub fn handle_network_or_sleep_resume(self: &Arc<Self>, reason: &str) {
        let ids: Vec<i64> = {
            let mut auto = self.auto_paused_ids.lock().unwrap_or_else(|e| e.into_inner());
            auto.drain().collect()
        };
        if ids.is_empty() {
            return;
        }
        info!(reason, count = ids.len(), "Auto-resuming previously paused downloads");
        for id in ids {
            let _ = self.resume_download(id);
        }
    }

    pub fn active_count(&self) -> usize {
        self.active.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn total_speed_bps(&self) -> u64 {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|t| t.last_speed)
            .sum()
    }

    // ---------- Internal Queue Scheduler ----------

    pub fn schedule_queued(self: &Arc<Self>) {
        let Ok(queues) = self.db.list_queues() else {
            return;
        };
        let Ok(downloads) = self.db.list_downloads() else {
            return;
        };
        let settings = self.get_settings();
        let global_max = settings.max_simultaneous_downloads.max(1) as usize;

        for queue in queues {
            let active_total = self.active.lock().unwrap_or_else(|e| e.into_inner()).len();
            if active_total >= global_max {
                break;
            }

            let active_in_queue = self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .filter(|t| t.queue_id == queue.id)
                .count();

            let slots = (queue.max_parallel as usize)
                .saturating_sub(active_in_queue)
                .min(global_max.saturating_sub(active_total));

            if slots == 0 {
                continue;
            }

            let queued_for_q: Vec<Download> = downloads
                .iter()
                .filter(|d| d.queue_id == queue.id && d.status == DownloadStatus::Queued)
                .take(slots)
                .cloned()
                .collect();

            for dl in queued_for_q {
                self.spawn_download_task(dl, &queue);
            }
        }
    }

    fn spawn_download_task(self: &Arc<Self>, dl: Download, queue: &Queue) {
        let dl_id = dl.id;
        let queue_id = queue.id;
        let queue_limiter = self.get_or_create_queue_limiter(queue_id, queue.speed_limit);
        let download_limiter = Arc::new(RateLimiter::new(dl.speed_limit));
        let (control_tx, control_rx) = watch::channel(ControlSignal::Run);

        {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if active.contains_key(&dl_id) {
                return;
            }
            active.insert(
                dl_id,
                ActiveTask {
                    control_tx,
                    limiter: download_limiter.clone(),
                    queue_id,
                    last_speed: 0,
                },
            );
        }

        let mgr = self.clone();
        let ctx = RunDownloadContext {
            db: self.db.clone(),
            settings: self.get_settings(),
            global_limiter: self.global_limiter.clone(),
            queue_limiter,
            download_limiter,
            control_rx,
            progress_tx: self.progress_tx.clone(),
            extraction_cache: self.extraction_cache.clone(),
        };

        self.rt_handle.spawn(async move {
            let outcome = run_download(dl_id, ctx).await;

            // Remove from active map
            {
                let mut active = mgr.active.lock().unwrap_or_else(|e| e.into_inner());
                active.remove(&dl_id);
            }

            match outcome {
                Ok(finished_dl) => {
                    mgr.emit_event(EngineEvent::DownloadFinished {
                        download: finished_dl,
                    });
                    mgr.check_queue_completion(queue_id);
                }
                Err(LinuxDmError::Paused) => {
                    let _ = mgr.db.update_download_status(dl_id, DownloadStatus::Paused, None);
                    if let Ok(updated) = mgr.db.get_download(dl_id) {
                        mgr.emit_event(EngineEvent::DownloadUpdated { download: updated });
                    }
                }
                Err(LinuxDmError::Cancelled) => {
                    // Deletion handler already cleans up DB & files
                }
                Err(err) => {
                    let msg = err.to_string();
                    error!(download_id = dl_id, error = %msg, "Download failed");
                    let _ = mgr
                        .db
                        .update_download_status(dl_id, DownloadStatus::Error, Some(&msg));
                    if let Ok(updated) = mgr.db.get_download(dl_id) {
                        mgr.emit_event(EngineEvent::DownloadError {
                            download: updated,
                            message: msg,
                        });
                    }
                }
            }

            mgr.emit_total_speed();
            mgr.schedule_queued();
        });
    }

    fn check_queue_completion(&self, queue_id: i64) {
        let Ok(queue) = self.db.get_queue(queue_id) else {
            return;
        };
        if queue.on_complete == OnCompleteAction::None {
            return;
        }
        let Ok(downloads) = self.db.list_downloads() else {
            return;
        };
        let remaining = downloads.iter().any(|d| {
            d.queue_id == queue_id
                && matches!(d.status, DownloadStatus::Queued | DownloadStatus::Downloading)
        });
        if !remaining {
            self.emit_event(EngineEvent::QueueActionCountdown {
                queue_id: queue.id,
                queue_name: queue.name,
                action: queue.on_complete,
                seconds: 60,
            });
        }
    }

    fn get_or_create_queue_limiter(&self, queue_id: i64, limit: Option<u64>) -> Arc<RateLimiter> {
        let mut map = self.queue_limiters.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(queue_id)
            .or_insert_with(|| Arc::new(RateLimiter::new(limit)))
            .clone()
    }

    fn emit_total_speed(&self) {
        let (speed_bps, active_count) = {
            let active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            let total: u64 = active.values().map(|t| t.last_speed).sum();
            (total, active.len())
        };
        self.emit_event(EngineEvent::TotalSpeed {
            speed_bps,
            active_count,
        });
    }

    fn spawn_progress_forwarder(self: &Arc<Self>) {
        let mgr = self.clone();
        let mut rx = self.progress_tx.subscribe();
        self.rt_handle.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(snap) => {
                        {
                            let mut active = mgr.active.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(task) = active.get_mut(&snap.download_id) {
                                task.last_speed = snap.speed_bps;
                            }
                        }
                        mgr.emit_event(EngineEvent::DownloadProgress { progress: snap });
                        mgr.emit_total_speed();
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    /// Q-03: Periodic scheduler loop checking queue start/stop times every 15 seconds.
    fn spawn_scheduler_loop(self: &Arc<Self>) {
        let mgr = self.clone();
        self.rt_handle.spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(15));
            loop {
                interval.tick().await;
                mgr.evaluate_schedules();
            }
        });
    }

    pub fn evaluate_schedules(self: &Arc<Self>) {
        let Ok(queues) = self.db.list_queues() else {
            return;
        };
        let now = Local::now();
        let cur_hm = format!("{:02}:{:02}", now.hour(), now.minute());
        // chrono weekday: Mon=0 .. Sun=6
        let cur_day = now.weekday().num_days_from_monday() as u8;
        let minute_key = format!("{}-{cur_hm}", now.format("%Y-%m-%d"));

        for mut q in queues {
            let Some(ref sched) = q.schedule else {
                continue;
            };
            if !sched.enabled {
                continue;
            }
            if !sched.days_of_week.is_empty() && !sched.days_of_week.contains(&cur_day) {
                continue;
            }

            let already_fired = {
                let map = self
                    .last_schedule_tick
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                map.get(&q.id).map(|k| k == &minute_key).unwrap_or(false)
            };
            if already_fired {
                continue;
            }

            let mut triggered = false;
            if sched.start_time.as_deref() == Some(cur_hm.as_str()) {
                info!(queue_id = q.id, queue = %q.name, "Scheduled queue START triggered");
                let _ = self.start_queue(q.id);
                triggered = true;
            } else if sched.stop_time.as_deref() == Some(cur_hm.as_str()) {
                info!(queue_id = q.id, queue = %q.name, "Scheduled queue STOP triggered");
                let _ = self.stop_queue(q.id);
                triggered = true;
            }

            if triggered {
                self.last_schedule_tick
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(q.id, minute_key.clone());

                if sched.one_off {
                    if let Some(ref mut s) = q.schedule {
                        s.enabled = false;
                    }
                    let _ = self.db.update_queue(&q);
                }
            }
        }
    }
}
