ALTER TABLE settings ADD COLUMN speed_limit INTEGER
    CHECK(speed_limit IS NULL OR speed_limit BETWEEN 16384 AND 1073741824);
