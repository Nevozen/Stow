use std::{
    fs::File,
    path::Path,
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    fault::{Fault, Result},
    link::{Link, name},
};

const SCHEMA_VERSION: u32 = 8;
const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";
const BATCH_COLUMNS: &str = "b.id, b.name, b.updated_at, b.thumbnail, \
    (SELECT count(*) FROM items i WHERE i.batch_id = b.id),
    (SELECT count(*) FROM items i WHERE i.batch_id = b.id AND EXISTS(
        SELECT 1 FROM download_jobs j WHERE j.item_id = i.id AND j.state = 'completed'))";
const ITEM_COLUMNS: &str = "id, display_label, host, known_size_bytes, \
    EXISTS(SELECT 1 FROM item_sessions s WHERE s.item_id = items.id)";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub id: String,
    pub name: String,
    pub updated_at: String,
    /// Opaque cache key (the stored thumbnail's file name), never a path.
    pub thumbnail: Option<String>,
    pub item_count: u32,
    pub completed_count: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub display_label: String,
    pub host: String,
    pub known_size_bytes: Option<i64>,
    pub has_session: bool,
}

#[derive(Debug, Serialize)]
pub struct BatchDetail {
    pub batch: Batch,
    pub items: Vec<Item>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Up,
    Down,
}

macro_rules! preference {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
        pub enum $name { $(#[serde(rename = $value)] $variant),+ }

        impl rusqlite::types::ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
                Ok(match self { $(Self::$variant => $value),+ }.into())
            }
        }

        impl rusqlite::types::FromSql for $name {
            fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
                match value.as_str()? {
                    $($value => Ok(Self::$variant),)+
                    _ => Err(rusqlite::types::FromSqlError::InvalidType),
                }
            }
        }
    };
}

pub(crate) use preference;

preference!(Theme { System => "system", Light => "light", Dark => "dark" });
preference!(Layout { List => "list", Grid => "grid" });

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub theme: Theme,
    pub layout: Layout,
    pub download_directory: Option<String>,
    pub concurrency: u8,
    pub speed_limit: Option<u64>,
    pub connections: u8,
    pub remember_sessions: bool,
    pub overview_layout: Layout,
    pub catch_downloads: bool,
    pub start_with_windows: bool,
    pub check_updates: bool,
}

pub struct Library {
    database: Mutex<Connection>,
    thumbnails: Option<std::path::PathBuf>,
    _lease: Option<File>,
    /// Marked whenever a download job is added, changes state, or is removed.
    jobs_changed: watch::Sender<()>,
}

impl Library {
    #[cfg(test)]
    pub fn open(path: &Path) -> Result<Self> {
        let thumbnails = path
            .parent()
            .filter(|directory| !directory.as_os_str().is_empty())
            .map(|directory| directory.join("thumbnails"));
        Self::open_inner(path, None, thumbnails)
    }

