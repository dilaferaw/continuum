CREATE TABLE IF NOT EXISTS shows (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    normalized_title TEXT NOT NULL,
    poster_path TEXT,
    created_at INTEGER NOT NULL DEFAULT (strftime('%s', 'now')),
    updated_at INTEGER NOT NULL DEFAULT (strftime('%s', 'now'))
);
CREATE INDEX IF NOT EXISTS idx_shows_normalized ON shows(normalized_title);

CREATE TABLE IF NOT EXISTS episodes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    show_id INTEGER NOT NULL REFERENCES shows(id) ON DELETE CASCADE,
    season_number INTEGER NOT NULL,
    episode_number INTEGER NOT NULL,
    title TEXT,
    file_path TEXT NOT NULL UNIQUE,
    file_size INTEGER,
    duration_seconds INTEGER,
    resolution_width INTEGER,
    resolution_height INTEGER,
    video_codec TEXT,
    quality TEXT,
    source_tag TEXT,
    media_type TEXT NOT NULL DEFAULT 'Episode',
    created_at INTEGER NOT NULL DEFAULT (strftime('%s', 'now')),
    UNIQUE(show_id, season_number, episode_number)
);
CREATE INDEX IF NOT EXISTS idx_episodes_show ON episodes(show_id);
CREATE INDEX IF NOT EXISTS idx_episodes_season ON episodes(show_id, season_number);

CREATE TABLE IF NOT EXISTS watch_progress (
    episode_id INTEGER PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE,
    position_seconds INTEGER DEFAULT 0,
    completed BOOLEAN DEFAULT 0,
    last_watched_at INTEGER NOT NULL,
    watch_count INTEGER DEFAULT 1,
    rating INTEGER CHECK(rating >= 1 AND rating <= 10)
);
CREATE INDEX IF NOT EXISTS idx_progress_watched ON watch_progress(last_watched_at);
CREATE INDEX IF NOT EXISTS idx_progress_completed ON watch_progress(completed);

CREATE TABLE IF NOT EXISTS watch_folders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE,
    enabled BOOLEAN DEFAULT 1,
    last_scanned_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT (strftime('%s', 'now'))
);
