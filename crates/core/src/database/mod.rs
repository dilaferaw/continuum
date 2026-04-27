use rusqlite::{Connection, Result};
use r2d2::Pool;
use r2d2_sqlite::SqliteConnectionManager;
use std::path::Path;
use crate::models::{Show, Episode};
use crate::models::episode::MediaType;

pub type DbPool = Pool<SqliteConnectionManager>;
const MIGRATION_001: &str = include_str!("../../migrations/001_initial.sql");
const MIGRATION_002: &str = include_str!("../../migrations/002_v2.sql");

/// Run a SQL migration, tolerating "duplicate column" errors from ALTER TABLE ADD COLUMN
/// so the migration is safe to re-run on an already-upgraded database.
fn run_migration_idempotent(conn: &Connection, sql: &str) -> Result<()> {
    // Split into individual statements, run ALTER TABLE ones individually
    // (to suppress duplicate-column errors), batch the rest.
    let mut batch = String::new();

    for raw in sql.split(';') {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Find the first non-comment line to detect statement type
        let first_code_line = trimmed
            .lines()
            .find(|l| !l.trim_start().starts_with("--"))
            .unwrap_or("")
            .trim_start()
            .to_ascii_uppercase();

        if first_code_line.starts_with("ALTER TABLE") {
            // Flush any accumulated batch first
            if !batch.trim().is_empty() {
                conn.execute_batch(&batch)?;
                batch.clear();
            }
            // Run ALTER TABLE individually, ignoring duplicate column errors
            match conn.execute_batch(trimmed) {
                Ok(_) => {}
                Err(rusqlite::Error::SqliteFailure(_, Some(ref msg)))
                    if msg.contains("duplicate column name") => {}
                Err(e) => return Err(e),
            }
        } else {
            batch.push_str(trimmed);
            batch.push(';');
            batch.push('\n');
        }
    }

    // Flush remaining batch
    if !batch.trim().is_empty() {
        conn.execute_batch(&batch)?;
    }

    Ok(())
}

pub fn init_database<P: AsRef<Path>>(db_path: P) -> Result<Connection> {
    let conn = Connection::open(db_path)?;
    conn.execute_batch(MIGRATION_001)?;
    run_migration_idempotent(&conn, MIGRATION_002)?;
    Ok(conn)
}

pub fn create_pool<P: AsRef<Path>>(db_path: P) -> Result<DbPool, r2d2::Error> {
    let manager = SqliteConnectionManager::file(db_path)
        .with_flags(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
            | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
            | rusqlite::OpenFlags::SQLITE_OPEN_URI
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX);
    Pool::builder().max_size(4).build(manager)
}

fn media_type_from_str(s: Option<String>) -> MediaType {
    match s.as_deref() { Some("Movie") => MediaType::Movie, _ => MediaType::Episode }
}

pub struct ShowRepository<'a> { conn: &'a Connection }
impl<'a> ShowRepository<'a> {
    pub fn new(conn: &'a Connection) -> Self { Self { conn } }

    pub fn find_or_create(&self, title: &str) -> Result<Show> {
        let normalized = crate::models::show::normalize_title(title);
        let mut stmt = self.conn.prepare(
            "SELECT id, title, normalized_title, poster_path, created_at, updated_at FROM shows WHERE normalized_title = ?1"
        )?;
        let result = stmt.query_row([&normalized], |row| Ok(Show {
            id: Some(row.get(0)?), title: row.get(1)?, normalized_title: row.get(2)?,
            poster_path: row.get(3)?, created_at: row.get(4)?, updated_at: row.get(5)?,
        }));
        match result {
            Ok(show) => Ok(show),
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                let now = chrono::Utc::now().timestamp();
                self.conn.execute(
                    "INSERT INTO shows (title, normalized_title, created_at, updated_at) VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![title, normalized, now, now],
                )?;
                Ok(Show {
                    id: Some(self.conn.last_insert_rowid()),
                    title: title.to_string(), normalized_title: normalized,
                    poster_path: None, created_at: now, updated_at: now,
                })
            }
            Err(e) => Err(e),
        }
    }

    pub fn get_all(&self) -> Result<Vec<Show>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, normalized_title, poster_path, created_at, updated_at FROM shows ORDER BY title"
        )?;
        let shows = stmt.query_map([], |row| Ok(Show {
            id: Some(row.get(0)?), title: row.get(1)?, normalized_title: row.get(2)?,
            poster_path: row.get(3)?, created_at: row.get(4)?, updated_at: row.get(5)?,
        }))?;
        shows.collect()
    }
}