    pub fn open_exclusive(path: &Path) -> Result<Self> {
        let lease = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))
            .map_err(|_| Fault::LIBRARY)?;
        lease.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => Fault::ALREADY_OPEN,
            _ => Fault::LIBRARY,
        })?;
        let thumbnails = path.parent().map(|directory| directory.join("thumbnails"));
        Self::open_inner(path, Some(lease), thumbnails)
    }

    fn open_inner(
        path: &Path,
        lease: Option<File>,
        thumbnails: Option<std::path::PathBuf>,
    ) -> Result<Self> {
        let mut conn = Connection::open(path)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.busy_timeout(Duration::from_secs(2))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(Fault::NEWER_LIBRARY);
        }
        if version == 0 {
            tx.execute_batch(include_str!("../migrations/001-library.sql"))?;
            tx.pragma_update(None, "user_version", 1)?;
        }
        if version < 2 {
            tx.execute_batch(include_str!("../migrations/002-transfers.sql"))?;
            tx.pragma_update(None, "user_version", 2)?;
        }
        if version < 3 {
            tx.execute_batch(include_str!("../migrations/003-browser.sql"))?;
            tx.pragma_update(None, "user_version", 3)?;
        }
        if version < 4 {
            tx.execute_batch(include_str!("../migrations/004-speed-limit.sql"))?;
            tx.pragma_update(None, "user_version", 4)?;
        }
        if version < 5 {
            tx.execute_batch(include_str!("../migrations/005-power.sql"))?;
            tx.pragma_update(None, "user_version", 5)?;
        }
        if version < 6 {
            tx.execute_batch(include_str!("../migrations/006-catch.sql"))?;
            tx.pragma_update(None, "user_version", 6)?;
        }
        if version < 7 {
            tx.execute_batch(include_str!("../migrations/007-app.sql"))?;
            tx.pragma_update(None, "user_version", 7)?;
        }
        if version < 8 {
            tx.execute_batch(include_str!("../migrations/008-resume.sql"))?;
            tx.pragma_update(None, "user_version", 8)?;
        }
        tx.commit()?;
        Ok(Self {
            database: Mutex::new(conn),
            thumbnails,
            _lease: lease,
            jobs_changed: watch::Sender::new(()),
        })
    }

    /// Learn when download jobs change, so an open window can refresh at once.
    pub fn watch_jobs(&self) -> watch::Receiver<()> {
        self.jobs_changed.subscribe()
    }

    pub(crate) fn mark_jobs_changed(&self) {
        self.jobs_changed.send_replace(());
    }

    pub(super) fn lock(&self) -> Result<MutexGuard<'_, Connection>> {
        self.database.lock().map_err(|_| Fault::LIBRARY)
    }

    pub(super) fn write<T>(
        &self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        let mut conn = self.lock()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = operation(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    pub fn batches(&self) -> Result<Vec<Batch>> {
        let conn = self.lock()?;
        let mut query = conn.prepare(&format!(
            "SELECT {BATCH_COLUMNS} FROM batches b WHERE b.hidden = 0 ORDER BY b.updated_at DESC, b.created_at DESC, b.id"
        ))?;
        Ok(query
            .query_map([], batch_from_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_batch(&self) -> Result<Batch> {
        self.create_named_batch(None)
    }

    pub fn next_batch_name(&self) -> Result<String> {
        let index: i64 = self.lock()?.query_row(
            "SELECT next_batch_number FROM app_metadata WHERE singleton = 1",
            [],
            |row| row.get(0),
        )?;
        Ok(format!("Batch {index}"))
    }

    pub fn create_named_batch(&self, input: Option<&str>) -> Result<Batch> {
        let custom = input
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(name)
            .transpose()?
            .map(str::to_owned);
        self.write(|tx| {
            let index: i64 = tx.query_row(
                "UPDATE app_metadata SET next_batch_number = next_batch_number + 1 RETURNING next_batch_number - 1",
                [],
                |row| row.get(0),
            )?;
            let name = custom.unwrap_or_else(|| format!("Batch {index}"));
            let id = new_id();
            tx.execute(
                "INSERT INTO batches (id, name) VALUES (?1, ?2)",
                params![id, name],
            )?;
            batch(tx, &id)
        })
    }

    /// Add a browser-caught direct download to the hidden inbox used only by
    /// Download now. The inbox never appears in the batch overview and does
    /// not consume the user-visible Batch N counter.
    pub fn inbox_item(&self, input: &str, label: &str) -> Result<String> {
        let link = Link::parse(input)?;
        let label = link.label(label)?;
        self.write(|tx| {
            let batch_id: Option<String> = tx
                .query_row(
                    "SELECT id FROM batches WHERE hidden = 1 ORDER BY created_at, id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            let batch_id = match batch_id {
                Some(id) => id,
                None => {
                    let id = new_id();
                    tx.execute(
                        "INSERT INTO batches (id, name, hidden) VALUES (?1, 'Browser downloads', 1)",
                        [id.clone()],
                    )?;
                    id
                }
            };
            let id = new_id();
            tx.execute(
                "INSERT INTO items (id, batch_id, original_url, display_label, host, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, (SELECT coalesce(max(position), -1) + 1 FROM items WHERE batch_id = ?2))",
                params![id, batch_id, link.original, label, link.host()],
            )?;
            touch(tx, &batch_id)?;
            Ok(id)
        })
    }

    pub fn rename_batch(&self, id: &str, input: &str) -> Result<Batch> {
        let name = name(input)?;
        self.write(|tx| {
            tx.execute(
                &format!("UPDATE batches SET name = ?2, updated_at = {NOW} WHERE id = ?1"),
                params![id, name],
            )?;
            batch(tx, id)
        })
    }

    pub fn delete_batch(&self, id: &str, confirmed: bool) -> Result<()> {
        let thumbnail = self.write(|tx| {
            Self::assert_no_active_job(tx, id, true)?;
            let has_links: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM items WHERE batch_id = ?1)",
                [id],
                |row| row.get(0),
            )?;
            if has_links && !confirmed {
                return Err(Fault::CONFIRM_DELETE);
            }
            let thumbnail: Option<String> =
                tx.query_row("SELECT thumbnail FROM batches WHERE id = ?1", [id], |row| {
                    row.get(0)
                })?;
            exists(tx.execute("DELETE FROM batches WHERE id = ?1", [id])?)?;
            Ok(thumbnail)
        })?;
        if let Some(file) = thumbnail {
            self.delete_thumbnail_file(&file);
        }
        Ok(())
    }

    pub fn detail(&self, batch_id: &str) -> Result<BatchDetail> {
        let conn = self.lock()?;
        let batch = batch(&conn, batch_id)?;
        let mut query = conn.prepare(&format!(
            "SELECT {ITEM_COLUMNS} FROM items WHERE batch_id = ?1 ORDER BY position"
        ))?;
        let items = query
            .query_map([batch_id], item_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(BatchDetail { batch, items })
    }

    pub fn add_item(
        &self,
        batch_id: &str,
        input: &str,
        label: &str,
        allow_duplicate: bool,
    ) -> Result<Item> {
        let link = Link::parse(input)?;
        let label = link.label(label)?;
        self.write(|tx| {
            tx.query_row("SELECT 1 FROM batches WHERE id = ?1", [batch_id], |_| Ok(()))?;
            let duplicate: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM items WHERE batch_id = ?1 AND original_url = ?2)",
                params![batch_id, link.original],
                |row| row.get(0),
            )?;
            if duplicate && !allow_duplicate {
                return Err(Fault::DUPLICATE);
            }
            let id = new_id();
            tx.execute(
                "INSERT INTO items (id, batch_id, original_url, display_label, host, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, (SELECT coalesce(max(position), -1) + 1 FROM items WHERE batch_id = ?2))",
                params![id, batch_id, link.original, label, link.host()],
            )?;
            touch(tx, batch_id)?;
            item(tx, &id)
        })
    }

    pub fn rename_item(&self, id: &str, input: &str) -> Result<Item> {
        let name = name(input)?;
        self.write(|tx| {
            let batch_id = parent(tx, id)?;
            tx.execute(
                &format!("UPDATE items SET display_label = ?2, updated_at = {NOW} WHERE id = ?1"),
                params![id, name],
            )?;
            touch(tx, &batch_id)?;
            item(tx, id)
        })
    }

    pub fn remove_item(&self, id: &str) -> Result<()> {
        self.write(|tx| {
            Self::assert_no_active_job(tx, id, false)?;
            let batch_id = parent(tx, id)?;
            tx.execute("DELETE FROM items WHERE id = ?1", [id])?;
            touch(tx, &batch_id)
        })
    }

    pub fn move_item(&self, id: &str, direction: Direction) -> Result<()> {
        self.write(|tx| {
            let (batch_id, position): (String, i64) = tx.query_row(
                "SELECT batch_id, position FROM items WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let adjacent = match direction {
                Direction::Up => "position < ?2 ORDER BY position DESC",
                Direction::Down => "position > ?2 ORDER BY position ASC",
            };
            let neighbor: Option<(String, i64)> = tx.query_row(
                &format!("SELECT id, position FROM items WHERE batch_id = ?1 AND {adjacent} LIMIT 1"),
                params![batch_id, position],
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).optional()?;
            if let Some((other_id, other_position)) = neighbor {
                // UNIQUE(batch_id, position) is checked after each statement.
                tx.execute(
                    "UPDATE items SET position = (SELECT max(position) + 1 FROM items WHERE batch_id = ?1) WHERE id = ?2",
                    params![batch_id, id],
                )?;
                let update = format!("UPDATE items SET position = ?2, updated_at = {NOW} WHERE id = ?1");
                tx.execute(&update, params![other_id, position])?;
                tx.execute(&update, params![id, other_position])?;
                touch(tx, &batch_id)?;
            }
            Ok(())
        })
    }

    pub fn item_url(&self, id: &str) -> Result<String> {
        Ok(self.lock()?.query_row(
            "SELECT original_url FROM items WHERE id = ?1",
            [id],
            |row| row.get(0),
        )?)
    }

    pub fn settings(&self) -> Result<Settings> {
        let conn = self.lock()?;
        settings(&conn)
    }

    pub fn update_preferences(
        &self,
        theme: Option<Theme>,
        layout: Option<Layout>,
        overview_layout: Option<Layout>,
    ) -> Result<Settings> {
        self.write(|tx| {
            tx.execute(
                "UPDATE settings SET theme = coalesce(?1, theme), layout = coalesce(?2, layout),
                    overview_layout = coalesce(?3, overview_layout) WHERE singleton = 1",
                params![theme, layout, overview_layout],
            )?;
            settings(tx)
        })
    }

    pub fn update_catch_downloads(&self, value: bool) -> Result<Settings> {
        self.write(|tx| {
            tx.execute(
                "UPDATE settings SET catch_downloads = ?1 WHERE singleton = 1",
                [value],
            )?;
            settings(tx)
        })
    }

    pub fn update_start_with_windows(&self, value: bool) -> Result<Settings> {
        self.write(|tx| {
            tx.execute(
                "UPDATE settings SET start_with_windows = ?1 WHERE singleton = 1",
                [value],
            )?;
            settings(tx)
        })
    }

    pub fn update_check_updates(&self, value: bool) -> Result<Settings> {
        self.write(|tx| {
            tx.execute(
                "UPDATE settings SET check_updates = ?1 WHERE singleton = 1",
                [value],
            )?;
            settings(tx)
        })
    }

    pub fn update_remember_sessions(&self, value: bool) -> Result<Settings> {
        self.write(|tx| {
            tx.execute(
                "UPDATE settings SET remember_sessions = ?1 WHERE singleton = 1",
                [value],
            )?;
            if !value {
                tx.execute("DELETE FROM item_sessions", [])?;
            }
            Ok(())
        })?;
        self.settings()
    }

    pub fn forget_sessions(&self, item_id: Option<&str>) -> Result<()> {
        self.write(|tx| {
            if let Some(item_id) = item_id {
                tx.execute("DELETE FROM item_sessions WHERE item_id = ?1", [item_id])?;
            } else {
                tx.execute("DELETE FROM item_sessions", [])?;
            }
            Ok(())
        })
    }

    /// Store a browser-takeover session for later direct downloads. The
    /// secret is DPAPI-encrypted; nothing is written on platforms where the
    /// protector is unavailable. Never logged.
    pub fn save_item_session(
        &self,
        item_id: &str,
        url: &str,
        session: &crate::sessions::SessionValues,
    ) -> Result<()> {
        let Some(secret) = crate::sessions::protect(url, session) else {
            return Ok(());
        };
        self.write(|tx| {
            tx.execute(
                "INSERT INTO item_sessions (item_id, secret) VALUES (?1, ?2)
                 ON CONFLICT(item_id) DO UPDATE SET secret = excluded.secret, saved_at = excluded.saved_at",
                params![item_id, secret],
            )?;
            Ok(())
        })
    }

    /// Load a saved session, if any. Returns the saved URL and headers.
    pub(crate) fn load_item_session(
        &self,
        item_id: &str,
    ) -> Result<Option<crate::sessions::StoredSession>> {
        let secret: Option<Vec<u8>> = self
            .lock()?
            .query_row(
                "SELECT secret FROM item_sessions WHERE item_id = ?1",
                [item_id],
                |row| row.get(0),
            )
            .optional()?;
        match secret {
            Some(secret) => Ok(crate::sessions::unprotect(&secret)),
            None => Ok(None),
        }
    }

    /// Copy a user-picked image into the managed thumbnails folder and point
    /// the batch at it. Returns the opaque thumbnail key stored on the batch.
    pub fn save_thumbnail(&self, batch_id: &str, source: &Path) -> Result<String> {
        let directory = self.thumbnails.as_ref().ok_or(Fault::LIBRARY)?;
        let kind = crate::thumbnails::inspect(source)?;
        let name = format!("{batch_id}-{}.{}", new_id(), kind.extension());
        std::fs::create_dir_all(directory).map_err(|_| Fault::LIBRARY)?;
        std::fs::copy(source, directory.join(&name)).map_err(|_| Fault::STORAGE)?;
        let previous = self.write(|tx| {
            let previous: Option<String> = tx.query_row(
                "SELECT thumbnail FROM batches WHERE id = ?1",
                [batch_id],
                |row| row.get(0),
            )?;
            tx.execute(
                "UPDATE batches SET thumbnail = ?2 WHERE id = ?1",
                params![batch_id, name],
            )?;
            Ok(previous)
        })?;
        if let Some(previous) = previous {
            self.delete_thumbnail_file(&previous);
        }
        Ok(name)
    }

    pub fn remove_thumbnail(&self, batch_id: &str) -> Result<()> {
        let previous = self.write(|tx| {
            let previous: Option<String> = tx.query_row(
                "SELECT thumbnail FROM batches WHERE id = ?1",
                [batch_id],
                |row| row.get(0),
            )?;
            exists(tx.execute(
                "UPDATE batches SET thumbnail = NULL WHERE id = ?1",
                [batch_id],
            )?)?;
            Ok(previous)
        })?;
        if let Some(previous) = previous {
            self.delete_thumbnail_file(&previous);
        }
        Ok(())
    }

    /// Render the stored thumbnail as a data URL for the renderer, or None.
    pub fn thumbnail_data(&self, batch_id: &str) -> Result<Option<String>> {
        let Some(directory) = &self.thumbnails else {
            return Ok(None);
        };
        let name: Option<String> = self.lock()?.query_row(
            "SELECT thumbnail FROM batches WHERE id = ?1",
            [batch_id],
            |row| row.get(0),
        )?;
        let Some(name) = name else {
            return Ok(None);
        };
        if name.contains(['/', '\\']) || name.contains("..") {
            return Ok(None);
        }
        let path = directory.join(&name);
        let data = std::fs::read(&path).map_err(|_| Fault::STORAGE)?;
        Ok(Some(crate::thumbnails::data_url(&name, &data)))
    }

    fn delete_thumbnail_file(&self, name: &str) {
        if let Some(directory) = &self.thumbnails
            && !name.contains(['/', '\\'])
            && !name.contains("..")
        {
            let _ = std::fs::remove_file(directory.join(name));
        }
    }
}

pub(super) fn new_id() -> String {
    Uuid::new_v4().to_string()
}

fn exists(changed: usize) -> Result<()> {
    if changed == 0 {
        Err(Fault::NOT_FOUND)
    } else {
        Ok(())
    }
}

fn batch(conn: &Connection, id: &str) -> Result<Batch> {
    Ok(conn.query_row(
        &format!("SELECT {BATCH_COLUMNS} FROM batches b WHERE b.id = ?1"),
        [id],
        batch_from_row,
    )?)
}

fn batch_from_row(row: &Row<'_>) -> rusqlite::Result<Batch> {
    Ok(Batch {
        id: row.get(0)?,
        name: row.get(1)?,
        updated_at: row.get(2)?,
        thumbnail: row.get(3)?,
        item_count: row.get(4)?,
        completed_count: row.get(5)?,
    })
}

fn item(conn: &Connection, id: &str) -> Result<Item> {
    Ok(conn.query_row(
        &format!("SELECT {ITEM_COLUMNS} FROM items WHERE id = ?1"),
        [id],
        item_from_row,
    )?)
}

fn item_from_row(row: &Row<'_>) -> rusqlite::Result<Item> {
    Ok(Item {
        id: row.get(0)?,
        display_label: row.get(1)?,
        host: row.get(2)?,
        known_size_bytes: row.get(3)?,
        has_session: row.get(4)?,
    })
}

fn parent(conn: &Connection, id: &str) -> Result<String> {
    Ok(
        conn.query_row("SELECT batch_id FROM items WHERE id = ?1", [id], |row| {
            row.get(0)
        })?,
    )
}

fn touch(conn: &Connection, batch_id: &str) -> Result<()> {
    exists(conn.execute(
        &format!("UPDATE batches SET updated_at = {NOW} WHERE id = ?1"),
        [batch_id],
    )?)
}

fn settings(conn: &Connection) -> Result<Settings> {
    Ok(conn.query_row(
        "SELECT theme, layout, download_directory, concurrency, speed_limit, connections,
            remember_sessions, overview_layout, catch_downloads, start_with_windows, check_updates FROM settings WHERE singleton = 1",
        [],
        |row| {
            Ok(Settings {
                theme: row.get(0)?,
                layout: row.get(1)?,
                download_directory: row.get(2)?,
                concurrency: row.get(3)?,
                speed_limit: row.get::<_, Option<i64>>(4)?.map(|rate| rate as u64),
                connections: row.get(5)?,
                remember_sessions: row.get(6)?,
                overview_layout: row.get(7)?,
                catch_downloads: row.get(8)?,
                start_with_windows: row.get(9)?,
                check_updates: row.get(10)?,
            })
        },
    )?)
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn persists_an_empty_library_and_counter_across_restarts_and_deletions() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("library.sqlite3");
        let lib = Library::open(&path).unwrap();
        assert!(lib.batches().unwrap().is_empty());
        let first = lib.create_batch().unwrap();
        let second = lib.create_batch().unwrap();
        assert_eq!(first.name, "Batch 1");
        assert_eq!(second.name, "Batch 2");
        assert_ne!(first.id, second.id);
        lib.rename_batch(&second.id, "  Archives  ").unwrap();
        drop(lib);

        let lib = Library::open(&path).unwrap();
        assert_eq!(lib.detail(&second.id).unwrap().batch.name, "Archives");
        assert_eq!(lib.detail(&first.id).unwrap().batch.item_count, 0);
        lib.delete_batch(&first.id, false).unwrap();
        assert_eq!(lib.create_batch().unwrap().name, "Batch 3");
    }

    #[test]
    fn offline_save_keeps_original_url_and_order_without_contacting_a_fixture() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("library.sqlite3");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!(
            "http://{}/one.zip?token=Keep%2F+%3D#fragment",
            listener.local_addr().unwrap()
        );
        let lib = Library::open(&path).unwrap();
        let batch = lib.create_batch().unwrap();
        let first = lib
            .add_item(&batch.id, &format!(" {url} "), "", false)
            .unwrap();
        let second = lib
            .add_item(
                &batch.id,
                "https://drive.google.com/file/d/example/view",
                "Share page",
                false,
            )
            .unwrap();
        lib.rename_item(&first.id, "Archive").unwrap();
        lib.move_item(&second.id, Direction::Up).unwrap();
        lib.update_preferences(Some(Theme::Dark), Some(Layout::Grid), Some(Layout::Grid))
            .unwrap();
        drop(lib);

        let lib = Library::open(&path).unwrap();
        let detail = lib.detail(&batch.id).unwrap();
        assert_eq!(detail.batch.item_count, 2);
        assert_eq!(detail.items[0].id, second.id);
        assert_eq!(detail.items[1].display_label, "Archive");
        assert_eq!(lib.item_url(&first.id).unwrap(), url);
        assert_eq!(
            lib.settings().unwrap(),
            Settings {
                theme: Theme::Dark,
                layout: Layout::Grid,
                download_directory: None,
                concurrency: 2,
                speed_limit: None,
                connections: 8,
                remember_sessions: true,
                overview_layout: Layout::Grid,
                catch_downloads: true,
                start_with_windows: true,
                check_updates: true,
            }
        );
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn duplicate_and_delete_confirmation_do_not_change_the_other_entry() {
        let lib = Library::open(Path::new(":memory:")).unwrap();
        let first = lib.create_batch().unwrap();
        let second = lib.create_batch().unwrap();
        let url = "https://example.test/file";
        let saved = lib.add_item(&first.id, url, "Original", false).unwrap();
        assert_eq!(
            lib.add_item(&first.id, url, "New", false).unwrap_err(),
            Fault::DUPLICATE
        );
        lib.add_item(&second.id, url, "Other batch", false).unwrap();
        let duplicate = lib.add_item(&first.id, url, "Duplicate", true).unwrap();
        assert_ne!(saved.id, duplicate.id);
        assert_eq!(
            lib.delete_batch(&first.id, false),
            Err(Fault::CONFIRM_DELETE)
        );
        assert_eq!(
            lib.detail(&first.id).unwrap().items[0].display_label,
            "Original"
        );
        lib.delete_batch(&first.id, true).unwrap();
        assert_eq!(lib.item_url(&saved.id), Err(Fault::NOT_FOUND));
        assert_eq!(lib.detail(&second.id).unwrap().items.len(), 1);
    }

    #[test]
    fn upgrades_a_version_one_library_without_changing_its_saved_links() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("library.sqlite3");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("../migrations/001-library.sql"))
            .unwrap();
        conn.execute_batch(
            "INSERT INTO batches(id, name) VALUES ('batch-id', 'Archives');
             INSERT INTO items(id, batch_id, original_url, display_label, host, position)
             VALUES ('item-id', 'batch-id', 'https://example.test/archive.zip?token=keep',
                     'Archive', 'example.test', 0);
             UPDATE settings SET theme = 'dark', layout = 'grid';
             UPDATE app_metadata SET next_batch_number = 4;
             PRAGMA user_version = 1;",
        )
        .unwrap();
        drop(conn);

        let library = Library::open(&path).unwrap();
        let detail = library.detail("batch-id").unwrap();
        assert_eq!(detail.batch.name, "Archives");
        assert_eq!(detail.batch.completed_count, 0);
        assert_eq!(detail.items[0].display_label, "Archive");
        assert_eq!(
            library.item_url("item-id").unwrap(),
            "https://example.test/archive.zip?token=keep"
        );
        assert_eq!(
            library.settings().unwrap(),
            Settings {
                theme: Theme::Dark,
                layout: Layout::Grid,
                download_directory: None,
                concurrency: 2,
                speed_limit: None,
                connections: 8,
                remember_sessions: true,
                overview_layout: Layout::List,
                catch_downloads: true,
                start_with_windows: true,
                check_updates: true,
            }
        );
        assert_eq!(library.create_batch().unwrap().name, "Batch 4");
    }

    #[test]
    fn hidden_inbox_is_excluded_and_does_not_consume_the_batch_counter() {
        let lib = Library::open(Path::new(":memory:")).unwrap();
        assert_eq!(lib.next_batch_name().unwrap(), "Batch 1");
        let named = lib.create_named_batch(Some("  Media  ")).unwrap();
        assert_eq!(named.name, "Media");
        assert_eq!(lib.next_batch_name().unwrap(), "Batch 2");
        assert_eq!(lib.create_named_batch(Some("   ")).unwrap().name, "Batch 2");
        let automatic = lib.create_named_batch(None).unwrap();
        assert_eq!(automatic.name, "Batch 3");
        assert_eq!(lib.next_batch_name().unwrap(), "Batch 4");

        let first = lib
            .inbox_item("https://example.test/file.zip", "file.zip")
            .unwrap();
        let second = lib
            .inbox_item("https://example.test/file.zip", "file.zip")
            .unwrap();
        assert_ne!(first, second);
        assert!(
            lib.batches()
                .unwrap()
                .iter()
                .all(|batch| batch.name != "Browser downloads")
        );
        assert_eq!(lib.next_batch_name().unwrap(), "Batch 4");
        assert_eq!(lib.create_batch().unwrap().name, "Batch 4");
        let conn = lib.lock().unwrap();
        let inbox_count: i64 = conn
            .query_row(
                "SELECT count(*) FROM batches WHERE hidden = 1 AND name = 'Browser downloads'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let item_count: i64 = conn.query_row(
            "SELECT count(*) FROM items WHERE batch_id IN (SELECT id FROM batches WHERE hidden = 1)",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(inbox_count, 1);
        assert_eq!(item_count, 2);
    }

    #[test]
    fn upgrades_a_version_five_library_with_catching_enabled() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("library.sqlite3");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("../migrations/001-library.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../migrations/002-transfers.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../migrations/003-browser.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../migrations/004-speed-limit.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../migrations/005-power.sql"))
            .unwrap();
        conn.execute_batch(
            "INSERT INTO batches(id, name) VALUES ('batch-id', 'Archives');
             PRAGMA user_version = 5;",
        )
        .unwrap();
        drop(conn);

        let library = Library::open(&path).unwrap();
        let settings = library.settings().unwrap();
        assert!(settings.catch_downloads);
        assert!(settings.start_with_windows);
        assert!(settings.check_updates);
        assert!(
            !library
                .update_start_with_windows(false)
                .unwrap()
                .start_with_windows
        );
        assert!(!library.update_check_updates(false).unwrap().check_updates);
        assert!(
            library
                .update_start_with_windows(true)
                .unwrap()
                .start_with_windows
        );
        assert!(library.update_check_updates(true).unwrap().check_updates);
        let hidden: i64 = library
            .lock()
            .unwrap()
            .query_row(
                "SELECT hidden FROM batches WHERE id = 'batch-id'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(hidden, 0);
        assert_eq!(library.detail("batch-id").unwrap().batch.name, "Archives");
    }

    #[test]
    fn rejects_a_newer_schema_without_changing_it() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("library.sqlite3");
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        assert!(matches!(Library::open(&path), Err(Fault::NEWER_LIBRARY)));
        assert_eq!(
            conn.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
                .unwrap(),
            SCHEMA_VERSION + 1
        );
    }

    #[test]
    fn thumbnails_store_validate_replace_and_follow_batch_deletion() {
        let temp = tempfile::tempdir().unwrap();
        let library = Library::open(&temp.path().join("library.sqlite3")).unwrap();
        let directory = temp.path().join("thumbnails");
        let batch = library.create_batch().unwrap();

        // A real image is stored and its key lands on the batch.
        let source = temp.path().join("cover.png");
        std::fs::write(&source, b"\x89PNG\r\n\x1a\nrest-of-image").unwrap();
        let name = library.save_thumbnail(&batch.id, &source).unwrap();
        assert!(directory.join(&name).is_file());
        assert_eq!(
            library
                .detail(&batch.id)
                .unwrap()
                .batch
                .thumbnail
                .as_deref(),
            Some(name.as_str())
        );
        let data = library.thumbnail_data(&batch.id).unwrap().unwrap();
        assert!(data.starts_with("data:image/png;base64,"));

        // Replacing removes the previous file.
        let jpeg = temp.path().join("cover.jpg");
        std::fs::write(&jpeg, b"\xff\xd8\xff\xe0jpeg-bytes").unwrap();
        let replacement = library.save_thumbnail(&batch.id, &jpeg).unwrap();
        assert_ne!(name, replacement);
        assert!(!directory.join(&name).exists());
        assert!(directory.join(&replacement).is_file());

        // Non-images and oversized files are rejected without touching state.
        let bogus = temp.path().join("nope.png");
        std::fs::write(&bogus, b"not an image").unwrap();
        assert!(library.save_thumbnail(&batch.id, &bogus).is_err());
        let huge = temp.path().join("huge.png");
        std::fs::write(&huge, vec![0x89u8; 9 * 1024 * 1024]).unwrap();
        assert!(library.save_thumbnail(&batch.id, &huge).is_err());
        assert_eq!(
            library
                .detail(&batch.id)
                .unwrap()
                .batch
                .thumbnail
                .as_deref(),
            Some(replacement.as_str())
        );

        // Deleting the batch removes the stored thumbnail file.
        library.delete_batch(&batch.id, true).unwrap();
        assert!(!directory.join(&replacement).exists());
    }
}
