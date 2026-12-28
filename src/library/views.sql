-- Each time a library video was opened, for Wrapped. The history outlives the video.
CREATE TABLE views (
    id INTEGER PRIMARY KEY,
    video_id INTEGER REFERENCES videos(id) ON DELETE SET NULL,
    name TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    watched INTEGER NOT NULL,
    counted INTEGER NOT NULL,
    UNIQUE (video_id, started_at)
);
CREATE INDEX views_started ON views (started_at);
