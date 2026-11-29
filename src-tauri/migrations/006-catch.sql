ALTER TABLE settings ADD COLUMN catch_downloads INTEGER NOT NULL DEFAULT 1
    CHECK(catch_downloads IN (0, 1));
ALTER TABLE batches ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0
    CHECK(hidden IN (0, 1));
