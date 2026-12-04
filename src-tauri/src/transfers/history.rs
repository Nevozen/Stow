use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use rusqlite::{
    Connection, Row, params,
    types::{FromSql, FromSqlError, FromSqlResult, ToSqlOutput, ValueRef},
};
use serde::{Deserialize, Serialize};

use crate::{
    fault::{Fault, Result},
    library::{Library, new_id, preference},
};

use super::{
    engine::{Checkpoint, Partial, Progress, Rename, Session},
    files::Published,
};

const COLUMNS: &str = "id, item_id, label, host, state, directory, filename, downloaded_bytes,
    total_bytes, error_message, created_at, finished_at, source, priority, requested_name";
const ACTIVE: &str = "'queued', 'downloading', 'paused'";

preference!(JobState {
    Queued => "queued",
    Downloading => "downloading",
    Paused => "paused",
    Completed => "completed",
    Failed => "failed",
    Canceled => "canceled",
    Interrupted => "interrupted",
    RequiresBrowser => "requires_browser",
});

preference!(Source { Http => "http", Browser => "browser" });

/// Queue priority stored as -1/0/1, serialized as 'low' | 'normal' | 'high'.
/// Higher priority work starts first; there is no preemption of running jobs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
}

impl Priority {
    pub(crate) fn value(self) -> i64 {
        match self {
            Self::Low => -1,
            Self::Normal => 0,
            Self::High => 1,
        }
    }
}

impl rusqlite::types::ToSql for Priority {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.value()))
    }
}

impl FromSql for Priority {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_i64_or_null()? {
            Some(-1) => Ok(Self::Low),
            Some(0) | None => Ok(Self::Normal),
            Some(1) => Ok(Self::High),
            Some(_) => Err(FromSqlError::InvalidType),
        }
    }
}

impl JobState {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Downloading | Self::Paused)
    }

    fn permits(self, next: Self) -> bool {
        use JobState::*;
        matches!(
            (self, next),
            (Queued, Downloading | Paused | Canceled | Interrupted)
                | (
                    Downloading,
                    Paused | Completed | Failed | Canceled | Interrupted | RequiresBrowser
                )
                | (Paused, Queued | Canceled | Interrupted)
                // Resuming a kept partial continues the same job.
                | (Failed | Interrupted, Queued)
        )
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    Start,
    Retry,
    Redownload,
}

/// A running job asked to stop that hasn't reached its next state yet.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stopping {
    Pausing,
    Canceling,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub item_id: Option<String>,
    pub label: String,
    pub host: String,
    pub state: JobState,
    pub source: Source,
    pub priority: Priority,
    #[serde(skip)]
    pub requested_name: Option<String>,
    #[serde(skip)]
    pub directory: PathBuf,
    pub filename: Option<String>,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub message: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub can_pause: bool,
    pub can_resume: bool,
    pub resumable: bool,
    pub speed_bytes: Option<u64>,
    pub missing: bool,
    pub stopping: Option<Stopping>,
    /// Set while a dropped connection waits to reconnect.
    pub retry: Option<RetryInfo>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryInfo {
    pub attempt: u8,
    pub limit: u8,
    pub in_seconds: u64,
}

impl Job {
    pub fn path(&self) -> Option<PathBuf> {
        Some(self.directory.join(self.filename.as_ref()?))
    }

    pub fn progress(&self) -> Progress {
        Progress {
            downloaded: self.downloaded_bytes,
            total: self.total_bytes,
            resumable: false,
        }
    }
}

pub struct Work {
    pub id: String,
    pub item_id: String,
    pub url: String,
    pub directory: PathBuf,
    pub partial: Option<Partial>,
    /// Browser-takeover or remembered request headers; kept in memory only,
    /// never persisted.
    pub session: Option<Arc<Session>>,
    pub priority: Priority,
    pub connections: u8,
    /// The saved session's final URL to try before the original link.
    pub session_url: Option<String>,
    /// Share for the user-requested file name applied at publish.
    pub rename: Rename,
    /// Whether this job's resume checkpoint may be stored. A browser takeover
    /// with Remember browser sessions off keeps its address in memory only.
    pub persist: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub ids: Vec<String>,
    pub known_bytes: u64,
    pub unknown_count: usize,
    pub skipped: usize,
}

