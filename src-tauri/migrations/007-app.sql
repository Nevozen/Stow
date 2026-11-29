ALTER TABLE settings ADD COLUMN start_with_windows INTEGER NOT NULL DEFAULT 1
    CHECK(start_with_windows IN (0, 1));
ALTER TABLE settings ADD COLUMN check_updates INTEGER NOT NULL DEFAULT 1
    CHECK(check_updates IN (0, 1));
