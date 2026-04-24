use std::path::Path;
use std::process::Command;
use serde::Deserialize;
use anyhow::{Result, Context};

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    streams: Option<Vec<FfprobeStream>>,
    format:  FfprobeFormat,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width:      Option<i32>,
    height:     Option<i32>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
    size:     Option<String>,
}

#[derive(Debug, Clone)]
pub struct VideoMetadata {
    pub duration_seconds:  Option<i32>,
    pub resolution_width:  Option<i32>,
    pub resolution_height: Option<i32>,
    pub video_codec:       Option<String>,
    pub audio_codec:       Option<String>,
    pub file_size:         Option<i64>,
}

impl VideoMetadata {
    pub fn resolution_str(&self) -> Option<String> {
        match (self.resolution_width, self.resolution_height) {
            (Some(w), Some(h)) => Some(format!("{}x{}", w, h)),
            _ => None,
        }
    }

    pub fn duration_str(&self) -> Option<String> {
        let secs = self.duration_seconds?;
        let h = secs / 3600; let m = (secs % 3600) / 60; let s = secs % 60;
        if h > 0 { Some(format!("{}h {}m", h, m)) }
        else { Some(format!("{}m {}s", m, s)) }
    }

    pub fn quality_label(&self) -> Option<String> {
        match self.resolution_height? {
            h if h >= 2160 => Some("4K".to_string()),
            h if h >= 1080 => Some("1080P".to_string()),
            h if h >= 720  => Some("720P".to_string()),
            h if h >= 480  => Some("480P".to_string()),
            _              => None,
        }
    }
}

pub fn extract_metadata<P: AsRef<Path>>(path: P) -> Result<VideoMetadata> {
    let path_str = path.as_ref().to_string_lossy().to_string();

    if let Ok(meta) = try_extract_with_streams(&path_str) { return Ok(meta); }
    if let Ok(meta) = try_extract_format_only(&path_str) { return Ok(meta); }
    anyhow::bail!("Could not extract metadata from: {}", path_str);
}

fn try_extract_with_streams(path_str: &str) -> Result<VideoMetadata> {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-analyzeduration", "100000", "-probesize", "5000000",
               "-print_format", "json", "-show_format", "-show_streams", path_str])
        .output().context("ffprobe not found")?;

    let json_str = String::from_utf8_lossy(&output.stdout);
    let json_str = json_str.trim();
    if json_str.len() < 10 || !json_str.ends_with('}') {
        anyhow::bail!("Incomplete JSON");
    }

    let probe: FfprobeOutput = serde_json::from_str(json_str)?;
    let streams = probe.streams.unwrap_or_default();
    let video_stream = streams.iter().find(|s| s.codec_type.as_deref() == Some("video"));
    let audio_stream = streams.iter().find(|s| s.codec_type.as_deref() == Some("audio"));

    Ok(VideoMetadata {
        duration_seconds:  probe.format.duration.as_deref().and_then(|d| d.parse::<f64>().ok()).map(|d| d as i32),
        resolution_width:  video_stream.and_then(|s| s.width),
        resolution_height: video_stream.and_then(|s| s.height),
        video_codec:       video_stream.and_then(|s| s.codec_name.clone()),
        audio_codec:       audio_stream.and_then(|s| s.codec_name.clone()),
        file_size:         probe.format.size.as_deref().and_then(|s| s.parse::<i64>().ok()),
    })
}

fn try_extract_format_only(path_str: &str) -> Result<VideoMetadata> {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-print_format", "json", "-show_format", path_str])
        .output().context("ffprobe not found")?;

    let json_str = String::from_utf8_lossy(&output.stdout);
    let json_str = json_str.trim();
    if json_str.len() < 10 || !json_str.ends_with('}') {
        anyhow::bail!("Incomplete JSON");
    }

    #[derive(Deserialize)]
    struct FormatOnly { format: FfprobeFormat }
    let probe: FormatOnly = serde_json::from_str(json_str)?;

    Ok(VideoMetadata {
        duration_seconds:  probe.format.duration.as_deref().and_then(|d| d.parse::<f64>().ok()).map(|d| d as i32),
        resolution_width:  None, resolution_height: None,
        video_codec:       None, audio_codec: None,
        file_size:         probe.format.size.as_deref().and_then(|s| s.parse::<i64>().ok()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_duration_str() {
        let meta = VideoMetadata {
            duration_seconds: Some(2852), resolution_width: Some(1920),
            resolution_height: Some(1080), video_codec: Some("h264".to_string()),
            audio_codec: Some("aac".to_string()), file_size: Some(1_500_000_000),
        };
        assert_eq!(meta.duration_str(), Some("47m 32s".to_string()));
        assert_eq!(meta.quality_label(), Some("1080P".to_string()));
    }
    #[test]
    fn test_quality_labels() {
        let make = |h: i32| VideoMetadata {
            duration_seconds: None, resolution_width: None, resolution_height: Some(h),
            video_codec: None, audio_codec: None, file_size: None,
        };
        assert_eq!(make(2160).quality_label(), Some("4K".to_string()));
        assert_eq!(make(1080).quality_label(), Some("1080P".to_string()));
    }
}
