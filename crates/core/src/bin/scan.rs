use tv_library_core::scanner::{scan_directory, parse_filename};
use tv_library_core::scanner::parser::VideoType;
use tv_library_core::database::{init_database, ShowRepository, EpisodeRepository};
use tv_library_core::metadata::extract_metadata;
use tv_library_core::models::Episode;
use tv_library_core::models::episode::MediaType;
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: scan <folder_path>");
        std::process::exit(1);
    }

    let scan_path = &args[1];
    let db_path = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/root".to_string()))
        .join("tv-library.db");

    println!("Scanning:  {}", scan_path);
    println!("Database:  {}", db_path.display());
    println!("{}", "-".repeat(60));

    let conn = init_database(&db_path)?;
    let show_repo = ShowRepository::new(&conn);
    let ep_repo   = EpisodeRepository::new(&conn);

    let videos = scan_directory(scan_path)?;
    println!("Found {} video files\n", videos.len());

    let mut ep_count = 0;
    let mut movie_count = 0;
    let mut failed: Vec<String> = Vec::new();

    for video in &videos {
        match parse_filename(&video.filename) {
            Some(parsed) => {
                let meta = match extract_metadata(&video.path) {
                    Ok(m) => Some(m),
                    Err(e) => {
                        println!("  WARN metadata failed for {}: {}", video.filename, e);
                        None
                    }
                };

                let duration_str = meta.as_ref().and_then(|m| m.duration_str()).unwrap_or("?".to_string());
                let resolution_str = meta.as_ref().and_then(|m| m.resolution_str()).unwrap_or("?".to_string());
                let codec_str = meta.as_ref().and_then(|m| m.video_codec.clone()).unwrap_or("?".to_string());

                match &parsed.video_type {
                    VideoType::Episode { show_title, season, episode, episode_title } => {
                        println!("[TV] {} S{:02}E{:02} | {} | {} | {}", show_title, season, episode, duration_str, resolution_str, codec_str);
                        let show = show_repo.find_or_create(show_title)?;
                        let mut ep = Episode::new_episode(show.id.unwrap(), *season, *episode, video.path.to_string_lossy().to_string());
                        if let Some(ref m) = meta {
                            ep.duration_seconds  = m.duration_seconds;
                            ep.resolution_width  = m.resolution_width;
                            ep.resolution_height = m.resolution_height;
                            ep.video_codec       = m.video_codec.clone();
                            ep.file_size         = m.file_size;
                            ep.quality = parsed.quality.clone().or_else(|| m.quality_label());
                        }
                        ep.title      = episode_title.clone();
                        ep.source_tag = parsed.source.clone();
                        ep_repo.upsert(&ep)?;
                        ep_count += 1;
                    }
                    VideoType::Movie { title } => {
                        println!("[MOVIE] {} ({}) | {} | {} | {}", title, parsed.year.map(|y| y.to_string()).unwrap_or("?".to_string()), duration_str, resolution_str, codec_str);
                        let show = show_repo.find_or_create(title)?;
                        let mut ep = Episode::new_movie(show.id.unwrap(), video.path.to_string_lossy().to_string());
                        if let Some(ref m) = meta {
                            ep.duration_seconds  = m.duration_seconds;
                            ep.resolution_width  = m.resolution_width;
                            ep.resolution_height = m.resolution_height;
                            ep.video_codec       = m.video_codec.clone();
                            ep.file_size         = m.file_size;
                            ep.quality = parsed.quality.clone().or_else(|| m.quality_label());
                        }
                        ep.source_tag = parsed.source.clone();
                        ep_repo.upsert(&ep)?;
                        movie_count += 1;
                    }
                    VideoType::Unknown => {
                        println!("[?] UNKNOWN: {}", video.filename);
                        failed.push(video.filename.clone());
                    }
                }
            }
            None => {
                println!("[X] FAILED: {}", video.filename);
                failed.push(video.filename.clone());
            }
        }
    }

    println!("\n{}", "-".repeat(60));
    println!("RESULTS:");
    println!("   TV Episodes : {}", ep_count);
    println!("   Movies      : {}", movie_count);
    println!("   Failed      : {}", failed.len());

    println!("\nTV Shows:");
    let all_shows = show_repo.get_all()?;
    for show in &all_shows {
        let episodes = ep_repo.get_by_show(show.id.unwrap())?;
        let tv_eps: Vec<_> = episodes.iter().filter(|e| matches!(e.media_type, MediaType::Episode)).collect();
        if tv_eps.is_empty() { continue; }
        println!("\n  [SHOW] {}", show.title);
        let mut seasons: std::collections::BTreeMap<i32, Vec<&Episode>> = std::collections::BTreeMap::new();
        for ep in &tv_eps { seasons.entry(ep.season_number).or_default().push(ep); }
        for (s, eps) in &seasons {
            println!("     Season {:02} : {} episode(s)", s, eps.len());
            for ep in eps {
                let dur = ep.duration_seconds.map(|d| format!("{}m", d / 60)).unwrap_or("?".to_string());
                let res = ep.quality.as_deref().unwrap_or("?");
                println!("       E{:02} | {} | {}", ep.episode_number, dur, res);
            }
        }
    }

    println!("\nMovies:");
    for show in &all_shows {
        let episodes = ep_repo.get_by_show(show.id.unwrap())?;
        for ep in &episodes {
            if matches!(ep.media_type, MediaType::Movie) {
                let dur = ep.duration_seconds.map(|d| format!("{}m", d / 60)).unwrap_or("?".to_string());
                let res = ep.quality.as_deref().unwrap_or("?");
                let codec = ep.video_codec.as_deref().unwrap_or("?");
                println!("  [MOVIE] {} | {} | {} | {}", show.title, dur, res, codec);
            }
        }
    }

    println!("\nDone! Database: {}", db_path.display());
    Ok(())
}
