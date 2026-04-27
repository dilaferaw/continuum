use std::path::{Path, PathBuf};
use std::time::SystemTime;
use walkdir::WalkDir;
use anyhow::Result;
use rusqlite::Connection;
use crate::database::{ScanCacheRepository, ScanCacheEntry, ShowRepository, EpisodeRepository};
use crate::metadata::extract_metadata;
use crate::scanner::parser::{parse_filename, VideoType};
use crate::models::Episode;

const VIDEO_EXTENSIONS: &[&str] = &["mkv", "mp4", "avi", "m4v", "mov", "wmv"];
const SKIP_DIRS: &[&str] = &[".var", ".cache", ".local/share/Trash", "temp_data", ".tmp"];

#[derive(Debug, Clone)]
pub struct VideoFile {
    pub path: PathBuf,
    pub filename: String,
    pub size: u64,
}

/// Progress events emitted during directory scanning to communicate progress updates to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanProgressEvent {
    /// Emitted once at the start of scanning with the total number of files to process.
    Total(usize),
    /// Emitted after each file is processed with current progress statistics.
    Progress {
        processed: usize,
        total: usize,
        skipped: usize,
    },
}

/// Final result of a directory scan containing statistics about the scan operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanResult {
    /// Number of files that were processed (parsed and added/updated in the database).
    pub processed: usize,
    /// Number of files that were skipped because they were unchanged since the last scan.
    pub skipped: usize,
    /// Number of files that failed to process due to errors.
    pub failed: usize,
    /// Number of database entries that were removed because their files no longer exist.
    pub removed: usize,
}

pub fn scan_directory<P: AsRef<Path>>(path: P) -> Result<Vec<VideoFile>> {
    let mut videos = Vec::new();
    for entry in WalkDir::new(path).follow_links(false).into_iter()
        .filter_entry(|e| !should_skip_dir(e.path()))
    {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() && is_video_file(path) {
            if let Some(filename) = path.file_name() {
                let metadata = std::fs::metadata(path)?;
                videos.push(VideoFile {
                    path: path.to_path_buf(),
                    filename: filename.to_string_lossy().to_string(),
                    size: metadata.len(),
                });
            }
        }
    }
    Ok(videos)
}

fn is_video_file(path: &Path) -> bool {
    if let Some(ext) = path.extension() {
        let ext_str = ext.to_string_lossy().to_lowercase();
        VIDEO_EXTENSIONS.contains(&ext_str.as_str())
    } else { false }
}

fn should_skip_dir(path: &Path) -> bool {
    let path_str = path.to_string_lossy();
    SKIP_DIRS.iter().any(|skip| path_str.contains(skip))
}

/// Extract the modification time (mtime) from a file's metadata and convert it to a Unix timestamp.
/// Returns 0 if the metadata cannot be read or the timestamp cannot be converted.
pub fn file_mtime(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .and_then(|modified| {
            modified.duration_since(SystemTime::UNIX_EPOCH)
                .map(|duration| duration.as_secs() as i64)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
        })
        .unwrap_or(0)
}