#[derive(Serialize)]
pub struct Enqueued {
    pub started: usize,
    pub skipped: usize,
    #[serde(rename = "jobId")]
    pub job_id: Option<String>,
}

pub struct End<'a> {
    pub state: JobState,
    pub progress: Progress,
    pub file: Option<&'a Published>,
    pub fault: Option<Fault>,
}

impl Library {
    pub fn reconcile_jobs(&self) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                &format!("UPDATE download_jobs SET state = 'interrupted', finished_at = strftime('%Y-%m-%dT%H:%M:%fZ','now'),
                    error_code = CASE source WHEN 'browser' THEN ?3 ELSE ?1 END,
                    error_message = CASE source WHEN 'browser' THEN ?4 ELSE ?2 END WHERE state IN ({ACTIVE})"),
                params![Fault::INTERRUPTED.code, Fault::INTERRUPTED.message, Fault::BROWSER_LOST.code, Fault::BROWSER_LOST.message],
            )?;
            Ok(())
        })
    }

    pub fn jobs(&self) -> Result<Vec<Job>> {
        let conn = self.lock()?;
        let mut query = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM download_jobs ORDER BY rowid DESC"
        ))?;
        Ok(query
            .query_map([], from_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn job(&self, id: &str) -> Result<Job> {
        let conn = self.lock()?;
        Ok(conn.query_row(
            &format!("SELECT {COLUMNS} FROM download_jobs WHERE id = ?1"),
            [id],
            from_row,
        )?)
    }

    /// All non-active jobs among `ids`, so callers can inspect files before
    /// deleting. Removing a completed row makes the item downloadable again —
    /// the intended "remove from list" behavior.
    pub fn removable_jobs(&self, ids: &[String]) -> Result<Vec<Job>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; ids.len()].join(",");
        let conn = self.lock()?;
        let mut query = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM download_jobs WHERE id IN ({placeholders})
             AND state NOT IN ({ACTIVE})"
        ))?;
        Ok(query
            .query_map(rusqlite::params_from_iter(ids.iter()), from_row)?
            .collect::<rusqlite::Result<Vec<Job>>>()?)
    }

    /// Delete non-active job rows, returning how many were removed.
    pub fn delete_jobs(&self, ids: &[String]) -> Result<u32> {
        if ids.is_empty() {
            return Ok(0);
        }
        let placeholders = vec!["?"; ids.len()].join(",");
        self.write(|tx| {
            let removed = tx.execute(
                &format!(
                    "DELETE FROM download_jobs WHERE id IN ({placeholders})
                     AND state NOT IN ({ACTIVE})"
                ),
                rusqlite::params_from_iter(ids),
            )? as u32;
            tx.execute(
                "DELETE FROM items
                 WHERE batch_id IN (SELECT id FROM batches WHERE hidden = 1)
                   AND NOT EXISTS(SELECT 1 FROM download_jobs WHERE item_id = items.id)",
                [],
            )?;
            Ok(removed)
        })
        .inspect(|_| self.mark_jobs_changed())
    }

    /// Persist a queue priority change for a still-active http job. The
    /// caller also updates any in-memory Work copy.
    pub fn set_job_priority(&self, id: &str, priority: Priority) -> Result<()> {
        self.write(|tx| {
            let changed = tx.execute(
                &format!(
                    "UPDATE download_jobs SET priority = ?2
                     WHERE id = ?1 AND source = 'http' AND state IN ({ACTIVE})"
                ),
                params![id, priority],
            )?;
            if changed == 1 {
                Ok(())
            } else {
                Err(Fault::JOB_STATE)
            }
        })
    }

    /// Record a user-requested name on an active job (applied at publish).
    pub fn set_requested_name(&self, id: &str, name: &str) -> Result<()> {
        self.write(|tx| {
            let changed = tx.execute(
                &format!(
                    "UPDATE download_jobs SET requested_name = ?2
                     WHERE id = ?1 AND state IN ({ACTIVE})"
                ),
                params![id, name],
            )?;
            if changed == 1 {
                Ok(())
            } else {
                Err(Fault::JOB_STATE)
            }
        })
    }

    /// Update the on-disk location after a completed job's file was renamed
    /// or moved.
    pub fn update_job_location(&self, id: &str, path: &Path) -> Result<Job> {
        let directory = path.parent().and_then(Path::to_str);
        let filename = path.file_name().and_then(|name| name.to_str());
        let (directory, filename) = directory.zip(filename).ok_or(Fault::STORAGE)?;
        self.write(|tx| {
            let changed = tx.execute(
                "UPDATE download_jobs SET directory = ?2, filename = ?3 WHERE id = ?1",
                params![id, directory, filename],
            )?;
            if changed != 1 {
                return Err(Fault::JOB_STATE);
            }
            Ok(())
        })?;
        self.job(id)
    }

    pub fn preview(&self, batch: &str, selected: Option<Vec<String>>) -> Result<Preview> {
        let conn = self.lock()?;
        let mut statement = conn.prepare(
            "SELECT id, known_size_bytes FROM items WHERE batch_id = ?1 ORDER BY position",
        )?;
        let selected = selected.map(|ids| ids.into_iter().collect::<HashSet<_>>());
        let mut preview = Preview {
            ids: vec![],
            known_bytes: 0,
            unknown_count: 0,
            skipped: 0,
        };
        for entry in statement.query_map([batch], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?))
        })? {
            let (id, size) = entry?;
            if selected.as_ref().is_some_and(|ids| !ids.contains(&id)) {
                continue;
            }
            if !eligible(&conn, &id, Intent::Start)? {
                preview.skipped += 1;
                continue;
            }
            preview.ids.push(id);
            if let Some(size) = size {
                preview.known_bytes = preview.known_bytes.saturating_add(size as u64)
            } else {
                preview.unknown_count += 1
            }
        }
        Ok(preview)
    }

    pub fn enqueue(
        &self,
        batch: Option<&str>,
        ids: &[String],
        intent: Intent,
        root: &Path,
        priority: Priority,
        connections: u8,
    ) -> Result<Vec<Work>> {
        let directory = root.to_str().ok_or(Fault::STORAGE)?;
        self.write(|tx| {
            let mut work = Vec::new();
            for item_id in ids {
                let mut statement = tx.prepare_cached(
                    "SELECT original_url, display_label, host FROM items WHERE id = ?1 AND (?2 IS NULL OR batch_id = ?2)"
                )?;
                let mut rows = statement.query(params![item_id, batch])?;
                let Some(row) = rows.next()? else { continue };
                if !eligible(tx, item_id, intent)? {
                    continue;
                }
                let (url, label, host): (String, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
                let id = new_id();
                tx.execute(
                    "INSERT INTO download_jobs(id, item_id, label, host, state, directory, priority)
                    VALUES (?1, ?2, ?3, ?4, 'queued', ?5, ?6)",
                    params![id, item_id, label, host, directory, priority],
                )?;
                work.push(Work {
                    id,
                    item_id: item_id.clone(),
                    url,
                    directory: root.to_owned(),
                    partial: None,
                    session: None,
                    priority,
                    connections,
                    session_url: None,
                    rename: Rename::default(),
                    persist: true,
                });
            }
            Ok(work)
        })
        .inspect(|_| self.mark_jobs_changed())
    }

    pub fn transition(&self, id: &str, before: JobState, end: End<'_>) -> Result<()> {
        if !before.permits(end.state) {
            return Err(Fault::JOB_STATE);
        }
        let filename = end
            .file
            .and_then(|file| file.path.file_name())
            .and_then(|name| name.to_str());
        let final_size = end.file.map(|file| file.bytes).or(end.progress.total);
        let directory = end
            .file
            .and_then(|file| file.path.parent())
            .and_then(Path::to_str);
        self.write(|tx| {
            let changed = tx.execute(
                "UPDATE download_jobs SET state = ?3, downloaded_bytes = ?4, total_bytes = ?5, filename = ?6,
                    error_code = ?7, error_message = ?8,
                    finished_at = CASE WHEN ?9 = 0 THEN strftime('%Y-%m-%dT%H:%M:%fZ', 'now') END,
                    directory = coalesce(?10, directory)
                 WHERE id = ?1 AND state = ?2",
                params![id, before, end.state, end.progress.downloaded as i64, final_size.map(|size| size as i64), filename,
                    end.fault.map(|fault| fault.code), end.fault.map(|fault| fault.message), end.state.is_active(), directory],
            )?;
            if changed != 1 { return Err(Fault::JOB_STATE) }
            if let Some(size) = final_size {
                tx.execute("UPDATE items SET known_size_bytes = ?2
                    WHERE id = (SELECT item_id FROM download_jobs WHERE id = ?1)", params![id, size as i64])?;
            }
            Ok(())
        })
        .inspect(|()| self.mark_jobs_changed())
    }

    pub fn begin_browser_job(
        &self,
        id: &str,
        item_id: &str,
        host: &str,
        progress: Progress,
        priority: Priority,
    ) -> Result<()> {
        self.write(|tx| {
            Self::assert_no_active_job(tx, item_id, false)?;
            let added = tx.execute(
                "INSERT INTO download_jobs (id, item_id, label, host, state, directory, source, downloaded_bytes, total_bytes, priority)
                 SELECT ?1, id, display_label, ?3, 'downloading', '', 'browser', ?4, ?5, ?6 FROM items WHERE id = ?2",
                params![id, item_id, host, progress.downloaded as i64, progress.total.map(|value| value as i64), priority],
            )?;
            if added == 1 { Ok(()) } else { Err(Fault::NOT_FOUND) }
        })
        .inspect(|()| self.mark_jobs_changed())
    }

    /// Insert a browser-takeover job straight into `downloading` as an
    /// ordinary http-source job, bypassing the queue.
    #[allow(clippy::too_many_arguments)]
    pub fn begin_takeover_job(
        &self,
        id: &str,
        item_id: &str,
        host: &str,
        directory: &Path,
        progress: Progress,
        priority: Priority,
        requested_name: Option<&str>,
    ) -> Result<()> {
        let directory = directory.to_str().ok_or(Fault::STORAGE)?;
        self.write(|tx| {
            Self::assert_no_active_job(tx, item_id, false)?;
            let added = tx.execute(
                "INSERT INTO download_jobs (id, item_id, label, host, state, directory, source, downloaded_bytes, total_bytes, priority, requested_name)
                 SELECT ?1, id, display_label, ?3, 'downloading', ?4, 'http', ?5, ?6, ?7, ?8 FROM items WHERE id = ?2",
                params![id, item_id, host, directory, progress.downloaded as i64, progress.total.map(|value| value as i64), priority, requested_name],
            )?;
            if added == 1 { Ok(()) } else { Err(Fault::NOT_FOUND) }
        })
        .inspect(|()| self.mark_jobs_changed())
    }

    pub fn assert_no_active_job(conn: &Connection, id: &str, batch: bool) -> Result<()> {
        let filter = if batch {
            "item_id IN (SELECT id FROM items WHERE batch_id = ?1)"
        } else {
            "item_id = ?1"
        };
        let active: bool = conn.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM download_jobs WHERE {filter} AND state IN ({ACTIVE}))"
            ),
            [id],
            |row| row.get(0),
        )?;
        if active {
            Err(Fault::ITEM_BUSY)
        } else {
            Ok(())
        }
    }
}

