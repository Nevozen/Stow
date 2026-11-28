ALTER TABLE download_jobs ADD COLUMN priority INTEGER NOT NULL DEFAULT 0
    CHECK(priority IN (-1, 0, 1));
ALTER TABLE download_jobs ADD COLUMN requested_name TEXT;
ALTER TABLE settings ADD COLUMN connections INTEGER NOT NULL DEFAULT 8
    CHECK(connections BETWEEN 1 AND 16);
ALTER TABLE settings ADD COLUMN remember_sessions INTEGER NOT NULL DEFAULT 1
    CHECK(remember_sessions IN (0, 1));
ALTER TABLE settings ADD COLUMN overview_layout TEXT NOT NULL DEFAULT 'list'
    CHECK(overview_layout IN ('list', 'grid'));
ALTER TABLE batches ADD COLUMN thumbnail TEXT;

CREATE TABLE item_sessions (
    item_id TEXT PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE,
    secret BLOB NOT NULL,
    saved_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;