pub struct EpisodeRepository<'a> { conn: &'a Connection }
impl<'a> EpisodeRepository<'a> {
    pub fn new(conn: &'a Connection) -> Self { Self { conn } }

    pub fn upsert(&self, episode: &Episode) -> Result<i64> {
        let mt = match episode.media_type { MediaType::Episode => "Episode", MediaType::Movie => "Movie" };
        self.conn.execute(
            "INSERT INTO episodes (show_id, season_number, episode_number, title, file_path,
             file_size, duration_seconds, resolution_width, resolution_height, video_codec,
             quality, source_tag, media_type, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
             ON CONFLICT(show_id, season_number, episode_number) DO UPDATE SET
             file_path=excluded.file_path, file_size=excluded.file_size,
             duration_seconds=excluded.duration_seconds, resolution_width=excluded.resolution_width,
             resolution_height=excluded.resolution_height, video_codec=excluded.video_codec,
             quality=excluded.quality, source_tag=excluded.source_tag, media_type=excluded.media_type",
            rusqlite::params![episode.show_id, episode.season_number, episode.episode_number,
                episode.title, episode.file_path, episode.file_size, episode.duration_seconds,
                episode.resolution_width, episode.resolution_height, episode.video_codec,
                episode.quality, episode.source_tag, mt, episode.created_at],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn get_by_show(&self, show_id: i64) -> Result<Vec<Episode>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, show_id, season_number, episode_number, title, file_path, file_size,
             duration_seconds, resolution_width, resolution_height, video_codec, quality,
             source_tag, media_type, created_at FROM episodes WHERE show_id = ?1
             ORDER BY season_number, episode_number"
        )?;
        let eps = stmt.query_map([show_id], |row| Ok(Episode {
            id: Some(row.get(0)?), show_id: row.get(1)?, season_number: row.get(2)?,
            episode_number: row.get(3)?, title: row.get(4)?, file_path: row.get(5)?,
            file_size: row.get(6)?, duration_seconds: row.get(7)?, resolution_width: row.get(8)?,
            resolution_height: row.get(9)?, video_codec: row.get(10)?, quality: row.get(11)?,
            source_tag: row.get(12)?, media_type: media_type_from_str(row.get(13)?),
            created_at: row.get(14)?,
        }))?;
        eps.collect()
    }

    pub fn count_by_show(&self, show_id: i64) -> Result<usize> {
        self.conn.query_row("SELECT COUNT(*) FROM episodes WHERE show_id = ?1", [show_id], |row| row.get(0))
    }

    /// Return (episode_id, file_path, duration_seconds) for all episodes that have no thumbnail_path yet.
    pub fn get_without_thumbnails(&self) -> Result<Vec<(i64, String, Option<i32>)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, file_path, duration_seconds FROM episodes WHERE thumbnail_path IS NULL"
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<i32>>(2)?))
        })?;
        rows.collect()
    }

    /// Set the thumbnail_path for an episode.
    pub fn set_thumbnail_path(&self, episode_id: i64, path: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE episodes SET thumbnail_path = ?1 WHERE id = ?2",
            rusqlite::params![path, episode_id],
        )?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct WatchProgressData {
    pub position_seconds: i32,
    pub completed: bool,
    pub rating: Option<i32>,
    pub last_watched_at: i64,
    pub first_watched_at: Option<i64>,
    pub flagged: bool,
    pub favorited: bool,
    pub file_deleted: bool,
}

/// A single completed-watch record returned by `get_history()`.
#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub show_id:          i64,
    pub show_title:       String,
    pub ep_id:            i64,
    pub ep_title:         Option<String>,
    pub season_num:       i32,
    pub ep_num:           i32,
    pub file_path:        String,
    pub duration:         Option<i32>,
    pub completed:        bool,
    pub last_watched_at:  i64,
    pub first_watched_at: Option<i64>,
    pub rating:           Option<i32>,
    pub file_deleted:     bool,
    pub is_movie:         bool,
}

pub struct WatchProgressRepository<'a> { conn: &'a Connection }
impl<'a> WatchProgressRepository<'a> {
    pub fn new(conn: &'a Connection) -> Self { Self { conn } }

    pub fn save_progress(&self, episode_id: i64, position_seconds: i32, completed: bool) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO watch_progress (episode_id, position_seconds, completed, last_watched_at, first_watched_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(episode_id) DO UPDATE SET
             position_seconds=excluded.position_seconds, completed=excluded.completed,
             last_watched_at=excluded.last_watched_at, watch_count=watch_count+1,
             first_watched_at=COALESCE(first_watched_at, excluded.first_watched_at)",
            rusqlite::params![episode_id, position_seconds, completed, now],
        )?;
        Ok(())
    }

