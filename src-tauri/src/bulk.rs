use std::collections::HashSet;

use rusqlite::{Connection, params};
use serde::Serialize;

use crate::{
    fault::{Fault, Result},
    library::{Library, new_id},
    link::Link,
};

#[derive(Serialize)]
pub struct ReviewLine {
    pub line: usize,
    pub label: Option<String>,
    pub host: Option<String>,
    pub issue: Option<&'static str>,
}

#[derive(Serialize)]
pub struct BulkSaved {
    pub added: usize,
    pub skipped: usize,
}

fn existing(conn: &Connection, batch: &str) -> Result<HashSet<String>> {
    conn.query_row("SELECT 1 FROM batches WHERE id = ?1", [batch], |_| Ok(()))?;
    let mut query = conn.prepare("SELECT original_url FROM items WHERE batch_id = ?1")?;
    Ok(query
        .query_map([batch], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn check_limit(count: usize, bytes: usize) -> Result<()> {
    if count > 500 || bytes > 512 * 1024 {
        Err(Fault::new(
            "bulk_limit",
            "Paste up to 500 lines and 512 KiB at a time.",
        ))
    } else {
        Ok(())
    }
}

impl Library {
    pub fn preview_paste(&self, batch: &str, input: &str) -> Result<Vec<ReviewLine>> {
        check_limit(input.lines().count(), input.len())?;
        let conn = self.lock()?;
        let mut seen = existing(&conn, batch)?;
        input
            .lines()
            .enumerate()
            .filter(|(_, raw)| !raw.trim().is_empty())
            .map(|(index, raw)| {
                let line = index + 1;
                match Link::parse(raw) {
                    Ok(link) => Ok(ReviewLine {
                        line,
                        label: Some(link.label("")?),
                        host: Some(link.host().to_owned()),
                        issue: (!seen.insert(link.original.to_owned())).then_some("duplicate"),
                    }),
                    Err(_) => Ok(ReviewLine {
                        line,
                        label: None,
                        host: None,
                        issue: Some("invalid"),
                    }),
                }
            })
            .collect()
    }

    pub fn save_paste(&self, batch: &str, urls: &[String]) -> Result<BulkSaved> {
        check_limit(urls.len(), urls.iter().map(String::len).sum())?;
        self.write(|tx| {
            let mut seen = existing(tx, batch)?;
            let mut position: i64 = tx.query_row(
                "SELECT coalesce(max(position), -1) + 1 FROM items WHERE batch_id = ?1",
                [batch],
                |row| row.get(0),
            )?;
            let mut added = 0;
            let mut insert = tx.prepare_cached(
                "INSERT INTO items (id, batch_id, original_url, display_label, host, position)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)"
            )?;
            for input in urls {
                let Ok(link) = Link::parse(input) else { continue };
                if !seen.insert(link.original.to_owned()) { continue }
                insert.execute(params![new_id(), batch, link.original, link.label("")?, link.host(), position])?;
                position += 1;
                added += 1;
            }
            if added > 0 {
                tx.execute(
                    "UPDATE batches SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?1",
                    [batch],
                )?;
            }
            Ok(BulkSaved { added, skipped: urls.len() - added })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn paste_reviews_lines_then_revalidates_without_creating_jobs() {
        let library = Library::open(Path::new(":memory:")).unwrap();
        let batch = library.create_batch().unwrap();
        let old = "https://example.test/old.zip";
        let new = "https://example.test/new.zip?token=keep";
        library.add_item(&batch.id, old, "", false).unwrap();
        let preview = library
            .preview_paste(&batch.id, &format!("{old}\nfile:///no\n\n{new}\n{new}"))
            .unwrap();
        assert_eq!(
            preview
                .iter()
                .map(|entry| (entry.line, entry.issue))
                .collect::<Vec<_>>(),
            [
                (1, Some("duplicate")),
                (2, Some("invalid")),
                (4, None),
                (5, Some("duplicate"))
            ]
        );
        let saved = library
            .save_paste(
                &batch.id,
                &[old.into(), new.into(), new.into(), "file:///no".into()],
            )
            .unwrap();
        assert_eq!((saved.added, saved.skipped), (1, 3));
        assert_eq!(
            library.detail(&batch.id).unwrap().items[1].display_label,
            "new.zip"
        );
        assert!(library.jobs().unwrap().is_empty());
    }
}