/// Scan a directory with progress reporting and incremental scanning support.
/// 
/// This function implements a two-phase approach:
/// - Phase 1: Collect all video files with stat (fast, no DB)
/// - Phase 2: For each file, check scan_cache (mtime + size match) → skip if unchanged, else process
/// 
/// The `on_progress` callback is called with progress events to communicate scan progress to the UI.
/// Returns a `ScanResult` with statistics about the scan operation.
pub fn scan_directory_with_progress<P, F>(
    path: P,
    conn: &Connection,
    on_progress: F,
) -> Result<ScanResult>
where
    P: AsRef<Path>,
    F: Fn(ScanProgressEvent),
{
    // Phase 1: Collect all video files (fast)
    let files = scan_directory(&path)?;
    let total = files.len();
    on_progress(ScanProgressEvent::Total(total));

    let cache_repo = ScanCacheRepository::new(conn);
    let show_repo = ShowRepository::new(conn);
    let ep_repo = EpisodeRepository::new(conn);

    let mut processed = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;

    // Phase 2: Process only new/changed files
    for video in &files {
        let file_path_str = video.path.to_string_lossy().to_string();
        let mtime = file_mtime(&video.path);
        let cached = cache_repo.get(&file_path_str)?;

        let needs_processing = match cached {
            None => true,
            Some(c) => c.file_size != video.size as i64 || c.modified_at != mtime,
        };

        if needs_processing {
            // Process the file: parse filename, extract metadata, upsert to DB
            match process_video_file(&video, &show_repo, &ep_repo) {
                Ok(_) => {
                    // Update scan cache after successful processing
                    cache_repo.upsert(&ScanCacheEntry {
                        file_path: file_path_str,
                        file_size: video.size as i64,
                        modified_at: mtime,
                    })?;
                }
                Err(_) => {
                    failed += 1;
                }
            }
        } else {
            skipped += 1;
        }

        processed += 1;
        on_progress(ScanProgressEvent::Progress {
            processed,
            total,
            skipped,
        });
    }

    // Remove cache entries for deleted files
    let all_paths: Vec<String> = files
        .iter()
        .map(|f| f.path.to_string_lossy().to_string())
        .collect();
    let removed = cache_repo.delete_missing(&all_paths)?;

    Ok(ScanResult {
        processed,
        skipped,
        failed,
        removed,
    })
}