    pub fn save_rating(&self, episode_id: i64, rating: i32) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO watch_progress (episode_id, position_seconds, completed, last_watched_at, rating)
             VALUES (?1, 0, 1, ?2, ?3)
             ON CONFLICT(episode_id) DO UPDATE SET rating=excluded.rating, last_watched_at=excluded.last_watched_at",
            rusqlite::params![episode_id, now, rating],
        )?;
        Ok(())
    }

    pub fn get_progress(&self, episode_id: i64) -> Result<Option<WatchProgressData>> {
        let result = self.conn.query_row(
            "SELECT position_seconds, completed, rating, last_watched_at,
                    first_watched_at, flagged, favorited, file_deleted
             FROM watch_progress WHERE episode_id = ?1",
            [episode_id],
            |row| Ok(WatchProgressData {
                position_seconds: row.get(0)?, completed: row.get(1)?,
                rating: row.get(2)?, last_watched_at: row.get(3)?,
                first_watched_at: row.get(4)?, flagged: row.get(5)?,
                favorited: row.get(6)?, file_deleted: row.get(7)?,
            }),
        );
        match result {
            Ok(p) => Ok(Some(p)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn mark_watched(&self, episode_id: i64) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO watch_progress (episode_id, position_seconds, completed, last_watched_at, first_watched_at)
             VALUES (?1, 0, 1, ?2, ?2)
             ON CONFLICT(episode_id) DO UPDATE SET
             completed=1, last_watched_at=excluded.last_watched_at, watch_count=watch_count+1,
             first_watched_at=COALESCE(first_watched_at, excluded.first_watched_at)",
            rusqlite::params![episode_id, now],
        )?;
        Ok(())
    }

    pub fn season_rating(&self, show_id: i64, season: i32) -> Result<Option<f64>> {
        let result: Result<f64> = self.conn.query_row(
            "SELECT AVG(wp.rating) FROM watch_progress wp JOIN episodes e ON e.id = wp.episode_id
             WHERE e.show_id = ?1 AND e.season_number = ?2 AND wp.rating IS NOT NULL",
            rusqlite::params![show_id, season], |row| row.get(0),
        );
        match result {
            Ok(avg) => Ok(Some(avg)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn show_rating(&self, show_id: i64) -> Result<Option<f64>> {
        let result: Result<f64> = self.conn.query_row(
            "SELECT AVG(wp.rating) FROM watch_progress wp JOIN episodes e ON e.id = wp.episode_id
             WHERE e.show_id = ?1 AND wp.rating IS NOT NULL",
            [show_id], |row| row.get(0),
        );
        match result {
            Ok(avg) => Ok(Some(avg)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn get_in_progress(&self) -> Result<Vec<(i64, i64, i32)>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.show_id, wp.episode_id, wp.position_seconds FROM watch_progress wp
             JOIN episodes e ON e.id = wp.episode_id
             WHERE wp.completed = 0 AND wp.position_seconds > 30
             ORDER BY wp.last_watched_at DESC"
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_,i64>(0)?, row.get::<_,i64>(1)?, row.get::<_,i32>(2)?))
        })?;
        rows.collect()
    }

    pub fn get_completed_shows(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.show_id FROM episodes e LEFT JOIN watch_progress wp ON wp.episode_id = e.id
             GROUP BY e.show_id HAVING COUNT(e.id) > 0
             AND COUNT(e.id) = SUM(CASE WHEN wp.completed = 1 THEN 1 ELSE 0 END)
             ORDER BY MAX(wp.last_watched_at) DESC"
        )?;
        let rows = stmt.query_map([], |row| row.get::<_,i64>(0))?;
        rows.collect()
    }

    pub fn get_unwatched_predecessors(
        &self, show_id: i64, season_number: i32, before_episode: i32,
    ) -> Result<Vec<(i64, i32)>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.id, e.episode_number
             FROM episodes e
             LEFT JOIN watch_progress wp ON wp.episode_id = e.id
             WHERE e.show_id = ?1
               AND e.season_number = ?2
               AND e.episode_number < ?3
               AND e.media_type = 'Episode'
               AND (wp.completed IS NULL OR wp.completed = 0)
             ORDER BY e.episode_number ASC"
        )?;
        let rows = stmt.query_map(
            rusqlite::params![show_id, season_number, before_episode],
            |row: &rusqlite::Row| Ok((row.get::<_, i64>(0)?, row.get::<_, i32>(1)?))
        )?;
        rows.collect()
    }

    pub fn mark_episodes_watched_with_rating(
        &self, episode_ids: &[i64], rating: Option<i32>,
    ) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        for &ep_id in episode_ids {
            self.conn.execute(
                "INSERT INTO watch_progress
                    (episode_id, position_seconds, completed, last_watched_at, first_watched_at, rating)
                 VALUES (?1, 0, 1, ?2, ?2, ?3)
                 ON CONFLICT(episode_id) DO UPDATE SET
                    completed = 1,
                    last_watched_at = excluded.last_watched_at,
                    rating = COALESCE(excluded.rating, rating),
                    first_watched_at = COALESCE(first_watched_at, excluded.first_watched_at)",
                rusqlite::params![ep_id, now, rating],
            )?;
        }
        Ok(())
    }

    pub fn set_flagged(&self, episode_id: i64, flagged: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE watch_progress SET flagged = ?1 WHERE episode_id = ?2",
            rusqlite::params![flagged, episode_id],
        )?;
        Ok(())
    }

    pub fn set_favorited(&self, episode_id: i64, favorited: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE watch_progress SET favorited = ?1 WHERE episode_id = ?2",
            rusqlite::params![favorited, episode_id],
        )?;
        Ok(())
    }

    pub fn set_file_deleted(&self, episode_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE watch_progress SET file_deleted = 1 WHERE episode_id = ?1",
            [episode_id],
        )?;
        Ok(())
    }

    pub fn get_favorited(&self) -> Result<Vec<(i64, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.show_id, wp.episode_id FROM watch_progress wp
             JOIN episodes e ON e.id = wp.episode_id
             WHERE wp.favorited = 1
             ORDER BY e.show_id, wp.episode_id"
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })?;
        rows.collect()
    }

    /// Return all completed watch_progress entries with episode/show details for the History panel.
    pub fn get_history(&self) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT
                e.show_id,
                s.title          AS show_title,
                wp.episode_id,
                e.title          AS ep_title,
                e.season_number,
                e.episode_number,
                e.file_path,
                e.duration_seconds,
                wp.completed,
                wp.last_watched_at,
                wp.first_watched_at,
                wp.rating,
                wp.file_deleted,
                e.media_type
             FROM watch_progress wp
             JOIN episodes e ON e.id = wp.episode_id
             JOIN shows    s ON s.id = e.show_id
             WHERE wp.completed = 1
             ORDER BY wp.last_watched_at DESC"
        )?;
        let rows = stmt.query_map([], |row| {
            let media_type_str: Option<String> = row.get(13)?;
            let is_movie = matches!(media_type_str.as_deref(), Some("Movie"));
            Ok(HistoryEntry {
                show_id:         row.get(0)?,
                show_title:      row.get(1)?,
                ep_id:           row.get(2)?,
                ep_title:        row.get(3)?,
                season_num:      row.get(4)?,
                ep_num:          row.get(5)?,
                file_path:       row.get(6)?,
                duration:        row.get(7)?,
                completed:       row.get(8)?,
                last_watched_at: row.get(9)?,
                first_watched_at: row.get(10)?,
                rating:          row.get(11)?,
                file_deleted:    row.get(12)?,
                is_movie,
            })
        })?;
        rows.collect()
    }

    /// Delete all watch_progress rows (clear history).
    pub fn clear_history(&self) -> Result<usize> {
        let deleted = self.conn.execute("DELETE FROM watch_progress", [])?;
        Ok(deleted)
    }
}

pub struct WatchSessionRepository<'a> { conn: &'a Connection }

