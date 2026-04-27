-- Migration 002: Continuum v2 schema additions

-- Watch sessions: records each continuous playback event for history/dashboard
CREATE TABLE IF NOT EXISTS watch_sessions (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    episode_id       INTEGER NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    session_start    INTEGER NOT NULL,
    session_end      INTEGER,
    duration_seconds INTEGER,
    completed        BOOLEAN DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_sessions_episode ON watch_sessions(episode_id);
CREATE INDEX IF NOT EXISTS idx_sessions_start   ON watch_sessions(session_start);

-- Preferences: key/value store for theme, layout, sort preferences
CREATE TABLE IF NOT EXISTS preferences (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- Incremental scan cache: tracks last-seen mtime/size to skip unchanged files
CREATE TABLE IF NOT EXISTS scan_cache (
    file_path       TEXT PRIMARY KEY,
    file_size       INTEGER NOT NULL,
    modified_at     INTEGER NOT NULL,
    last_scanned_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_scan_cache_path ON scan_cache(file_path);

-- Extend watch_progress with new tracking columns
ALTER TABLE watch_progress ADD COLUMN first_watched_at INTEGER;
ALTER TABLE watch_progress ADD COLUMN flagged          BOOLEAN DEFAULT 0;
ALTER TABLE watch_progress ADD COLUMN favorited        BOOLEAN DEFAULT 0;
ALTER TABLE watch_progress ADD COLUMN file_deleted     BOOLEAN DEFAULT 0;

-- Backfill first_watched_at for existing rows
UPDATE watch_progress SET first_watched_at = last_watched_at WHERE first_watched_at IS NULL;

-- Extend episodes with thumbnail cache path
ALTER TABLE episodes ADD COLUMN thumbnail_path TEXT;
