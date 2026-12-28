CREATE TABLE drives (
    id INTEGER PRIMARY KEY,
    volume_serial INTEGER NOT NULL UNIQUE,
    label TEXT NOT NULL DEFAULT ''
);
CREATE TABLE folders (
    id INTEGER PRIMARY KEY,
    drive_id INTEGER NOT NULL REFERENCES drives(id),
    path TEXT NOT NULL COLLATE NOCASE,
    added_at INTEGER NOT NULL,
    UNIQUE (drive_id, path)
);
CREATE TABLE videos (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    drive_id INTEGER NOT NULL REFERENCES drives(id),
    path TEXT NOT NULL COLLATE NOCASE,
    name TEXT NOT NULL,
    size INTEGER NOT NULL,
    modified_at INTEGER NOT NULL,
    fingerprint BLOB,
    duration INTEGER,
    width INTEGER,
    height INTEGER,
    video_codec TEXT,
    audio_codec TEXT,
    missing INTEGER NOT NULL DEFAULT 0,
    added_at INTEGER NOT NULL,
    custom_image INTEGER NOT NULL DEFAULT 0,
    thumb_failures INTEGER NOT NULL DEFAULT 0,
    UNIQUE (drive_id, path)
);
CREATE INDEX videos_move ON videos (size, fingerprint);
CREATE INDEX videos_added ON videos (added_at);
CREATE TABLE watch_state (
    video_id INTEGER PRIMARY KEY REFERENCES videos(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    last_watched_at INTEGER NOT NULL,
    finished INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE playlists (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE playlist_items (
    id INTEGER PRIMARY KEY,
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    video_id INTEGER NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL
);
CREATE INDEX playlist_items_order ON playlist_items (playlist_id, sort_order);
CREATE TABLE home_rows (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL
        CHECK (kind IN ('continue', 'recent', 'playlist', 'folder')),
    drive_id INTEGER REFERENCES drives(id),
    folder_path TEXT COLLATE NOCASE,
    playlist_id INTEGER UNIQUE REFERENCES playlists(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL,
    hidden INTEGER NOT NULL DEFAULT 0,
    UNIQUE (drive_id, folder_path)
);
CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
INSERT INTO home_rows (kind, sort_order) VALUES ('continue', 0), ('recent', 1);
