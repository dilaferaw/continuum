use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum MediaType {
    Episode,
    Movie,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Episode {
    pub id: Option<i64>,
    pub show_id: i64,
    pub season_number: i32,
    pub episode_number: i32,
    pub title: Option<String>,
    pub file_path: String,
    pub file_size: Option<i64>,
    pub duration_seconds: Option<i32>,
    pub resolution_width: Option<i32>,
    pub resolution_height: Option<i32>,
    pub video_codec: Option<String>,
    pub quality: Option<String>,
    pub source_tag: Option<String>,
    pub media_type: MediaType,
    pub created_at: i64,
}

impl Episode {
    pub fn new_episode(show_id: i64, season: i32, episode: i32, file_path: String) -> Self {
        Self {
            id: None, show_id, season_number: season, episode_number: episode,
            title: None, file_path, file_size: None, duration_seconds: None,
            resolution_width: None, resolution_height: None, video_codec: None,
            quality: None, source_tag: None, media_type: MediaType::Episode,
            created_at: chrono::Utc::now().timestamp(),
        }
    }

    pub fn new_movie(show_id: i64, file_path: String) -> Self {
        Self {
            id: None, show_id, season_number: 0, episode_number: 0,
            title: None, file_path, file_size: None, duration_seconds: None,
            resolution_width: None, resolution_height: None, video_codec: None,
            quality: None, source_tag: None, media_type: MediaType::Movie,
            created_at: chrono::Utc::now().timestamp(),
        }
    }

    pub fn new(show_id: i64, season: i32, episode: i32, file_path: String) -> Self {
        Self::new_episode(show_id, season, episode, file_path)
    }

    pub fn episode_code(&self) -> String {
        match self.media_type {
            MediaType::Movie => "Movie".to_string(),
            MediaType::Episode => format!("S{:02}E{:02}", self.season_number, self.episode_number),
        }
    }
}
