use rusqlite::{Connection, Result};
use r2d2::Pool;
use r2d2_sqlite::SqliteConnectionManager;
use std::path::Path;
use crate::models::{Show, Episode};
use crate::models::episode::MediaType;

pub type DbPool = Pool<SqliteConnectionManager>;
const MIGRATION_001: &str = include_str!("../../migrations/001_initial.sql");

pub fn init_database<P: AsRef<Path>>(db_path: P) -> Result<Connection> {
    let conn = Connection::open(db_path)?;
    conn.execute_batch(MIGRATION_001)?;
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
}

#[derive(Debug, Clone)]
pub struct WatchProgressData {
    pub position_seconds: i32,
    pub completed: bool,
    pub rating: Option<i32>,
    pub last_watched_at: i64,
}

pub struct WatchProgressRepository<'a> { conn: &'a Connection }
impl<'a> WatchProgressRepository<'a> {
    pub fn new(conn: &'a Connection) -> Self { Self { conn } }

    pub fn save_progress(&self, episode_id: i64, position_seconds: i32, completed: bool) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO watch_progress (episode_id, position_seconds, completed, last_watched_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(episode_id) DO UPDATE SET
             position_seconds=excluded.position_seconds, completed=excluded.completed,
             last_watched_at=excluded.last_watched_at, watch_count=watch_count+1",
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
            "SELECT position_seconds, completed, rating, last_watched_at FROM watch_progress WHERE episode_id = ?1",
            [episode_id],
            |row| Ok(WatchProgressData {
                position_seconds: row.get(0)?, completed: row.get(1)?,
                rating: row.get(2)?, last_watched_at: row.get(3)?,
            }),
        );
        match result {
            Ok(p) => Ok(Some(p)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn mark_watched(&self, episode_id: i64) -> Result<()> {
        self.save_progress(episode_id, 0, true)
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
                    (episode_id, position_seconds, completed, last_watched_at, rating)
                 VALUES (?1, 0, 1, ?2, ?3)
                 ON CONFLICT(episode_id) DO UPDATE SET
                    completed = 1,
                    last_watched_at = excluded.last_watched_at,
                    rating = COALESCE(excluded.rating, rating)",
                rusqlite::params![ep_id, now, rating],
            )?;
        }
        Ok(())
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
        assert!(count >= 4);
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
}
