CREATE TABLE batches (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 120),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE items (
    id TEXT PRIMARY KEY,
    batch_id TEXT NOT NULL REFERENCES batches(id) ON DELETE CASCADE,
    original_url TEXT NOT NULL,
    display_label TEXT NOT NULL CHECK(length(display_label) BETWEEN 1 AND 120),
    host TEXT NOT NULL,
    position INTEGER NOT NULL CHECK(position >= 0),
    known_size_bytes INTEGER CHECK(known_size_bytes >= 0),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE(batch_id, position)
) STRICT;

CREATE TABLE settings (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    theme TEXT NOT NULL CHECK(theme IN ('system', 'light', 'dark')),
    layout TEXT NOT NULL CHECK(layout IN ('list', 'grid'))
) STRICT;
INSERT INTO settings VALUES (1, 'system', 'list');

CREATE TABLE app_metadata (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    next_batch_number INTEGER NOT NULL CHECK(next_batch_number > 0)
) STRICT;
INSERT INTO app_metadata VALUES (1, 1);