impl<'a> WatchSessionRepository<'a> {
    pub fn new(conn: &'a Connection) -> Self { Self { conn } }

    /// Insert a new watch session for the given episode, returning the new session id.
    pub fn begin_session(&self, episode_id: i64) -> Result<i64> {
        let now = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO watch_sessions (episode_id, session_start) VALUES (?1, ?2)",
            rusqlite::params![episode_id, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Close a session: record session_end, compute duration_seconds, set completed flag.
    pub fn end_session(&self, session_id: i64, completed: bool) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        self.conn.execute(
            "UPDATE watch_sessions
             SET session_end = ?1,
                 duration_seconds = ?1 - session_start,
                 completed = ?2
             WHERE id = ?3",
            rusqlite::params![now, completed, session_id],
        )?;
        Ok(())
    }

    /// Return (iso_week_label, total_seconds) for the last `weeks` ISO weeks.
    /// Week label format: `YYYY-WNN` (e.g. `2024-W03`).
    pub fn weekly_totals(&self, weeks: u32) -> Result<Vec<(String, i64)>> {
        let cutoff = chrono::Utc::now().timestamp() - (weeks as i64) * 7 * 86400;
        let mut stmt = self.conn.prepare(
            "SELECT strftime('%Y-W%W', datetime(session_start, 'unixepoch')) AS week,
                    SUM(duration_seconds)
             FROM watch_sessions
             WHERE session_start >= ?1 AND duration_seconds IS NOT NULL
             GROUP BY week
             ORDER BY week ASC",
        )?;
        let rows = stmt.query_map(rusqlite::params![cutoff], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        rows.collect()
    }

    /// Return (yyyy-mm, total_seconds) for the last `months` calendar months.
    pub fn monthly_totals(&self, months: u32) -> Result<Vec<(String, i64)>> {
        // Approximate: 1 month ≈ 30 days
        let cutoff = chrono::Utc::now().timestamp() - (months as i64) * 30 * 86400;
        let mut stmt = self.conn.prepare(
            "SELECT strftime('%Y-%m', datetime(session_start, 'unixepoch')) AS month,
                    SUM(duration_seconds)
             FROM watch_sessions
             WHERE session_start >= ?1 AND duration_seconds IS NOT NULL
             GROUP BY month
             ORDER BY month ASC",
        )?;
        let rows = stmt.query_map(rusqlite::params![cutoff], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        rows.collect()
    }

    /// Return (show_title, total_seconds) for sessions whose session_start falls in [start, end],
    /// ordered by total descending.
    pub fn top_shows_for_period(&self, start: i64, end: i64) -> Result<Vec<(String, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.title, SUM(ws.duration_seconds) AS total
             FROM watch_sessions ws
             JOIN episodes e ON e.id = ws.episode_id
             JOIN shows s ON s.id = e.show_id
             WHERE ws.session_start BETWEEN ?1 AND ?2
               AND ws.duration_seconds IS NOT NULL
             GROUP BY s.title
             ORDER BY total DESC",
        )?;
        let rows = stmt.query_map(rusqlite::params![start, end], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        rows.collect()
    }
}

pub struct PreferencesRepository<'a> { conn: &'a Connection }

impl<'a> PreferencesRepository<'a> {
    pub fn new(conn: &'a Connection) -> Self { Self { conn } }


    pub fn get(&self, key: &str) -> Result<Option<String>> {
        let result = self.conn.query_row(
            "SELECT value FROM preferences WHERE key = ?1",
            [key],
            |row| row.get(0),
        );
        match result {
            Ok(value) => Ok(Some(value)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO preferences (key, value) VALUES (?1, ?2)",
            rusqlite::params![key, value],
        )?;
        Ok(())
    }
}

// ── ScanCacheRepository ───────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ScanCacheEntry {
    pub file_path:   String,
    pub file_size:   i64,
    pub modified_at: i64,
}

pub struct ScanCacheRepository<'a> { conn: &'a Connection }

impl<'a> ScanCacheRepository<'a> {
    pub fn new(conn: &'a Connection) -> Self { Self { conn } }

    pub fn get(&self, path: &str) -> Result<Option<ScanCacheEntry>> {
        let result = self.conn.query_row(
            "SELECT file_path, file_size, modified_at FROM scan_cache WHERE file_path = ?1",
            [path],
            |row| Ok(ScanCacheEntry {
                file_path:   row.get(0)?,
                file_size:   row.get(1)?,
                modified_at: row.get(2)?,
            }),
        );
        match result {
            Ok(entry) => Ok(Some(entry)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn upsert(&self, entry: &ScanCacheEntry) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT OR REPLACE INTO scan_cache (file_path, file_size, modified_at, last_scanned_at)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![entry.file_path, entry.file_size, entry.modified_at, now],
        )?;
        Ok(())
    }

    /// Delete all scan_cache rows whose file_path is NOT in `existing_paths`.
    /// If `existing_paths` is empty, deletes nothing and returns 0 (safe default).
    /// Returns the number of rows deleted.
    pub fn delete_missing(&self, existing_paths: &[String]) -> Result<usize> {
        if existing_paths.is_empty() {
            return Ok(0);
        }

        // Build parameterized NOT IN clause
        let placeholders: String = existing_paths
            .iter()
            .enumerate()
            .map(|(i, _)| format!("?{}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("DELETE FROM scan_cache WHERE file_path NOT IN ({})", placeholders);
        let params: Vec<&dyn rusqlite::ToSql> = existing_paths
            .iter()
            .map(|s| s as &dyn rusqlite::ToSql)
            .collect();
        let deleted = self.conn.execute(&sql, params.as_slice())?;
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_database_init() {
        let conn = init_database(":memory:").unwrap();
        let count: i32 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'", [], |row| row.get(0)
        ).unwrap();
        // v1 tables + watch_sessions, preferences, scan_cache from migration 002
        assert!(count >= 7);
    }

    #[test]
    fn test_migration_002_tables_exist() {
        let conn = init_database(":memory:").unwrap();
        for table in &["watch_sessions", "preferences", "scan_cache"] {
            let exists: i32 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                [table], |row| row.get(0),
            ).unwrap();
            assert_eq!(exists, 1, "table '{}' should exist after migration 002", table);
        }
    }

    #[test]
    fn test_migration_002_new_columns() {
        let conn = init_database(":memory:").unwrap();
        // Verify new watch_progress columns exist by inserting and reading them
        let show_repo = ShowRepository::new(&conn);
        let ep_repo = EpisodeRepository::new(&conn);
        let show = show_repo.find_or_create("Test Show").unwrap();
        let ep = crate::models::episode::Episode::new(show.id.unwrap(), 1, 1, "/test.mkv".to_string());
        let ep_id = ep_repo.upsert(&ep).unwrap();
        conn.execute(
            "INSERT INTO watch_progress (episode_id, position_seconds, completed, last_watched_at, flagged, favorited, file_deleted)
             VALUES (?1, 0, 0, 0, 1, 0, 0)",
            [ep_id],
        ).unwrap();
        let flagged: bool = conn.query_row(
            "SELECT flagged FROM watch_progress WHERE episode_id = ?1", [ep_id], |row| row.get(0),
        ).unwrap();
        assert!(flagged);
    }

    #[test]
    fn test_migration_002_idempotent() {
        // Running init_database twice on the same in-memory DB should not panic
        // (simulates re-running migration on an already-upgraded database)
        let conn = init_database(":memory:").unwrap();
        // Re-run migration 002 manually — should tolerate duplicate columns
        run_migration_idempotent(&conn, MIGRATION_002).unwrap();
    }
    #[test]
    fn test_show_repository() {
        let conn = init_database(":memory:").unwrap();
        let repo = ShowRepository::new(&conn);
        let s1 = repo.find_or_create("Breaking Bad").unwrap();
        assert_eq!(s1.title, "Breaking Bad");
        let s2 = repo.find_or_create("Breaking Bad").unwrap();
        assert_eq!(s1.id, s2.id);
    }
    #[test]
    fn test_watch_progress() {
        let conn = init_database(":memory:").unwrap();
        let show_repo = ShowRepository::new(&conn);
        let ep_repo = EpisodeRepository::new(&conn);
        let prog_repo = WatchProgressRepository::new(&conn);
        let show = show_repo.find_or_create("Test Show").unwrap();
        let ep = Episode::new(show.id.unwrap(), 1, 1, "/test.mkv".to_string());
        let id = ep_repo.upsert(&ep).unwrap();
        prog_repo.save_progress(id, 300, false).unwrap();
        let p = prog_repo.get_progress(id).unwrap().unwrap();
        assert_eq!(p.position_seconds, 300);
        assert!(!p.completed);
    }
    #[test]
    fn test_rating() {
        let conn = init_database(":memory:").unwrap();
        let show_repo = ShowRepository::new(&conn);
        let ep_repo = EpisodeRepository::new(&conn);
        let prog_repo = WatchProgressRepository::new(&conn);
        let show = show_repo.find_or_create("Test Show").unwrap();
        let ep1 = Episode::new(show.id.unwrap(), 1, 1, "/ep1.mkv".to_string());
        let ep2 = Episode::new(show.id.unwrap(), 1, 2, "/ep2.mkv".to_string());
        let id1 = ep_repo.upsert(&ep1).unwrap();
        let id2 = ep_repo.upsert(&ep2).unwrap();
        prog_repo.save_rating(id1, 8).unwrap();
        prog_repo.save_rating(id2, 6).unwrap();
        let avg = prog_repo.season_rating(show.id.unwrap(), 1).unwrap();
        assert_eq!(avg, Some(7.0));
    }
    #[test]
    fn test_movie_storage() {
        let conn = init_database(":memory:").unwrap();
        let show_repo = ShowRepository::new(&conn);
        let ep_repo = EpisodeRepository::new(&conn);
        let show = show_repo.find_or_create("Black Panther").unwrap();
        let movie = Episode::new_movie(show.id.unwrap(), "/bp.mkv".to_string());
        ep_repo.upsert(&movie).unwrap();
        let eps = ep_repo.get_by_show(show.id.unwrap()).unwrap();
        assert_eq!(eps[0].media_type, MediaType::Movie);
    }

    fn setup_episode(conn: &Connection) -> (i64, i64) {
        let show_repo = ShowRepository::new(conn);
        let ep_repo = EpisodeRepository::new(conn);
        let show = show_repo.find_or_create("Test Show").unwrap();
        let ep = Episode::new(show.id.unwrap(), 1, 1, "/test.mkv".to_string());
        let ep_id = ep_repo.upsert(&ep).unwrap();
        (show.id.unwrap(), ep_id)
    }

    #[test]
    fn test_first_watched_at_set_on_first_save() {
        let conn = init_database(":memory:").unwrap();
        let prog_repo = WatchProgressRepository::new(&conn);
        let (_, ep_id) = setup_episode(&conn);

        prog_repo.save_progress(ep_id, 100, false).unwrap();
        let p = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert!(p.first_watched_at.is_some(), "first_watched_at should be set on first save");

        let first = p.first_watched_at.unwrap();

        // Save again — first_watched_at must not change
        prog_repo.save_progress(ep_id, 200, false).unwrap();
        let p2 = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert_eq!(p2.first_watched_at, Some(first), "first_watched_at should not change on subsequent saves");
    }

    #[test]
    fn test_mark_watched_sets_first_watched_at() {
        let conn = init_database(":memory:").unwrap();
        let prog_repo = WatchProgressRepository::new(&conn);
        let (_, ep_id) = setup_episode(&conn);

        prog_repo.mark_watched(ep_id).unwrap();
        let p = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert!(p.first_watched_at.is_some());
        assert!(p.completed);

        let first = p.first_watched_at.unwrap();
        prog_repo.mark_watched(ep_id).unwrap();
        let p2 = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert_eq!(p2.first_watched_at, Some(first));
    }

    #[test]
    fn test_mark_episodes_watched_with_rating_sets_first_watched_at() {
        let conn = init_database(":memory:").unwrap();
        let prog_repo = WatchProgressRepository::new(&conn);
        let (_, ep_id) = setup_episode(&conn);

        prog_repo.mark_episodes_watched_with_rating(&[ep_id], Some(9)).unwrap();
        let p = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert!(p.first_watched_at.is_some());
        assert_eq!(p.rating, Some(9));

        let first = p.first_watched_at.unwrap();
        prog_repo.mark_episodes_watched_with_rating(&[ep_id], None).unwrap();
        let p2 = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert_eq!(p2.first_watched_at, Some(first));
    }

    #[test]
    fn test_set_flagged() {
        let conn = init_database(":memory:").unwrap();
        let prog_repo = WatchProgressRepository::new(&conn);
        let (_, ep_id) = setup_episode(&conn);

        prog_repo.save_progress(ep_id, 0, false).unwrap();
        let p = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert!(!p.flagged);

        prog_repo.set_flagged(ep_id, true).unwrap();
        let p = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert!(p.flagged);

        prog_repo.set_flagged(ep_id, false).unwrap();
        let p = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert!(!p.flagged);
    }

    #[test]
    fn test_set_favorited_and_get_favorited() {
        let conn = init_database(":memory:").unwrap();
        let show_repo = ShowRepository::new(&conn);
        let ep_repo = EpisodeRepository::new(&conn);
        let prog_repo = WatchProgressRepository::new(&conn);

        let show = show_repo.find_or_create("Fav Show").unwrap();
        let ep1 = Episode::new(show.id.unwrap(), 1, 1, "/ep1.mkv".to_string());
        let ep2 = Episode::new(show.id.unwrap(), 1, 2, "/ep2.mkv".to_string());
        let id1 = ep_repo.upsert(&ep1).unwrap();
        let id2 = ep_repo.upsert(&ep2).unwrap();

        prog_repo.save_progress(id1, 0, true).unwrap();
        prog_repo.save_progress(id2, 0, true).unwrap();

        assert!(prog_repo.get_favorited().unwrap().is_empty());

        prog_repo.set_favorited(id1, true).unwrap();
        let favs = prog_repo.get_favorited().unwrap();
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0], (show.id.unwrap(), id1));

        prog_repo.set_favorited(id2, true).unwrap();
        assert_eq!(prog_repo.get_favorited().unwrap().len(), 2);

        prog_repo.set_favorited(id1, false).unwrap();
        let favs = prog_repo.get_favorited().unwrap();
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0], (show.id.unwrap(), id2));
    }

    #[test]
    fn test_set_file_deleted() {
        let conn = init_database(":memory:").unwrap();
        let prog_repo = WatchProgressRepository::new(&conn);
        let (_, ep_id) = setup_episode(&conn);

        prog_repo.save_progress(ep_id, 0, false).unwrap();
        let p = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert!(!p.file_deleted);

        prog_repo.set_file_deleted(ep_id).unwrap();
        let p = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert!(p.file_deleted);
    }

    #[test]
    fn test_new_fields_default_values() {
        let conn = init_database(":memory:").unwrap();
        let prog_repo = WatchProgressRepository::new(&conn);
        let (_, ep_id) = setup_episode(&conn);

        prog_repo.save_progress(ep_id, 50, false).unwrap();
        let p = prog_repo.get_progress(ep_id).unwrap().unwrap();
        assert!(!p.flagged);
        assert!(!p.favorited);
        assert!(!p.file_deleted);
    }

    // ── WatchSessionRepository tests ──────────────────────────────────────────

    fn setup_show_and_episode(conn: &Connection, show_title: &str) -> (i64, i64) {
        let show_repo = ShowRepository::new(conn);
        let ep_repo = EpisodeRepository::new(conn);
        let show = show_repo.find_or_create(show_title).unwrap();
        let ep = Episode::new(show.id.unwrap(), 1, 1, "/ep.mkv".to_string());
        let ep_id = ep_repo.upsert(&ep).unwrap();
        (show.id.unwrap(), ep_id)
    }

    #[test]
    fn test_begin_session_returns_id() {
        let conn = init_database(":memory:").unwrap();
        let (_, ep_id) = setup_show_and_episode(&conn, "Show A");
        let repo = WatchSessionRepository::new(&conn);

        let sid = repo.begin_session(ep_id).unwrap();
        assert!(sid > 0);

        // A second session gets a different id
        let sid2 = repo.begin_session(ep_id).unwrap();
        assert_ne!(sid, sid2);
    }

    #[test]
    fn test_end_session_sets_duration_and_completed() {
        let conn = init_database(":memory:").unwrap();
        let (_, ep_id) = setup_show_and_episode(&conn, "Show B");
        let repo = WatchSessionRepository::new(&conn);

        let sid = repo.begin_session(ep_id).unwrap();
        // Manually backdate session_start so duration_seconds > 0
        conn.execute(
            "UPDATE watch_sessions SET session_start = session_start - 120 WHERE id = ?1",
            [sid],
        ).unwrap();

        repo.end_session(sid, true).unwrap();

        let (duration, completed): (i64, bool) = conn.query_row(
            "SELECT duration_seconds, completed FROM watch_sessions WHERE id = ?1",
            [sid],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();

        assert!(duration >= 120, "duration should be at least 120s, got {}", duration);
        assert!(completed);
    }

    #[test]
    fn test_end_session_not_completed() {
        let conn = init_database(":memory:").unwrap();
        let (_, ep_id) = setup_show_and_episode(&conn, "Show C");
        let repo = WatchSessionRepository::new(&conn);

        let sid = repo.begin_session(ep_id).unwrap();
        repo.end_session(sid, false).unwrap();

        let completed: bool = conn.query_row(
            "SELECT completed FROM watch_sessions WHERE id = ?1",
            [sid],
            |row| row.get(0),
        ).unwrap();
        assert!(!completed);
    }

    #[test]
    fn test_weekly_totals_empty_when_no_sessions() {
        let conn = init_database(":memory:").unwrap();
        let repo = WatchSessionRepository::new(&conn);
        let totals = repo.weekly_totals(4).unwrap();
        assert!(totals.is_empty());
    }

    #[test]
    fn test_weekly_totals_aggregates_correctly() {
        let conn = init_database(":memory:").unwrap();
        let (_, ep_id) = setup_show_and_episode(&conn, "Show D");
        let repo = WatchSessionRepository::new(&conn);
        let now = chrono::Utc::now().timestamp();

        // Insert two completed sessions in the current week
        conn.execute(
            "INSERT INTO watch_sessions (episode_id, session_start, session_end, duration_seconds, completed)
             VALUES (?1, ?2, ?3, 600, 1)",
            rusqlite::params![ep_id, now - 3600, now - 3000],
        ).unwrap();
        conn.execute(
            "INSERT INTO watch_sessions (episode_id, session_start, session_end, duration_seconds, completed)
             VALUES (?1, ?2, ?3, 400, 1)",
            rusqlite::params![ep_id, now - 2000, now - 1600],
        ).unwrap();

        let totals = repo.weekly_totals(4).unwrap();
        assert!(!totals.is_empty());
        let total_secs: i64 = totals.iter().map(|(_, s)| s).sum();
        assert_eq!(total_secs, 1000);
    }

    #[test]
    fn test_weekly_totals_excludes_old_sessions() {
        let conn = init_database(":memory:").unwrap();
        let (_, ep_id) = setup_show_and_episode(&conn, "Show E");
        let repo = WatchSessionRepository::new(&conn);
        let now = chrono::Utc::now().timestamp();

        // Session from 10 weeks ago — should be excluded when asking for last 4 weeks
        let old_start = now - 10 * 7 * 86400;
        conn.execute(
            "INSERT INTO watch_sessions (episode_id, session_start, session_end, duration_seconds, completed)
             VALUES (?1, ?2, ?3, 9999, 1)",
            rusqlite::params![ep_id, old_start, old_start + 9999],
        ).unwrap();

        let totals = repo.weekly_totals(4).unwrap();
        assert!(totals.is_empty(), "old session should be excluded");
    }

    #[test]
    fn test_monthly_totals_empty_when_no_sessions() {
        let conn = init_database(":memory:").unwrap();
        let repo = WatchSessionRepository::new(&conn);
        let totals = repo.monthly_totals(3).unwrap();
        assert!(totals.is_empty());
    }

    #[test]
    fn test_monthly_totals_aggregates_correctly() {
        let conn = init_database(":memory:").unwrap();
        let (_, ep_id) = setup_show_and_episode(&conn, "Show F");
        let repo = WatchSessionRepository::new(&conn);
        let now = chrono::Utc::now().timestamp();

        conn.execute(
            "INSERT INTO watch_sessions (episode_id, session_start, session_end, duration_seconds, completed)
             VALUES (?1, ?2, ?3, 1800, 1)",
            rusqlite::params![ep_id, now - 86400, now - 84600],
        ).unwrap();

        let totals = repo.monthly_totals(3).unwrap();
        assert!(!totals.is_empty());
        let total_secs: i64 = totals.iter().map(|(_, s)| s).sum();
        assert_eq!(total_secs, 1800);
    }

    #[test]
    fn test_monthly_totals_label_format() {
        let conn = init_database(":memory:").unwrap();
        let (_, ep_id) = setup_show_and_episode(&conn, "Show G");
        let repo = WatchSessionRepository::new(&conn);
        let now = chrono::Utc::now().timestamp();

        conn.execute(
            "INSERT INTO watch_sessions (episode_id, session_start, session_end, duration_seconds, completed)
             VALUES (?1, ?2, ?3, 100, 1)",
            rusqlite::params![ep_id, now - 3600, now - 3500],
        ).unwrap();

        let totals = repo.monthly_totals(3).unwrap();
        assert!(!totals.is_empty());
        // Label must match YYYY-MM
        let label = &totals[0].0;
        assert_eq!(label.len(), 7, "label '{}' should be YYYY-MM", label);
        assert!(label.contains('-'), "label '{}' should contain '-'", label);
    }

    #[test]
    fn test_top_shows_for_period_empty() {
        let conn = init_database(":memory:").unwrap();
        let repo = WatchSessionRepository::new(&conn);
        let now = chrono::Utc::now().timestamp();
        let results = repo.top_shows_for_period(now - 86400, now).unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn test_top_shows_for_period_ordering() {
        let conn = init_database(":memory:").unwrap();
        let show_repo = ShowRepository::new(&conn);
        let ep_repo = EpisodeRepository::new(&conn);
        let repo = WatchSessionRepository::new(&conn);

        let show_a = show_repo.find_or_create("Alpha").unwrap();
        let show_b = show_repo.find_or_create("Beta").unwrap();
        let ep_a = Episode::new(show_a.id.unwrap(), 1, 1, "/a.mkv".to_string());
        let ep_b = Episode::new(show_b.id.unwrap(), 1, 1, "/b.mkv".to_string());
        let id_a = ep_repo.upsert(&ep_a).unwrap();
        let id_b = ep_repo.upsert(&ep_b).unwrap();

        let now = chrono::Utc::now().timestamp();
        let start = now - 86400;
        let end = now + 1;

        // Alpha: 300s, Beta: 1200s → Beta should rank first
        conn.execute(
            "INSERT INTO watch_sessions (episode_id, session_start, session_end, duration_seconds, completed)
             VALUES (?1, ?2, ?3, 300, 1)",
            rusqlite::params![id_a, now - 3600, now - 3300],
        ).unwrap();
        conn.execute(
            "INSERT INTO watch_sessions (episode_id, session_start, session_end, duration_seconds, completed)
             VALUES (?1, ?2, ?3, 1200, 1)",
            rusqlite::params![id_b, now - 7200, now - 6000],
        ).unwrap();

        let results = repo.top_shows_for_period(start, end).unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].0, "Beta");
        assert_eq!(results[0].1, 1200);
        assert_eq!(results[1].0, "Alpha");
        assert_eq!(results[1].1, 300);
    }

    #[test]
    fn test_top_shows_for_period_excludes_outside_range() {
        let conn = init_database(":memory:").unwrap();
        let (_, ep_id) = setup_show_and_episode(&conn, "Show H");
        let repo = WatchSessionRepository::new(&conn);
        let now = chrono::Utc::now().timestamp();

        // Session from 2 days ago
        let old = now - 2 * 86400;
        conn.execute(
            "INSERT INTO watch_sessions (episode_id, session_start, session_end, duration_seconds, completed)
             VALUES (?1, ?2, ?3, 500, 1)",
            rusqlite::params![ep_id, old, old + 500],
        ).unwrap();

        // Query only the last hour — should return nothing
        let results = repo.top_shows_for_period(now - 3600, now).unwrap();
        assert!(results.is_empty());
    }

    // ── PreferencesRepository tests ───────────────────────────────────────────

    #[test]
    fn test_preferences_get_missing_key() {
        let conn = init_database(":memory:").unwrap();
        let repo = PreferencesRepository::new(&conn);
        let result = repo.get("theme").unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn test_preferences_set_and_get() {
        let conn = init_database(":memory:").unwrap();
        let repo = PreferencesRepository::new(&conn);
        repo.set("theme", "dark").unwrap();
        let result = repo.get("theme").unwrap();
        assert_eq!(result, Some("dark".to_string()));
    }

    #[test]
    fn test_preferences_overwrite() {
        let conn = init_database(":memory:").unwrap();
        let repo = PreferencesRepository::new(&conn);
        repo.set("theme", "light").unwrap();
        repo.set("theme", "dark").unwrap();
        let result = repo.get("theme").unwrap();
        assert_eq!(result, Some("dark".to_string()));
    }

    #[test]
    fn test_preferences_multiple_keys() {
        let conn = init_database(":memory:").unwrap();
        let repo = PreferencesRepository::new(&conn);
        repo.set("theme", "system").unwrap();
        repo.set("layout", "grid").unwrap();
        assert_eq!(repo.get("theme").unwrap(), Some("system".to_string()));
        assert_eq!(repo.get("layout").unwrap(), Some("grid".to_string()));
    }

    // ── ScanCacheRepository tests ─────────────────────────────────────────────

    #[test]
    fn test_scan_cache_get_missing() {
        let conn = init_database(":memory:").unwrap();
        let repo = ScanCacheRepository::new(&conn);
        let result = repo.get("/nonexistent/path.mkv").unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_scan_cache_upsert_and_get() {
        let conn = init_database(":memory:").unwrap();
        let repo = ScanCacheRepository::new(&conn);
        let entry = ScanCacheEntry {
            file_path:   "/media/show/ep01.mkv".to_string(),
            file_size:   1_234_567,
            modified_at: 1_700_000_000,
        };
        repo.upsert(&entry).unwrap();
        let got = repo.get("/media/show/ep01.mkv").unwrap().unwrap();
        assert_eq!(got.file_path,   entry.file_path);
        assert_eq!(got.file_size,   entry.file_size);
        assert_eq!(got.modified_at, entry.modified_at);
    }

    #[test]
    fn test_scan_cache_upsert_updates() {
        let conn = init_database(":memory:").unwrap();
        let repo = ScanCacheRepository::new(&conn);
        let path = "/media/show/ep02.mkv".to_string();
        repo.upsert(&ScanCacheEntry { file_path: path.clone(), file_size: 100, modified_at: 1000 }).unwrap();
        repo.upsert(&ScanCacheEntry { file_path: path.clone(), file_size: 200, modified_at: 2000 }).unwrap();
        let got = repo.get(&path).unwrap().unwrap();
        assert_eq!(got.file_size,   200);
        assert_eq!(got.modified_at, 2000);
    }

    #[test]
    fn test_scan_cache_delete_missing() {
        let conn = init_database(":memory:").unwrap();
        let repo = ScanCacheRepository::new(&conn);
        let paths = vec!["/a.mkv", "/b.mkv", "/c.mkv"];
        for p in &paths {
            repo.upsert(&ScanCacheEntry { file_path: p.to_string(), file_size: 1, modified_at: 1 }).unwrap();
        }
        // Keep /a.mkv and /b.mkv — /c.mkv should be deleted
        let keep = vec!["/a.mkv".to_string(), "/b.mkv".to_string()];
        let deleted = repo.delete_missing(&keep).unwrap();
        assert_eq!(deleted, 1);
        assert!(repo.get("/a.mkv").unwrap().is_some());
        assert!(repo.get("/b.mkv").unwrap().is_some());
        assert!(repo.get("/c.mkv").unwrap().is_none());
    }

    #[test]
    fn test_scan_cache_delete_missing_empty_list() {
        let conn = init_database(":memory:").unwrap();
        let repo = ScanCacheRepository::new(&conn);
        for p in &["/x.mkv", "/y.mkv"] {
            repo.upsert(&ScanCacheEntry { file_path: p.to_string(), file_size: 1, modified_at: 1 }).unwrap();
        }
        // Empty list → safe default: delete nothing, return 0
        let deleted = repo.delete_missing(&[]).unwrap();
        assert_eq!(deleted, 0);
        assert!(repo.get("/x.mkv").unwrap().is_some());
        assert!(repo.get("/y.mkv").unwrap().is_some());
    }
}
