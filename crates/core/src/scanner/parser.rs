use regex::Regex;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, PartialEq)]
pub enum VideoType {
    Episode {
        show_title: String,
        season: i32,
        episode: i32,
        episode_title: Option<String>,
    },
    Movie { title: String },
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedVideo {
    pub video_type: VideoType,
    pub year: Option<i32>,
    pub quality: Option<String>,
    pub source: Option<String>,
}

impl ParsedVideo {
    pub fn title(&self) -> &str {
        match &self.video_type {
            VideoType::Episode { show_title, .. } => show_title,
            VideoType::Movie { title } => title,
            VideoType::Unknown => "Unknown",
        }
    }
    pub fn is_episode(&self) -> bool { matches!(self.video_type, VideoType::Episode { .. }) }
    pub fn is_movie(&self) -> bool { matches!(self.video_type, VideoType::Movie { .. }) }
}

pub fn parse_filename(filename: &str) -> Option<ParsedVideo> {
    let name = strip_extension(filename).nfc().collect::<String>();
    let quality = extract_quality(&name);
    let source  = extract_source(&name);
    let year    = extract_year(&name);

    if let Some(video_type) = try_parse_episode(&name) {
        return Some(ParsedVideo { video_type, year, quality, source });
    }
    if let Some(video_type) = try_parse_movie(&name, year).or_else(|| try_parse_fallback_movie(&name)) {
        return Some(ParsedVideo { video_type, year, quality, source });
    }
    None
}

fn try_parse_episode(name: &str) -> Option<VideoType> {
    let p_standard = Regex::new(
        r"(?i)^(.*?)[\s.\-_]+S(\d{1,2})E(\d{1,2})(?:[\s.\-_]+(.+?))?$"
    ).unwrap();
    let p_x_format = Regex::new(
        r"(?i)^(.*?)[\s.\-_]+(\d{1,2})x(\d{2})(?:[\s.\-_]+(.+?))?$"
    ).unwrap();
    let p_fansub = Regex::new(
        r"(?i)^\[.+?\][\s_]+(.+?)[\s_]+-[\s_]+(\d{2,3})[\s_]*(?:\[.+?\])?$"
    ).unwrap();

    if let Some(caps) = p_standard.captures(name) {
        let raw = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let raw = remove_year_from_title(raw);
        let show_title = clean_show_title(&raw);
        if show_title.is_empty() { return None; }
        let season:  i32 = caps.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        let episode: i32 = caps.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        let episode_title = caps.get(4).map(|m| clean_episode_title(m.as_str())).filter(|s| !s.is_empty());
        return Some(VideoType::Episode { show_title, season, episode, episode_title });
    }

    if let Some(caps) = p_x_format.captures(name) {
        let raw = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let raw = remove_year_from_title(raw);
        let show_title = clean_show_title(&raw);
        if show_title.is_empty() { return None; }
        let season:  i32 = caps.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        let episode: i32 = caps.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        let episode_title = caps.get(4).map(|m| clean_episode_title(m.as_str())).filter(|s| !s.is_empty());
        return Some(VideoType::Episode { show_title, season, episode, episode_title });
    }

    if let Some(caps) = p_fansub.captures(name) {
        let raw = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let show_title = clean_show_title(raw);
        if show_title.is_empty() { return None; }
        let episode: i32 = caps.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        return Some(VideoType::Episode { show_title, season: 1, episode, episode_title: None });
    }

    None
}

fn try_parse_movie(name: &str, year: Option<i32>) -> Option<VideoType> {
    let y = year?;
    if is_episode_pattern(name) { return None; }
    let year_re = Regex::new(&format!(r"(?i)(.*?)[\s.\-_(]+{}[\s.\-_)]+.*$", y)).unwrap();
    if let Some(caps) = year_re.captures(name) {
        let raw = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let title = clean_show_title(raw);
        if title.is_empty() { return None; }
        return Some(VideoType::Movie { title });
    }
    None
}

fn try_parse_fallback_movie(name: &str) -> Option<VideoType> {
    if is_episode_pattern(name) { return None; }
    let title = clean_show_title(name);
    if title.is_empty() { return None; }
    Some(VideoType::Movie { title })
}

fn is_episode_pattern(name: &str) -> bool {
    Regex::new(r"(?i)S\d{1,2}E\d{1,2}|\d{1,2}x\d{2}").unwrap().is_match(name)
}

fn remove_year_from_title(raw: &str) -> String {
    let year_re = Regex::new(r"[\s.\-_]*(19|20)\d{2}[\s.\-_]*$").unwrap();
    year_re.replace(raw, "").to_string()
}

fn clean_show_title(raw: &str) -> String {
    let spaced = raw.replace('.', " ").replace('_', " ");
    let junk = Regex::new(
        r"(?i)\s*(720p|1080p|480p|2160p|4k|bluray|webrip|web-dl|hdtv|x264|x265|hevc|aac|dd5|10bit|6ch|h264|h265)\b.*$"
    ).unwrap();
    let cleaned = junk.replace(&spaced, "").to_string();
    let brackets = Regex::new(r"[\[\(][^\]\)]*[\]\)]").unwrap();
    let cleaned = brackets.replace_all(&cleaned, "").to_string();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
        .trim_matches(|c: char| c == '-' || c == '.' || c == '_' || c == ' ')
        .to_string()
}

fn clean_episode_title(raw: &str) -> String {
    let spaced = raw.replace('.', " ").replace('_', " ");
    let junk = Regex::new(
        r"(?i)\b(720p|1080p|480p|2160p|4k|bluray|webrip|web-dl|hdtv|x264|x265|hevc|aac|dd5|10bit|6ch)\b.*$"
    ).unwrap();
    let cleaned = junk.replace(&spaced, "").to_string();
    let brackets = Regex::new(r"[\[\(][^\]\)]*[\]\)]").unwrap();
    let cleaned = brackets.replace_all(&cleaned, "").to_string();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
        .trim_matches(|c: char| c == '-' || c == '.' || c == '_' || c == ' ')
        .to_string()
}

fn strip_extension(filename: &str) -> String {
    let extensions = [".mkv", ".mp4", ".avi", ".m4v", ".mov", ".wmv", ".flv", ".webm"];
    let lower = filename.to_lowercase();
    for ext in &extensions {
        if lower.ends_with(ext) {
            return filename[..filename.len() - ext.len()].to_string();
        }
    }
    filename.to_string()
}

fn extract_quality(name: &str) -> Option<String> {
    Regex::new(r"(?i)\b(480p|720p|1080p|2160p|4k)\b").unwrap()
        .find(name).map(|m| m.as_str().to_uppercase())
}

fn extract_source(_name: &str) -> Option<String> {
    let sources = [
        (r"(?i)\bBluRay\b", "BluRay"), (r"(?i)\bWEBRip\b", "WEBRip"),
        (r"(?i)\bWEB-DL\b", "WEB-DL"), (r"(?i)\bHDTV\b", "HDTV"),
        (r"@T4TSA|Telegram", "Telegram"), (r"(?i)\bPahe\b", "Pahe"),
        (r"(?i)\bPSA\b", "PSA"), (r"(?i)phonofilm", "Phonofilm"),
        (r"(?i)YouthTrendx", "YouthTrendx"),
    ];
    for (pattern, label) in &sources {
        if Regex::new(pattern).unwrap().is_match(_name) {
            return Some(label.to_string());
        }
    }
    None
}

fn extract_year(name: &str) -> Option<i32> {
    Regex::new(r"(?:^|[\s.\-_(])(19\d{2}|20\d{2})(?:[\s.\-_)]|$)").unwrap()
        .captures(name)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_standard_sxxexx() {
        let r = parse_filename("Adventure.Time.S01E07.720p.@T4TSA(Telegram).mkv").unwrap();
        assert!(r.is_episode());
        if let VideoType::Episode { show_title, season, episode, .. } = r.video_type {
            assert_eq!(show_title, "Adventure Time");
            assert_eq!(season, 1); assert_eq!(episode, 7);
        }
    }

    #[test]
    fn test_yugioh_with_episode_title() {
        let r = parse_filename("Yu-Gi-Oh! S05E03 187 Let the Games Begin (Part 1).mkv").unwrap();
        assert!(r.is_episode());
        if let VideoType::Episode { show_title, season, episode, .. } = r.video_type {
            assert_eq!(show_title, "Yu-Gi-Oh!"); assert_eq!(season, 5); assert_eq!(episode, 3);
        }
    }

    #[test]
    fn test_gumball_x_format_with_title() {
        let r = parse_filename("The Wonderfully Weird World of Gumball - 1x09 - The Boring.mkv").unwrap();
        assert!(r.is_episode());
        if let VideoType::Episode { show_title, season, episode, .. } = r.video_type {
            assert_eq!(show_title, "The Wonderfully Weird World of Gumball");
            assert_eq!(season, 1); assert_eq!(episode, 9);
        }
    }

    #[test]
    fn test_fansub_format() {
        let r = parse_filename("[SkewedS]_Sukeban_Deka_1_-_03_[AA5D145B].mkv").unwrap();
        assert!(r.is_episode());
        if let VideoType::Episode { show_title, season, episode, .. } = r.video_type {
            assert_eq!(show_title, "Sukeban Deka 1"); assert_eq!(season, 1); assert_eq!(episode, 3);
        }
    }

    #[test]
    fn test_vikings() {
        let r = parse_filename("Vikings.S01E01.Rites.Of.Passage.1080p.BluRay.x264.DD5.1-Pahe.mkv").unwrap();
        assert!(r.is_episode());
        if let VideoType::Episode { show_title, .. } = r.video_type {
            assert_eq!(show_title, "Vikings");
        }
    }

    #[test]
    fn test_invincible_with_year() {
        let r = parse_filename("Invincible.2021.S04E01.1080p.10bit.WEBRip.6CH.x265.HEVC-PSA.mkv").unwrap();
        assert!(r.is_episode());
        if let VideoType::Episode { show_title, .. } = r.video_type {
            assert_eq!(show_title, "Invincible");
        }
        assert_eq!(r.year, Some(2021));
    }

    #[test]
    fn test_movie_ali() {
        let r = parse_filename("Ali.2001.720p.@T4TSA-Telegram.mkv").unwrap();
        assert!(r.is_movie());
        if let VideoType::Movie { title } = r.video_type { assert_eq!(title, "Ali"); }
        assert_eq!(r.year, Some(2001));
    }

    #[test]
    fn test_movie_black_panther() {
        let r = parse_filename("Black.Panther.2018.720p.10bit.BluRay.6CH.x265.HEVC_PSA_0.mkv").unwrap();
        assert!(r.is_movie());
        if let VideoType::Movie { title } = r.video_type { assert_eq!(title, "Black Panther"); }
    }

    #[test]
    fn test_movie_underscore_format() {
        let r = parse_filename("bad_boys_1995_phonofilm.mkv").unwrap();
        assert!(r.is_movie());
        if let VideoType::Movie { title } = r.video_type { assert_eq!(title, "bad boys"); }
    }

    #[test]
    fn test_movie_marty_supreme() {
        let r = parse_filename("Marty.Supreme.2025.720p.WEBRip.x264.AAC-YouthTrendx.mkv").unwrap();
        assert!(r.is_movie());
        if let VideoType::Movie { title } = r.video_type { assert_eq!(title, "Marty Supreme"); }
    }

    #[test]
    fn test_amharic_filename() {
        let r = parse_filename("ፍቅር እስከ መቃብር.mkv").unwrap();
        assert!(r.is_movie());
        if let VideoType::Movie { title } = r.video_type { assert!(!title.is_empty()); }
    }

    #[test]
    fn test_arabic_filename() {
        let r = parse_filename("مسلسل الاختيار.mkv").unwrap();
        assert!(r.is_movie());
        if let VideoType::Movie { title } = r.video_type { assert!(!title.is_empty()); }
    }

    #[test]
    fn test_no_year_no_episode_pattern() {
        let r = parse_filename("Some Random Movie.mkv").unwrap();
        assert!(r.is_movie());
        if let VideoType::Movie { title } = r.video_type { assert_eq!(title, "Some Random Movie"); }
    }

    #[test]
    fn test_episode_takes_priority_over_fallback() {
        let r = parse_filename("Breaking Bad S01E01.mkv").unwrap();
        assert!(r.is_episode());
    }
}
