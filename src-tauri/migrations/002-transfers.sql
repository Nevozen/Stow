CREATE TABLE download_jobs (
    id TEXT PRIMARY KEY,
    item_id TEXT REFERENCES items(id) ON DELETE SET NULL,
    label TEXT NOT NULL,
    host TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN (
        'queued', 'downloading', 'paused', 'completed', 'failed', 'canceled', 'interrupted', 'requires_browser'
    )),
    directory TEXT NOT NULL,
    filename TEXT,
    downloaded_bytes INTEGER NOT NULL DEFAULT 0 CHECK(downloaded_bytes >= 0),
    total_bytes INTEGER CHECK(total_bytes >= downloaded_bytes),
    error_code TEXT,
    error_message TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    finished_at TEXT
) STRICT;
CREATE INDEX jobs_by_item ON download_jobs(item_id);
CREATE UNIQUE INDEX one_active_job_per_item ON download_jobs(item_id)
    WHERE state IN ('queued', 'downloading', 'paused');

ALTER TABLE settings ADD COLUMN download_directory TEXT;
ALTER TABLE settings ADD COLUMN concurrency INTEGER NOT NULL DEFAULT 2 CHECK(concurrency BETWEEN 1 AND 5);