impl Library {
    /// Record how far a partial download got.
    pub(crate) fn save_resume(&self, job: &str, checkpoint: &Checkpoint) -> Result<()> {
        let plain = serde_json::to_vec(checkpoint).map_err(|_| Fault::STORAGE)?;
        let secret = crate::sessions::seal(&plain).ok_or(Fault::STORAGE)?;
        self.write(|tx| {
            tx.execute(
                "INSERT INTO download_resume(job_id, secret) VALUES (?1, ?2)
                 ON CONFLICT(job_id) DO UPDATE SET secret = excluded.secret,
                    saved_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
                params![job, secret],
            )?;
            Ok(())
        })
    }

    pub(crate) fn load_resume(&self, job: &str) -> Result<Option<Checkpoint>> {
        let conn = self.lock()?;
        let secret: Option<Vec<u8>> = conn
            .query_row(
                "SELECT secret FROM download_resume WHERE job_id = ?1",
                [job],
                |row| row.get(0),
            )
            .map(Some)
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })?;
        Ok(secret
            .and_then(|secret| crate::sessions::unseal(&secret))
            .and_then(|plain| serde_json::from_slice(&plain).ok()))
    }

    pub(crate) fn delete_resume(&self, job: &str) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM download_resume WHERE job_id = ?1", [job])?;
            Ok(())
        })
    }

    /// Jobs with a stored checkpoint.
    pub(crate) fn resume_ids(&self) -> Result<HashSet<String>> {
        let conn = self.lock()?;
        let mut query = conn.prepare("SELECT job_id FROM download_resume")?;
        Ok(query
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Stored checkpoints of every attempt for an item, with their folder.
    pub(crate) fn item_resumes(&self, item: &str) -> Result<Vec<(String, PathBuf)>> {
        let conn = self.lock()?;
        let mut query = conn.prepare(
            "SELECT r.job_id, j.directory FROM download_resume r
             JOIN download_jobs j ON j.id = r.job_id WHERE j.item_id = ?1",
        )?;
        Ok(query
            .query_map([item], |row| {
                Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Checkpoints that can no longer resume: their job finished, was
    /// cancelled, or is no longer the item's latest attempt.
    pub(crate) fn stale_resumes(&self) -> Result<Vec<(String, PathBuf)>> {
        let conn = self.lock()?;
        let mut query = conn.prepare(
            "SELECT r.job_id, j.directory FROM download_resume r
             JOIN download_jobs j ON j.id = r.job_id
             WHERE j.state NOT IN ('failed', 'interrupted')
                OR EXISTS(SELECT 1 FROM download_jobs newer
                          WHERE newer.item_id = j.item_id AND newer.rowid > j.rowid)",
        )?;
        Ok(query
            .query_map([], |row| {
                Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The item's newest attempt is this job, so resuming it is still current.
    pub(crate) fn is_latest_attempt(&self, job: &str) -> Result<bool> {
        let conn = self.lock()?;
        Ok(conn.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM download_jobs newer, download_jobs j
                WHERE j.id = ?1 AND newer.item_id = j.item_id AND newer.rowid > j.rowid)",
            [job],
            |row| row.get(0),
        )?)
    }
}

fn eligible(conn: &Connection, item: &str, intent: Intent) -> Result<bool> {
    let (active, completed, latest): (bool, bool, Option<JobState>) = conn.query_row(
        &format!(
            "SELECT
            EXISTS(SELECT 1 FROM download_jobs WHERE item_id = ?1 AND state IN ({ACTIVE})),
            EXISTS(SELECT 1 FROM download_jobs WHERE item_id = ?1 AND state = 'completed'),
            (SELECT state FROM download_jobs WHERE item_id = ?1 ORDER BY rowid DESC LIMIT 1)"
        ),
        [item],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    Ok(!active
        && match intent {
            Intent::Start => !completed && matches!(latest, None | Some(JobState::Canceled)),
            Intent::Retry => {
                !completed && matches!(latest, Some(JobState::Failed | JobState::Interrupted))
            }
            Intent::Redownload => completed,
        })
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Job> {
    Ok(Job {
        id: row.get(0)?,
        item_id: row.get(1)?,
        label: row.get(2)?,
        host: row.get(3)?,
        state: row.get(4)?,
        directory: PathBuf::from(row.get::<_, String>(5)?),
        filename: row.get(6)?,
        downloaded_bytes: row.get::<_, i64>(7)? as u64,
        total_bytes: row.get::<_, Option<i64>>(8)?.map(|size| size as u64),
        message: row.get(9)?,
        created_at: row.get(10)?,
        finished_at: row.get(11)?,
        source: row.get(12)?,
        priority: row.get(13)?,
        requested_name: row.get(14)?,
        can_pause: false,
        can_resume: false,
        resumable: false,
        speed_bytes: None,
        missing: false,
        stopping: None,
        retry: None,
    })
}
