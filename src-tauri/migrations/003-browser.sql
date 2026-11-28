ALTER TABLE download_jobs ADD COLUMN source TEXT NOT NULL DEFAULT 'http'
    CHECK(source IN ('http', 'browser'));
