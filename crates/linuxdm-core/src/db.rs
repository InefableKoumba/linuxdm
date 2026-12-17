use crate::error::{LinuxDmError, Result};
use crate::models::{
    AppSettings, Category, ChecksumType, Download, DownloadSecrets, DownloadStatus, ExportBundle,
    OnCompleteAction, Queue, ScheduleConfig, Segment,
};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Default SQLite database path: `~/.local/share/linuxdm/linuxdm.db` (or `%LOCALAPPDATA%\linuxdm\linuxdm.db` on Windows).
pub fn default_db_path() -> PathBuf {
    dirs::data_local_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/share")))
        .unwrap_or_else(std::env::temp_dir)
        .join("linuxdm")
        .join("linuxdm.db")
}

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        // NFR-R3: transactional SQLite WAL mode
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;

            CREATE TABLE IF NOT EXISTS queues (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                max_parallel INTEGER NOT NULL DEFAULT 3,
                speed_limit INTEGER,
                schedule_json TEXT,
                on_complete TEXT NOT NULL DEFAULT 'none'
            );

            CREATE TABLE IF NOT EXISTS downloads (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL,
                final_url TEXT,
                referrer TEXT,
                page_url TEXT,
                page_title TEXT,
                file_name TEXT NOT NULL,
                save_dir TEXT NOT NULL,
                mime TEXT,
                size INTEGER,
                downloaded INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'queued',
                resumable INTEGER NOT NULL DEFAULT 0,
                etag TEXT,
                last_modified TEXT,
                connections INTEGER NOT NULL DEFAULT 8,
                speed_limit INTEGER,
                queue_id INTEGER NOT NULL DEFAULT 1 REFERENCES queues(id) ON DELETE RESTRICT,
                queue_position INTEGER NOT NULL DEFAULT 0,
                category TEXT NOT NULL DEFAULT 'other',
                checksum_type TEXT,
                checksum TEXT,
                error TEXT,
                created_at TEXT NOT NULL,
                finished_at TEXT
            );

            CREATE TABLE IF NOT EXISTS segments (
                download_id INTEGER NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
                idx INTEGER NOT NULL,
                start_byte INTEGER NOT NULL,
                end_byte INTEGER NOT NULL,
                done_byte INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (download_id, idx)
            );

            CREATE TABLE IF NOT EXISTS download_secrets (
                download_id INTEGER PRIMARY KEY REFERENCES downloads(id) ON DELETE CASCADE,
                cookies TEXT,
                user_agent TEXT,
                headers_json TEXT NOT NULL DEFAULT '{}',
                auth_json TEXT
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_downloads_status ON downloads(status);
            CREATE INDEX IF NOT EXISTS idx_downloads_queue ON downloads(queue_id, queue_position);
            CREATE INDEX IF NOT EXISTS idx_downloads_category ON downloads(category);
            ",
        )?;

        // Migration: stream downloads (ENG-16) keep their rendition selection here.
        let has_stream_col: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('downloads') WHERE name = 'stream_json'")?
            .exists([])?;
        if !has_stream_col {
            conn.execute("ALTER TABLE downloads ADD COLUMN stream_json TEXT", [])?;
        }

        // Ensure default "Main" queue (id = 1) exists
        conn.execute(
            "INSERT OR IGNORE INTO queues (id, name, max_parallel, speed_limit, schedule_json, on_complete)
             VALUES (1, 'Main', 3, NULL, NULL, 'none')",
            [],
        )?;

        Ok(())
    }

    // ---------- Settings ----------

    pub fn load_settings(&self) -> Result<AppSettings> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'app_settings'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(json) => Ok(serde_json::from_str(&json).unwrap_or_default()),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let json = serde_json::to_string(settings)?;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('app_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )?;
        // Also keep Main queue max_parallel synced if user updates global simultaneous limit
        conn.execute(
            "UPDATE queues SET max_parallel = ?1 WHERE id = 1",
            params![settings.max_simultaneous_downloads],
        )?;
        Ok(())
    }

    // ---------- Queues ----------

    pub fn list_queues(&self) -> Result<Vec<Queue>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT id, name, max_parallel, speed_limit, schedule_json, on_complete
             FROM queues ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let sched_raw: Option<String> = row.get(4)?;
            let schedule = sched_raw.and_then(|s| serde_json::from_str::<ScheduleConfig>(&s).ok());
            let on_complete_raw: String = row.get(5)?;
            Ok(Queue {
                id: row.get(0)?,
                name: row.get(1)?,
                max_parallel: row.get::<_, i64>(2)?.max(1) as u32,
                speed_limit: row.get::<_, Option<i64>>(3)?.map(|v| v.max(0) as u64),
                schedule,
                on_complete: OnCompleteAction::parse(&on_complete_raw),
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_queue(&self, id: i64) -> Result<Queue> {
        self.list_queues()?
            .into_iter()
            .find(|q| q.id == id)
            .ok_or(LinuxDmError::QueueNotFound(id))
    }

    pub fn create_queue(
        &self,
        name: &str,
        max_parallel: u32,
        speed_limit: Option<u64>,
        schedule: Option<&ScheduleConfig>,
        on_complete: OnCompleteAction,
    ) -> Result<Queue> {
        let sched_json = schedule.map(serde_json::to_string).transpose()?;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO queues (name, max_parallel, speed_limit, schedule_json, on_complete)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                name,
                max_parallel.max(1) as i64,
                speed_limit.map(|v| v as i64),
                sched_json,
                on_complete.as_str(),
            ],
        )?;
        let id = conn.last_insert_rowid();
        drop(conn);
        self.get_queue(id)
    }

    pub fn update_queue(&self, queue: &Queue) -> Result<()> {
        let sched_json = queue.schedule.as_ref().map(serde_json::to_string).transpose()?;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let affected = conn.execute(
            "UPDATE queues SET name = ?1, max_parallel = ?2, speed_limit = ?3, schedule_json = ?4, on_complete = ?5
             WHERE id = ?6",
            params![
                queue.name,
                queue.max_parallel.max(1) as i64,
                queue.speed_limit.map(|v| v as i64),
                sched_json,
                queue.on_complete.as_str(),
                queue.id,
            ],
        )?;
        if affected == 0 {
            return Err(LinuxDmError::QueueNotFound(queue.id));
        }
        Ok(())
    }

    pub fn delete_queue(&self, queue_id: i64) -> Result<()> {
        if queue_id == 1 {
            return Err(LinuxDmError::InvalidState(
                "Cannot delete default Main queue".into(),
            ));
        }
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE downloads SET queue_id = 1 WHERE queue_id = ?1",
            params![queue_id],
        )?;
        let affected = tx.execute("DELETE FROM queues WHERE id = ?1", params![queue_id])?;
        tx.commit()?;
        if affected == 0 {
            return Err(LinuxDmError::QueueNotFound(queue_id));
        }
        Ok(())
    }

    // ---------- Downloads ----------

    pub fn insert_download(&self, dl: &Download, secrets: Option<&DownloadSecrets>) -> Result<i64> {
        let stream_json = dl.stream.as_ref().map(serde_json::to_string).transpose()?;
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;

        let next_pos: i64 = tx.query_row(
            "SELECT COALESCE(MAX(queue_position), 0) + 1 FROM downloads WHERE queue_id = ?1",
            params![dl.queue_id],
            |row| row.get(0),
        )?;

        tx.execute(
            "INSERT INTO downloads (
                url, final_url, referrer, page_url, page_title, file_name, save_dir, mime,
                size, downloaded, status, resumable, etag, last_modified, connections,
                speed_limit, queue_id, queue_position, category, checksum_type, checksum,
                error, created_at, finished_at, stream_json
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                ?16, ?17, ?18, ?19, ?20, ?21,
                ?22, ?23, ?24, ?25
            )",
            params![
                dl.url,
                dl.final_url,
                dl.referrer,
                dl.page_url,
                dl.page_title,
                dl.file_name,
                dl.save_dir,
                dl.mime,
                dl.size.map(|v| v as i64),
                dl.downloaded as i64,
                dl.status.as_str(),
                if dl.resumable { 1i64 } else { 0i64 },
                dl.etag,
                dl.last_modified,
                dl.connections as i64,
                dl.speed_limit.map(|v| v as i64),
                dl.queue_id,
                next_pos,
                dl.category.as_str(),
                dl.checksum_type.map(|c| c.as_str()),
                dl.checksum,
                dl.error,
                dl.created_at.to_rfc3339(),
                dl.finished_at.map(|t| t.to_rfc3339()),
                stream_json,
            ],
        )?;
        let id = tx.last_insert_rowid();

        if let Some(sec) = secrets {
            let headers_json = serde_json::to_string(&sec.headers)?;
            let auth_json = sec.auth.as_ref().map(serde_json::to_string).transpose()?;
            tx.execute(
                "INSERT OR REPLACE INTO download_secrets (download_id, cookies, user_agent, headers_json, auth_json)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, sec.cookies, sec.user_agent, headers_json, auth_json],
            )?;
        }

        tx.commit()?;
        Ok(id)
    }

    pub fn get_download(&self, id: i64) -> Result<Download> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row(
            "SELECT id, url, final_url, referrer, page_url, page_title, file_name, save_dir, mime,
                    size, downloaded, status, resumable, etag, last_modified, connections,
                    speed_limit, queue_id, queue_position, category, checksum_type, checksum,
                    error, created_at, finished_at, stream_json
             FROM downloads WHERE id = ?1",
            params![id],
            row_to_download,
        )
        .optional()?
        .ok_or(LinuxDmError::NotFound(id))
    }

    pub fn list_downloads(&self) -> Result<Vec<Download>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT id, url, final_url, referrer, page_url, page_title, file_name, save_dir, mime,
                    size, downloaded, status, resumable, etag, last_modified, connections,
                    speed_limit, queue_id, queue_position, category, checksum_type, checksum,
                    error, created_at, finished_at, stream_json
             FROM downloads ORDER BY queue_position ASC, id DESC",
        )?;
        let rows = stmt.query_map([], row_to_download)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn update_download(&self, dl: &Download) -> Result<()> {
        let stream_json = dl.stream.as_ref().map(serde_json::to_string).transpose()?;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "UPDATE downloads SET
                url = ?1, final_url = ?2, referrer = ?3, page_url = ?4, page_title = ?5,
                file_name = ?6, save_dir = ?7, mime = ?8, size = ?9, downloaded = ?10,
                status = ?11, resumable = ?12, etag = ?13, last_modified = ?14,
                connections = ?15, speed_limit = ?16, queue_id = ?17, queue_position = ?18,
                category = ?19, checksum_type = ?20, checksum = ?21, error = ?22,
                finished_at = ?23, stream_json = ?25
             WHERE id = ?24",
            params![
                dl.url,
                dl.final_url,
                dl.referrer,
                dl.page_url,
                dl.page_title,
                dl.file_name,
                dl.save_dir,
                dl.mime,
                dl.size.map(|v| v as i64),
                dl.downloaded as i64,
                dl.status.as_str(),
                if dl.resumable { 1i64 } else { 0i64 },
                dl.etag,
                dl.last_modified,
                dl.connections as i64,
                dl.speed_limit.map(|v| v as i64),
                dl.queue_id,
                dl.queue_position,
                dl.category.as_str(),
                dl.checksum_type.map(|c| c.as_str()),
                dl.checksum,
                dl.error,
                dl.finished_at.map(|t| t.to_rfc3339()),
                dl.id,
                stream_json,
            ],
        )?;
        Ok(())
    }

    /// Checkpoint byte progress (and estimated size) without touching other columns.
    pub fn update_download_progress(&self, id: i64, downloaded: u64, size: Option<u64>) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "UPDATE downloads SET downloaded = ?1, size = COALESCE(?2, size) WHERE id = ?3",
            params![downloaded as i64, size.map(|v| v as i64), id],
        )?;
        Ok(())
    }

    pub fn update_download_status(
        &self,
        id: i64,
        status: DownloadStatus,
        error: Option<&str>,
    ) -> Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let finished_at = if status == DownloadStatus::Finished {
            Some(Utc::now().to_rfc3339())
        } else {
            None
        };
        tx.execute(
            "UPDATE downloads SET status = ?1, error = ?2, finished_at = COALESCE(?3, finished_at) WHERE id = ?4",
            params![status.as_str(), error, finished_at, id],
        )?;
        // NFR-S2: Delete cookies & secrets as soon as the download finishes!
        if status == DownloadStatus::Finished {
            tx.execute(
                "DELETE FROM download_secrets WHERE download_id = ?1",
                params![id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn reorder_queue(&self, queue_id: i64, ordered_download_ids: &[i64]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        for (pos, dl_id) in ordered_download_ids.iter().enumerate() {
            tx.execute(
                "UPDATE downloads SET queue_id = ?1, queue_position = ?2 WHERE id = ?3",
                params![queue_id, pos as i64, dl_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_download(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        // ON DELETE CASCADE deletes segments and download_secrets automatically (NFR-S2)
        conn.execute("DELETE FROM downloads WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// On app startup after a crash/kill -9, any downloads stuck in `downloading`
    /// are transitioned to `paused` (or returned so manager can resume them).
    pub fn recover_interrupted_downloads(&self) -> Result<Vec<i64>> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let ids: Vec<i64> = {
            let mut stmt = tx.prepare("SELECT id FROM downloads WHERE status = 'downloading'")?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            let mut v = Vec::new();
            for r in rows {
                v.push(r?);
            }
            v
        };
        tx.execute(
            "UPDATE downloads SET status = 'paused' WHERE status = 'downloading'",
            [],
        )?;
        tx.commit()?;
        Ok(ids)
    }

    // ---------- Segments ----------

    pub fn save_segments(&self, download_id: i64, segments: &[Segment], total_downloaded: u64) -> Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM segments WHERE download_id = ?1",
            params![download_id],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO segments (download_id, idx, start_byte, end_byte, done_byte, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for seg in segments {
                stmt.execute(params![
                    download_id,
                    seg.index as i64,
                    seg.start as i64,
                    seg.end as i64,
                    seg.done as i64,
                    seg.updated_at.to_rfc3339(),
                ])?;
            }
        }
        tx.execute(
            "UPDATE downloads SET downloaded = ?1 WHERE id = ?2",
            params![total_downloaded as i64, download_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_segments(&self, download_id: i64) -> Result<Vec<Segment>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT download_id, idx, start_byte, end_byte, done_byte, updated_at
             FROM segments WHERE download_id = ?1 ORDER BY idx ASC",
        )?;
        let rows = stmt.query_map(params![download_id], |row| {
            let ts: String = row.get(5)?;
            Ok(Segment {
                download_id: row.get(0)?,
                index: row.get::<_, i64>(1)? as u32,
                start: row.get::<_, i64>(2)? as u64,
                end: row.get::<_, i64>(3)? as u64,
                done: row.get::<_, i64>(4)? as u64,
                updated_at: parse_dt(&ts),
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn clear_segments(&self, download_id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "DELETE FROM segments WHERE download_id = ?1",
            params![download_id],
        )?;
        Ok(())
    }

    // ---------- Secrets (NFR-S2) ----------

    pub fn save_secrets(&self, secrets: &DownloadSecrets) -> Result<()> {
        let headers_json = serde_json::to_string(&secrets.headers)?;
        let auth_json = secrets.auth.as_ref().map(serde_json::to_string).transpose()?;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR REPLACE INTO download_secrets (download_id, cookies, user_agent, headers_json, auth_json)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                secrets.download_id,
                secrets.cookies,
                secrets.user_agent,
                headers_json,
                auth_json,
            ],
        )?;
        Ok(())
    }

    pub fn get_secrets(&self, download_id: i64) -> Result<Option<DownloadSecrets>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(
                "SELECT download_id, cookies, user_agent, headers_json, auth_json
                 FROM download_secrets WHERE download_id = ?1",
                params![download_id],
                |row| {
                    let headers_raw: String = row.get(3)?;
                    let auth_raw: Option<String> = row.get(4)?;
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        headers_raw,
                        auth_raw,
                    ))
                },
            )
            .optional()?;

        match row {
            Some((id, cookies, user_agent, headers_raw, auth_raw)) => {
                let headers = serde_json::from_str(&headers_raw).unwrap_or_default();
                let auth = auth_raw.and_then(|s| serde_json::from_str(&s).ok());
                Ok(Some(DownloadSecrets {
                    download_id: id,
                    cookies,
                    user_agent,
                    headers,
                    auth,
                }))
            }
            None => Ok(None),
        }
    }

    pub fn delete_secrets(&self, download_id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "DELETE FROM download_secrets WHERE download_id = ?1",
            params![download_id],
        )?;
        Ok(())
    }

    // ---------- Export / Import (SET-07) ----------

    pub fn export_bundle(&self) -> Result<ExportBundle> {
        Ok(ExportBundle {
            version: 1,
            exported_at: Utc::now(),
            settings: self.load_settings()?,
            queues: self.list_queues()?,
            downloads: self.list_downloads()?,
        })
    }

    pub fn import_bundle(&self, bundle: &ExportBundle) -> Result<usize> {
        self.save_settings(&bundle.settings)?;
        for q in &bundle.queues {
            if q.id == 1 {
                let _ = self.update_queue(q);
            } else {
                let _ = self.create_queue(
                    &q.name,
                    q.max_parallel,
                    q.speed_limit,
                    q.schedule.as_ref(),
                    q.on_complete,
                );
            }
        }
        let mut imported = 0usize;
        for mut dl in bundle.downloads.clone() {
            if dl.status == DownloadStatus::Downloading {
                dl.status = DownloadStatus::Paused;
            }
            dl.queue_id = 1;
            self.insert_download(&dl, None)?;
            imported += 1;
        }
        Ok(imported)
    }
}

fn row_to_download(row: &rusqlite::Row<'_>) -> rusqlite::Result<Download> {
    let status_s: String = row.get(11)?;
    let cat_s: String = row.get(19)?;
    let csum_t: Option<String> = row.get(20)?;
    let created_s: String = row.get(23)?;
    let finished_s: Option<String> = row.get(24)?;
    let stream_s: Option<String> = row.get(25)?;

    Ok(Download {
        id: row.get(0)?,
        url: row.get(1)?,
        final_url: row.get(2)?,
        referrer: row.get(3)?,
        page_url: row.get(4)?,
        page_title: row.get(5)?,
        file_name: row.get(6)?,
        save_dir: row.get(7)?,
        mime: row.get(8)?,
        size: row.get::<_, Option<i64>>(9)?.map(|v| v.max(0) as u64),
        downloaded: row.get::<_, i64>(10)?.max(0) as u64,
        status: DownloadStatus::parse(&status_s),
        resumable: row.get::<_, i64>(12)? != 0,
        etag: row.get(13)?,
        last_modified: row.get(14)?,
        connections: row.get::<_, i64>(15)?.clamp(1, 32) as u32,
        speed_limit: row.get::<_, Option<i64>>(16)?.map(|v| v.max(0) as u64),
        queue_id: row.get(17)?,
        queue_position: row.get(18)?,
        category: Category::parse(&cat_s),
        checksum_type: csum_t.as_deref().and_then(ChecksumType::parse),
        checksum: row.get(21)?,
        error: row.get(22)?,
        created_at: parse_dt(&created_s),
        finished_at: finished_s.as_deref().map(parse_dt),
        stream: stream_s.as_deref().and_then(|s| serde_json::from_str(s).ok()),
    })
}

fn parse_dt(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}
