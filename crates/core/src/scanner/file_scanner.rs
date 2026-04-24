use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use anyhow::Result;

const VIDEO_EXTENSIONS: &[&str] = &["mkv", "mp4", "avi", "m4v", "mov", "wmv"];
const SKIP_DIRS: &[&str] = &[".var", ".cache", ".local/share/Trash", "temp_data", ".tmp"];

#[derive(Debug, Clone)]
pub struct VideoFile {
    pub path: PathBuf,
    pub filename: String,
    pub size: u64,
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