/// Process a single video file: parse filename, extract metadata, and upsert to database.
fn process_video_file(
    video: &VideoFile,
    show_repo: &ShowRepository,
    ep_repo: &EpisodeRepository,
) -> Result<()> {
    if let Some(parsed) = parse_filename(&video.filename) {
        let meta = extract_metadata(&video.path).ok();
        
        match &parsed.video_type {
            VideoType::Episode { show_title, season, episode, episode_title } => {
                let show = show_repo.find_or_create(show_title)?;
                let mut ep = Episode::new_episode(
                    show.id.unwrap(),
                    *season,
                    *episode,
                    video.path.to_string_lossy().to_string(),
                );
                
                if let Some(ref m) = meta {
                    ep.duration_seconds = m.duration_seconds;
                    ep.resolution_width = m.resolution_width;
                    ep.resolution_height = m.resolution_height;
                    ep.video_codec = m.video_codec.clone();
                    ep.file_size = m.file_size;
                    ep.quality = parsed.quality.clone().or_else(|| m.quality_label());
                }
                
                ep.title = episode_title.clone();
                ep.source_tag = parsed.source.clone();
                ep_repo.upsert(&ep)?;
            }
            VideoType::Movie { title } => {
                let show = show_repo.find_or_create(title)?;
                let mut ep = Episode::new_movie(
                    show.id.unwrap(),
                    video.path.to_string_lossy().to_string(),
                );
                
                if let Some(ref m) = meta {
                    ep.duration_seconds = m.duration_seconds;
                    ep.resolution_width = m.resolution_width;
                    ep.resolution_height = m.resolution_height;
                    ep.video_codec = m.video_codec.clone();
                    ep.file_size = m.file_size;
                    ep.quality = parsed.quality.clone().or_else(|| m.quality_label());
                }
                
                ep.source_tag = parsed.source.clone();
                ep_repo.upsert(&ep)?;
            }
            _ => {}
        }
    }
    
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    
    #[test]
    fn test_is_video_file() {
        assert!(is_video_file(Path::new("test.mkv")));
        assert!(is_video_file(Path::new("test.MP4")));
        assert!(!is_video_file(Path::new("test.txt")));
    }
    
    #[test]
    fn test_should_skip_dir() {
        assert!(should_skip_dir(Path::new("/home/user/.var/app")));
        assert!(!should_skip_dir(Path::new("/home/user/Videos")));
    }
    
    #[test]
    fn test_file_mtime() {
        // Create a temporary file
        let temp_dir = std::env::temp_dir();
        let test_file = temp_dir.join("test_mtime.txt");
        
        {
            let mut file = File::create(&test_file).unwrap();
            file.write_all(b"test content").unwrap();
        }
        
        // Get mtime
        let mtime = file_mtime(&test_file);
        
        // Should be a positive Unix timestamp (after 1970)
        assert!(mtime > 0);
        
        // Should be reasonable (not in the far future)
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert!(mtime <= now);
        
        // Clean up
        std::fs::remove_file(&test_file).ok();
    }
    
    #[test]
    fn test_file_mtime_nonexistent() {
        // Non-existent file should return 0
        let mtime = file_mtime(Path::new("/nonexistent/file/path.txt"));
        assert_eq!(mtime, 0);
    }
    
    #[test]
    fn test_scan_progress_event_total() {
        let event = ScanProgressEvent::Total(100);
        match event {
            ScanProgressEvent::Total(n) => assert_eq!(n, 100),
            _ => panic!("Expected Total variant"),
        }
    }
    
    #[test]
    fn test_scan_progress_event_progress() {
        let event = ScanProgressEvent::Progress {
            processed: 50,
            total: 100,
            skipped: 10,
        };
        match event {
            ScanProgressEvent::Progress { processed, total, skipped } => {
                assert_eq!(processed, 50);
                assert_eq!(total, 100);
                assert_eq!(skipped, 10);
            }
            _ => panic!("Expected Progress variant"),
        }
    }
    
    #[test]
    fn test_scan_result_creation() {
        let result = ScanResult {
            processed: 100,
            skipped: 50,
            failed: 5,
            removed: 3,
        };
        assert_eq!(result.processed, 100);
        assert_eq!(result.skipped, 50);
        assert_eq!(result.failed, 5);
        assert_eq!(result.removed, 3);
    }
    
    #[test]
    fn test_scan_progress_event_equality() {
        let event1 = ScanProgressEvent::Total(100);
        let event2 = ScanProgressEvent::Total(100);
        let event3 = ScanProgressEvent::Total(200);
        
        assert_eq!(event1, event2);
        assert_ne!(event1, event3);
    }
    
    #[test]
    fn test_scan_result_equality() {
        let result1 = ScanResult {
            processed: 100,
            skipped: 50,
            failed: 5,
            removed: 3,
        };
        let result2 = ScanResult {
            processed: 100,
            skipped: 50,
            failed: 5,
            removed: 3,
        };
        let result3 = ScanResult {
            processed: 200,
            skipped: 50,
            failed: 5,
            removed: 3,
        };
        
        assert_eq!(result1, result2);
        assert_ne!(result1, result3);
    }
    
    #[test]
    fn test_scan_directory_with_progress_empty_dir() {
        use crate::database::init_database;
        
        // Create a temporary empty directory
        let temp_dir = std::env::temp_dir().join("continuum_test_empty");
        std::fs::create_dir_all(&temp_dir).unwrap();
        
        // Create an in-memory database
        let conn = init_database(":memory:").unwrap();
        
        let result = scan_directory_with_progress(
            &temp_dir,
            &conn,
            |_| {},
        ).unwrap();
        
        // Should have processed 0 files
        assert_eq!(result.processed, 0);
        assert_eq!(result.skipped, 0);
        assert_eq!(result.failed, 0);
        
        // Clean up
        std::fs::remove_dir_all(&temp_dir).ok();
    }
    
    #[test]
    fn test_scan_directory_with_progress_incremental() {
        use crate::database::init_database;
        use std::io::Write;
        
        // Create a temporary directory with a test video file
        let temp_dir = std::env::temp_dir().join("continuum_test_incremental");
        std::fs::create_dir_all(&temp_dir).unwrap();
        
        let test_file = temp_dir.join("Test.Show.S01E01.mkv");
        {
            let mut file = File::create(&test_file).unwrap();
            file.write_all(b"fake video content").unwrap();
        }
        
        // Create an in-memory database
        let conn = init_database(":memory:").unwrap();
        
        // First scan - should process the file
        let result1 = scan_directory_with_progress(
            &temp_dir,
            &conn,
            |_| {},
        ).unwrap();
        
        assert_eq!(result1.processed, 1);
        assert_eq!(result1.skipped, 0);
        
        // Second scan - should skip the unchanged file
        let result2 = scan_directory_with_progress(
            &temp_dir,
            &conn,
            |_| {},
        ).unwrap();
        
        assert_eq!(result2.processed, 1);
        assert_eq!(result2.skipped, 1, "File should be skipped on second scan");
        
        // Clean up
        std::fs::remove_file(&test_file).ok();
        std::fs::remove_dir_all(&temp_dir).ok();
    }
    
    /// **Validates: Requirements 1 (Scan Progress Feedback), Property P8 (Scan cache idempotence)**
    /// 
    /// This test verifies that scanning a directory twice with no file changes results in:
    /// 1. Zero database upserts on the second scan (episodes table unchanged)
    /// 2. All files marked as skipped on the second scan
    /// 3. Scan cache working correctly to avoid redundant processing
    #[test]
    fn test_scan_twice_zero_db_upserts_when_unchanged() {
        use crate::database::init_database;
        use std::io::Write;
        
        // Create a temporary directory with test video files
        let temp_dir = std::env::temp_dir().join("continuum_test_zero_upserts");
        std::fs::create_dir_all(&temp_dir).unwrap();
        
        let test_file1 = temp_dir.join("Test.Show.S01E01.mkv");
        let test_file2 = temp_dir.join("Test.Show.S01E02.mkv");
        
        {
            let mut file = File::create(&test_file1).unwrap();
            file.write_all(b"fake video content 1").unwrap();
        }
        {
            let mut file = File::create(&test_file2).unwrap();
            file.write_all(b"fake video content 2").unwrap();
        }
        
        // Create an in-memory database
        let conn = init_database(":memory:").unwrap();
        
        // First scan - should process both files
        let result1 = scan_directory_with_progress(
            &temp_dir,
            &conn,
            |_| {},
        ).unwrap();
        
        assert_eq!(result1.processed, 2, "First scan should process 2 files");
        assert_eq!(result1.skipped, 0, "First scan should skip 0 files");
        
        // Count episodes in database after first scan
        let episode_count_first: i64 = conn.query_row(
            "SELECT COUNT(*) FROM episodes",
            [],
            |row| row.get(0)
        ).unwrap();
        assert_eq!(episode_count_first, 2, "Should have 2 episodes after first scan");
        
        // Get the created_at timestamps and IDs to verify no modifications occurred
        let mut stmt = conn.prepare(
            "SELECT id, file_path, created_at FROM episodes ORDER BY id"
        ).unwrap();
        let episodes_first: Vec<(i64, String, i64)> = stmt.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        }).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
        
        // Second scan - NO FILE CHANGES
        // This should skip all files and perform ZERO database upserts
        let result2 = scan_directory_with_progress(
            &temp_dir,
            &conn,
            |_| {},
        ).unwrap();
        
        assert_eq!(result2.processed, 2, "Second scan should process 2 files (but skip them)");
        assert_eq!(result2.skipped, 2, "Second scan should skip all 2 unchanged files");
        
        // Verify ZERO DB upserts occurred - episode count should be identical
        let episode_count_second: i64 = conn.query_row(
            "SELECT COUNT(*) FROM episodes",
            [],
            |row| row.get(0)
        ).unwrap();
        assert_eq!(
            episode_count_second, 
            episode_count_first,
            "Episode count should be unchanged after second scan (zero upserts)"
        );
        
        // Verify the episodes are identical (no modifications)
        let mut stmt = conn.prepare(
            "SELECT id, file_path, created_at FROM episodes ORDER BY id"
        ).unwrap();
        let episodes_second: Vec<(i64, String, i64)> = stmt.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        }).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
        
        assert_eq!(episodes_first.len(), episodes_second.len(), "Episode count should match");
        for (ep1, ep2) in episodes_first.iter().zip(episodes_second.iter()) {
            assert_eq!(ep1.0, ep2.0, "Episode IDs should match");
            assert_eq!(ep1.1, ep2.1, "File paths should match");
            assert_eq!(ep1.2, ep2.2, "Created timestamps should match (no re-insert)");
        }
        
        // Clean up
        std::fs::remove_file(&test_file1).ok();
        std::fs::remove_file(&test_file2).ok();
        std::fs::remove_dir_all(&temp_dir).ok();
    }
    
    #[test]
    fn test_scan_directory_with_progress_file_changed() {
        use crate::database::init_database;
        use std::io::Write;
        
        // Create a temporary directory with a test video file
        let temp_dir = std::env::temp_dir().join("continuum_test_changed");
        std::fs::create_dir_all(&temp_dir).unwrap();
        
        let test_file = temp_dir.join("Test.Show.S01E01.mkv");
        {
            let mut file = File::create(&test_file).unwrap();
            file.write_all(b"fake video content").unwrap();
        }
        
        // Create an in-memory database
        let conn = init_database(":memory:").unwrap();
        
        // First scan
        let result1 = scan_directory_with_progress(
            &temp_dir,
            &conn,
            |_| {},
        ).unwrap();
        
        assert_eq!(result1.skipped, 0);
        
        // Modify the file (change size)
        {
            let mut file = File::create(&test_file).unwrap();
            file.write_all(b"fake video content with more data").unwrap();
        }
        
        // Second scan - should re-process the changed file
        let result2 = scan_directory_with_progress(
            &temp_dir,
            &conn,
            |_| {},
        ).unwrap();
        
        assert_eq!(result2.skipped, 0, "Changed file should not be skipped");
        
        // Clean up
        std::fs::remove_file(&test_file).ok();
        std::fs::remove_dir_all(&temp_dir).ok();
    }
    
    #[test]
    fn test_scan_directory_with_progress_deleted_files() {
        use crate::database::init_database;
        use std::io::Write;
        
        // Create a temporary directory with test video files
        let temp_dir = std::env::temp_dir().join("continuum_test_deleted");
        std::fs::create_dir_all(&temp_dir).unwrap();
        
        let test_file1 = temp_dir.join("Test.Show.S01E01.mkv");
        let test_file2 = temp_dir.join("Test.Show.S01E02.mkv");
        
        {
            let mut file = File::create(&test_file1).unwrap();
            file.write_all(b"fake video content 1").unwrap();
        }
        {
            let mut file = File::create(&test_file2).unwrap();
            file.write_all(b"fake video content 2").unwrap();
        }
        
        // Create an in-memory database
        let conn = init_database(":memory:").unwrap();
        
        // First scan - process both files
        let result1 = scan_directory_with_progress(
            &temp_dir,
            &conn,
            |_| {},
        ).unwrap();
        
        assert_eq!(result1.processed, 2);
        
        // Delete one file
        std::fs::remove_file(&test_file2).unwrap();
        
        // Second scan - should detect the deleted file
        let result2 = scan_directory_with_progress(
            &temp_dir,
            &conn,
            |_| {},
        ).unwrap();
        
        assert_eq!(result2.processed, 1);
        assert_eq!(result2.removed, 1, "Should remove cache entry for deleted file");
        
        // Clean up
        std::fs::remove_file(&test_file1).ok();
        std::fs::remove_dir_all(&temp_dir).ok();
    }
}
