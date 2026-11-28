use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};

use crate::{
    fault::{Fault, Result},
    library::{Library, new_id, preference},
};

use super::{
    engine::{Partial, Progress, Session},
    files::Published,
};

const COLUMNS: &str = "id, item_id, label, host, state, directory, filename, downloaded_bytes,
    total_bytes, error_message, created_at, finished_at, source";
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub item_id: Option<String>,
    pub label: String,
    pub host: String,
    pub state: JobState,
    pub source: Source,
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
    pub url: String,
    pub directory: PathBuf,
    pub partial: Option<Partial>,
    /// Browser-takeover request headers; kept in memory only, never persisted.
    pub session: Option<Arc<Session>>,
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

    pub fn clear_jobs(&self, ids: &[String]) -> Result<u32> {
        if ids.is_empty() {
            return Ok(0);
        }
        let placeholders = vec!["?"; ids.len()].join(",");
        self.write(|tx| {
            Ok(tx.execute(
                &format!(
                    "DELETE FROM download_jobs WHERE id IN ({placeholders})
                     AND state IN ('failed', 'canceled', 'interrupted', 'requires_browser')"
                ),
                rusqlite::params_from_iter(ids),
            )? as u32)
        })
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
                    "INSERT INTO download_jobs(id, item_id, label, host, state, directory)
                    VALUES (?1, ?2, ?3, ?4, 'queued', ?5)",
                    params![id, item_id, label, host, directory],
                )?;
                work.push(Work {
                    id,
                    url,
                    directory: root.to_owned(),
                    partial: None,
                    session: None,
                });
            }
            Ok(work)
        })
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
    }

    pub fn begin_browser_job(
        &self,
        id: &str,
        item_id: &str,
        host: &str,
        progress: Progress,
    ) -> Result<()> {
        self.write(|tx| {
            Self::assert_no_active_job(tx, item_id, false)?;
            let added = tx.execute(
                "INSERT INTO download_jobs (id, item_id, label, host, state, directory, source, downloaded_bytes, total_bytes)
                 SELECT ?1, id, display_label, ?3, 'downloading', '', 'browser', ?4, ?5 FROM items WHERE id = ?2",
                params![id, item_id, host, progress.downloaded as i64, progress.total.map(|value| value as i64)],
            )?;
            if added == 1 { Ok(()) } else { Err(Fault::NOT_FOUND) }
        })
    }

    /// Insert a browser-takeover job straight into `downloading` as an
    /// ordinary http-source job, bypassing the queue.
    pub fn begin_takeover_job(
        &self,
        id: &str,
        item_id: &str,
        host: &str,
        directory: &Path,
        progress: Progress,
    ) -> Result<()> {
        let directory = directory.to_str().ok_or(Fault::STORAGE)?;
        self.write(|tx| {
            Self::assert_no_active_job(tx, item_id, false)?;
            let added = tx.execute(
                "INSERT INTO download_jobs (id, item_id, label, host, state, directory, source, downloaded_bytes, total_bytes)
                 SELECT ?1, id, display_label, ?3, 'downloading', ?4, 'http', ?5, ?6 FROM items WHERE id = ?2",
                params![id, item_id, host, directory, progress.downloaded as i64, progress.total.map(|value| value as i64)],
            )?;
            if added == 1 { Ok(()) } else { Err(Fault::NOT_FOUND) }
        })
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
        can_pause: false,
        can_resume: false,
        resumable: false,
        speed_bytes: None,
        missing: false,
    })
}
