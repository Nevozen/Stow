-- Resume checkpoints for partial downloads kept on disk. The checkpoint holds
-- the file's confirmed address, so it is encrypted like saved sessions.
CREATE TABLE download_resume (
    job_id TEXT PRIMARY KEY REFERENCES download_jobs(id) ON DELETE CASCADE,
    secret BLOB NOT NULL,
    saved_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;
