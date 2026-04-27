use gtk::prelude::*;
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tv_library_core::database::{
    init_database, ShowRepository, EpisodeRepository,
    WatchProgressRepository, WatchProgressData, WatchSessionRepository, PreferencesRepository,
};
use tv_library_core::models::episode::MediaType;
use tv_library_core::models::{Show, Episode};
use tv_library_core::scanner::{scan_directory, parse_filename, scan_directory_with_progress, ScanProgressEvent};
use tv_library_core::scanner::parser::VideoType;
use tv_library_core::metadata::extract_metadata;
use tv_library_core::playback::mpv_path::resolve_mpv;

extern crate gdk_pixbuf;

mod ui;
use ui::sidebar::{rebuild_sidebar, rebuild_sidebar_with_registry, ThumbnailRegistry};
use ui::dashboard::populate_dashboard;

fn get_db_path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/root".to_string()))
        .join("tv-library.db")
}

/// Persist a single key/value preference to the database.
fn save_pref(db_path: &PathBuf, key: &str, value: &str) {
    if let Ok(conn) = init_database(db_path) {
        let _ = PreferencesRepository::new(&conn).set(key, value);
    }
}

/// Apply a ThemePref to the libadwaita StyleManager (task 10.2).
fn apply_theme(pref: &ThemePref) {
    let scheme = match pref {
        ThemePref::System => adw::ColorScheme::Default,
        ThemePref::Light  => adw::ColorScheme::ForceLight,
        ThemePref::Dark   => adw::ColorScheme::ForceDark,
    };
    adw::StyleManager::default().set_color_scheme(scheme);
}

fn fmt_dur(secs: i32) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 { format!("{}h {}m", h, m) } else { format!("{}m {:02}s", m, s) }
}

fn read_mpv_position(watch_dir: &str) -> Option<i32> {
    let dir = std::path::Path::new(watch_dir);
    if !dir.exists() { return None; }
    let mut best: Option<(std::time::SystemTime, i32)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let modified = entry.metadata().ok()?.modified().ok()?;
        if let Ok(content) = std::fs::read_to_string(entry.path()) {
            for line in content.lines() {
                if line.starts_with("start=") {
                    if let Ok(secs) = line[6..].parse::<f64>() {
                        if best.as_ref().map(|(t, _)| modified > *t).unwrap_or(true) {
                            best = Some((modified, secs as i32));
                        }
                    }
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

#[derive(Debug)]
enum PlaybackDone {
    LikelyFinished { episode_id: i64, show_id: i64, show_title: String, position: i32, duration: i32 },
    Paused         { episode_id: i64, show_id: i64, show_title: String },
    Accidental     { episode_id: i64, show_id: i64, show_title: String },
}

#[derive(Debug)]
enum BackgroundMsg {
    ScanProgress { processed: usize, total: usize, skipped: usize },
    ScanDone,
    PlaybackDone(PlaybackDone),
    ThumbnailReady { episode_id: i64, path: PathBuf },
}

fn play_episode_async(
    file_path:  String,
    start_pos:  Option<i32>,
    episode_id: i64,
    show_id:    i64,
    show_title: String,
    duration:   i32,
    db_path:    PathBuf,
    sender:     std::sync::mpsc::SyncSender<BackgroundMsg>,
) {
    // Begin watch session before spawning the thread (task 8.1)
    let session_id: Option<i64> = init_database(&db_path).ok().and_then(|conn| {
        WatchSessionRepository::new(&conn).begin_session(episode_id).ok()
    });

    std::thread::spawn(move || {
        let watch_dir = "/tmp/continuum-mpv";
        if let Ok(entries) = std::fs::read_dir(watch_dir) {
            for entry in entries.flatten() { let _ = std::fs::remove_file(entry.path()); }
        }
        std::fs::create_dir_all(watch_dir).ok();

        let mut cmd = std::process::Command::new(resolve_mpv());
        cmd.arg(&file_path);
        cmd.arg("--save-position-on-quit");
        cmd.arg(format!("--watch-later-dir={}", watch_dir));
        if let Some(pos) = start_pos { cmd.arg(format!("--start={}", pos)); }
        if let Ok(mut child) = cmd.spawn() { let _ = child.wait(); }

        let saved_pos = read_mpv_position(watch_dir);
        let msg = match saved_pos {
            None => {
                if let Ok(conn) = init_database(&db_path) {
                    let prog = WatchProgressRepository::new(&conn);
                    let _ = prog.save_progress(episode_id, duration, true);
                    // End session as completed (task 8.2)
                    if let Some(sid) = session_id {
                        let _ = WatchSessionRepository::new(&conn).end_session(sid, true);
                    }
                }
                PlaybackDone::LikelyFinished { episode_id, show_id, show_title, position: duration, duration }
            }
            Some(pos) => {
                let pct = if duration > 0 { (pos as f64 / duration as f64 * 100.0) as i32 } else { 0 };
                let effective_start = start_pos.unwrap_or(0);
                if pct < 10 && effective_start < 30 {
                    if let Ok(conn) = init_database(&db_path) {
                        let prog = WatchProgressRepository::new(&conn);
                        let _ = prog.save_progress(episode_id, pos, false);
                        // End session as not completed (task 8.2)
                        if let Some(sid) = session_id {
                            let _ = WatchSessionRepository::new(&conn).end_session(sid, false);
                        }
                    }
                    PlaybackDone::Accidental { episode_id, show_id, show_title }
                } else if pct >= 85 {
                    if let Ok(conn) = init_database(&db_path) {
                        let prog = WatchProgressRepository::new(&conn);
                        let _ = prog.save_progress(episode_id, pos, false);
                        // End session as completed (task 8.2)
                        if let Some(sid) = session_id {
                            let _ = WatchSessionRepository::new(&conn).end_session(sid, true);
                        }
                    }
                    PlaybackDone::LikelyFinished { episode_id, show_id, show_title, position: pos, duration }
                } else {
                    if let Ok(conn) = init_database(&db_path) {
                        let prog = WatchProgressRepository::new(&conn);
                        let _ = prog.save_progress(episode_id, pos, false);
                        // End session as not completed (task 8.2)
                        if let Some(sid) = session_id {
                            let _ = WatchSessionRepository::new(&conn).end_session(sid, false);
                        }
                    }
                    PlaybackDone::Paused { episode_id, show_id, show_title }
                }
            }
        };
        let _ = sender.send(BackgroundMsg::PlaybackDone(msg));
    });
}

fn show_finish_dialog(
    window:     &adw::ApplicationWindow,
    episode_id: i64,
    position:   i32,
    duration:   i32,
    db_path:    PathBuf,
    on_done:    Rc<dyn Fn()>,
) {
    let pct = if duration > 0 { (position as f64 / duration as f64 * 100.0) as i32 } else { 100 };
    let dialog = adw::MessageDialog::new(
        Some(window),
        Some("Did you finish watching?"),
        Some(&format!("You watched {}% of this episode.\nDid you finish it?", pct)),
    );
    dialog.add_response("no",  "No, I'll finish later");
    dialog.add_response("yes", "Yes, mark as watched");
    dialog.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("yes"));

    let db  = db_path.clone();
    let win = window.clone();
    dialog.connect_response(None, move |_, resp| {
        if resp == "yes" {
            if let Ok(conn) = init_database(&db) {
                let prog = WatchProgressRepository::new(&conn);
                let _ = prog.save_progress(episode_id, duration, true);
            }
            let db2      = db.clone();
            let on_done2 = on_done.clone();
            show_rating_dialog(&win, episode_id, db2, move || { (on_done2)(); });
        } else {
            (on_done)();
        }
    });
    dialog.present();
}

fn show_rating_dialog(
    window:     &adw::ApplicationWindow,
    episode_id: i64,
    db_path:    PathBuf,
    on_done:    impl Fn() + 'static,
) {
    let dialog = adw::MessageDialog::new(Some(window), Some("How was it?"), Some("Rate from 1 to 10"));
    let rating_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    rating_box.set_halign(gtk::Align::Center);
    rating_box.set_margin_top(8);
    rating_box.set_margin_bottom(8);

    let selected: Rc<std::cell::Cell<i32>> = Rc::new(std::cell::Cell::new(0));
    let buttons: Rc<RefCell<Vec<gtk::ToggleButton>>> = Rc::new(RefCell::new(Vec::new()));
    for i in 1..=10 {
        let btn  = gtk::ToggleButton::with_label(&i.to_string());
        btn.add_css_class("circular");
        let sel  = selected.clone();
        let btns = buttons.clone();
        btn.connect_toggled(move |b| {
            if b.is_active() {
                sel.set(i);
                for other in btns.borrow().iter() { if other != b { other.set_active(false); } }
            }
        });
        buttons.borrow_mut().push(btn.clone());
        rating_box.append(&btn);
    }
    dialog.set_extra_child(Some(&rating_box));
    dialog.add_response("skip", "Skip");
    dialog.add_response("rate", "Save Rating");
    dialog.set_response_appearance("rate", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("rate"));

    let sel_ref = selected.clone();
    dialog.connect_response(None, move |_, resp| {
        if resp == "rate" {
            let r = sel_ref.get();
            if r >= 1 && r <= 10 {
                if let Ok(conn) = init_database(&db_path) {
                    let prog = WatchProgressRepository::new(&conn);
                    let _ = prog.save_rating(episode_id, r);
                }
            }
        }
        on_done();
    });
    dialog.present();
}

fn show_predecessor_rating_dialog(
    window:      &adw::ApplicationWindow,
    episode_ids: Vec<i64>,
    db_path:     Rc<PathBuf>,
    on_done:     impl Fn() + 'static,
) {
    let dialog = adw::MessageDialog::new(
        Some(window),
        Some("Rate what you've seen"),
        Some("Give an average rating for the episodes you watched (1-10)\nor skip to just mark them as watched"),
    );
    let rating_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    rating_box.set_halign(gtk::Align::Center);
    rating_box.set_margin_top(8);
    rating_box.set_margin_bottom(8);

    let selected: Rc<std::cell::Cell<i32>> = Rc::new(std::cell::Cell::new(0));
    let buttons: Rc<RefCell<Vec<gtk::ToggleButton>>> = Rc::new(RefCell::new(Vec::new()));
    for i in 1..=10 {
        let btn  = gtk::ToggleButton::with_label(&i.to_string());
        btn.add_css_class("circular");
        let sel  = selected.clone();
        let btns = buttons.clone();
        btn.connect_toggled(move |b| {
            if b.is_active() {
                sel.set(i);
                for other in btns.borrow().iter() { if other != b { other.set_active(false); } }
            }
        });
        buttons.borrow_mut().push(btn.clone());
        rating_box.append(&btn);
    }
    dialog.set_extra_child(Some(&rating_box));
    dialog.add_response("skip", "Just Mark Watched");
    dialog.add_response("rate", "Save Rating");
    dialog.set_response_appearance("rate", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("rate"));

    let sel_ref = selected.clone();
    dialog.connect_response(None, move |_, resp| {
        let rating = if resp == "rate" {
            let r = sel_ref.get();
            if r >= 1 && r <= 10 { Some(r) } else { None }
        } else { None };
        if let Ok(conn) = init_database(&*db_path) {
            let prog = WatchProgressRepository::new(&conn);
            let _ = prog.mark_episodes_watched_with_rating(&episode_ids, rating);
        }
        on_done();
    });
    dialog.present();
}

fn do_play(
    file_path:  String,
    has_prog:   bool,
    saved_pos:  i32,
    episode_id: i64,
    show_id:    i64,
    show_title: String,
    duration:   i32,
    db_path:    Rc<PathBuf>,
    window:     adw::ApplicationWindow,
    sender:     std::sync::mpsc::SyncSender<BackgroundMsg>,
) {
    if has_prog {
        let dialog = adw::MessageDialog::new(
            Some(&window),
            Some("Resume Watching?"),
            Some(&format!("You stopped at {}.\nContinue from where you left off?", fmt_dur(saved_pos))),
        );
        dialog.add_response("restart", "Start Over");
        dialog.add_response("resume",  "Resume");
        dialog.set_response_appearance("resume", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("resume"));
        let fp2   = file_path.clone();
        let db2   = db_path.clone();
        let send2 = sender.clone();
        let st2   = show_title.clone();
        dialog.connect_response(None, move |_, resp| {
            let start = if resp == "resume" { Some(saved_pos) } else { None };
            play_episode_async(fp2.clone(), start, episode_id, show_id, st2.clone(), duration, (*db2).clone(), send2.clone());
        });
        dialog.present();
    } else {
        play_episode_async(file_path, None, episode_id, show_id, show_title, duration, (*db_path).clone(), sender);
    }
}

fn check_and_play(
    file_path:    String,
    episode_id:   i64,
    episode_num:  i32,
    season_num:   i32,
    show_id:      i64,
    show_title:   String,
    duration:     i32,
    db_path:      Rc<PathBuf>,
    window:       adw::ApplicationWindow,
    sender:       std::sync::mpsc::SyncSender<BackgroundMsg>,
    has_progress: bool,
    saved_pos:    i32,
) {
    let predecessors = {
        match init_database(&*db_path) {
            Ok(conn) => {
                let prog = WatchProgressRepository::new(&conn);
                prog.get_unwatched_predecessors(show_id, season_num, episode_num).unwrap_or_default()
            }
            Err(_) => vec![],
        }
    };

    if !predecessors.is_empty() {
        let ep_list = predecessors.iter()
            .map(|(_, ep_num)| format!("  \u{2022} Episode {:02}", ep_num))
            .collect::<Vec<_>>().join("\n");
        let pred_ids: Vec<i64> = predecessors.iter().map(|(id, _)| *id).collect();
        let earliest_unwatched_ep = predecessors[0].1;

        let dialog = adw::MessageDialog::new(
            Some(&window),
            Some("Episodes not yet watched"),
            Some(&format!("You haven't watched these episodes yet:\n{}\n\nHave you already watched them?", ep_list)),
        );
        dialog.add_response("back",     "Go Back");
        dialog.add_response("in_order", "Watch In Order");
        dialog.add_response("yes",      "Yes, I Watched Them");
        dialog.set_response_appearance("yes",      adw::ResponseAppearance::Suggested);
        dialog.set_response_appearance("in_order", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("yes"));

        let db   = db_path.clone();
        let win  = window.clone();
        let send = sender.clone();
        let fp   = file_path.clone();
        let st   = show_title.clone();

        dialog.connect_response(None, move |_, resp| {
            match resp {
                "back" => {}
                "in_order" => {
                    if let Ok(conn) = init_database(&*db) {
                        let ep_repo = EpisodeRepository::new(&conn);
                        let eps = ep_repo.get_by_show(show_id).unwrap_or_default();
                        if let Some(ep) = eps.iter().find(|e| e.season_number == season_num && e.episode_number == earliest_unwatched_ep) {
                            play_episode_async(ep.file_path.clone(), None, ep.id.unwrap_or(0), show_id, st.clone(), ep.duration_seconds.unwrap_or(0), (*db).clone(), send.clone());
                        }
                    }
                }
                "yes" => {
                    let fp2   = fp.clone();
                    let db2   = db.clone();
                    let send2 = send.clone();
                    let st2   = st.clone();
                    let win2  = win.clone();
                    show_predecessor_rating_dialog(&win, pred_ids.clone(), db.clone(), move || {
                        do_play(fp2.clone(), has_progress, saved_pos, episode_id, show_id, st2.clone(), duration, db2.clone(), win2.clone(), send2.clone());
                    });
                }
                _ => {}
            }
        });
        dialog.present();
    } else {
        do_play(file_path, has_progress, saved_pos, episode_id, show_id, show_title, duration, db_path, window, sender);
    }
}

#[derive(Clone, Debug, PartialEq)]
enum ActiveView { Library, Dashboard, Favorites, History }

#[derive(Clone, Debug, PartialEq)]
enum Layout { List, Grid }

#[derive(Clone, Debug, PartialEq)]
enum MovieSort { NameAsc, NameDesc, SizeDesc, SizeAsc, DurationDesc, DurationAsc, QualityDesc, DateAdded }

#[derive(Clone, Debug, PartialEq)]
enum ThemePref { System, Light, Dark }

impl MovieSort {
    fn from_str(s: &str) -> Self {
        match s {
            "name_desc"     => MovieSort::NameDesc,
            "size_desc"     => MovieSort::SizeDesc,
            "size_asc"      => MovieSort::SizeAsc,
            "duration_desc" => MovieSort::DurationDesc,
            "duration_asc"  => MovieSort::DurationAsc,
            "quality_desc"  => MovieSort::QualityDesc,
            "date_added"    => MovieSort::DateAdded,
            _               => MovieSort::NameAsc,
        }
    }
    fn to_str(&self) -> &'static str {
        match self {
            MovieSort::NameAsc      => "name_asc",
            MovieSort::NameDesc     => "name_desc",
            MovieSort::SizeDesc     => "size_desc",
            MovieSort::SizeAsc      => "size_asc",
            MovieSort::DurationDesc => "duration_desc",
            MovieSort::DurationAsc  => "duration_asc",
            MovieSort::QualityDesc  => "quality_desc",
            MovieSort::DateAdded    => "date_added",
        }
    }
}

impl ThemePref {
    fn from_str(s: &str) -> Self {
        match s {
            "light" => ThemePref::Light,
            "dark"  => ThemePref::Dark,
            _       => ThemePref::System,
        }
    }
    fn to_str(&self) -> &'static str {
        match self {
            ThemePref::System => "system",
            ThemePref::Light  => "light",
            ThemePref::Dark   => "dark",
        }
    }
}

impl Layout {
    fn from_str(s: &str) -> Self {
        match s { "grid" => Layout::Grid, _ => Layout::List }
    }
    fn to_str(&self) -> &'static str {
        match self { Layout::List => "list", Layout::Grid => "grid" }
    }
}

#[derive(Clone)]
struct AppState {
    current_show_id:    Option<i64>,
    current_show_title: Option<String>,
    highlight_ep_id:    Option<i64>,
    // v2 additions
    active_view:        ActiveView,
    layout:             Layout,
    movie_sort:         MovieSort,
    theme:              ThemePref,
    current_session_id: Option<i64>,
}

#[derive(Clone)]
struct ShowEntry {
    show:             Show,
    is_movie:         bool,
    in_progress_ep:   Option<(i64, i32)>,
    is_fully_watched: bool,
    ep_count:         usize,
    season_count:     usize,
    duration_min:     Option<i32>,
    quality:          Option<String>,
    show_rating:      Option<f64>,
}

fn load_entries(db_path: &PathBuf) -> Vec<ShowEntry> {
    let Ok(conn) = init_database(db_path) else { return Vec::new(); };
    let show_repo = ShowRepository::new(&conn);
    let ep_repo   = EpisodeRepository::new(&conn);
    let prog_repo = WatchProgressRepository::new(&conn);

    show_repo.get_all().unwrap_or_default().iter().map(|show| {
        let eps      = ep_repo.get_by_show(show.id.unwrap()).unwrap_or_default();
        let is_movie = eps.iter().any(|e| matches!(e.media_type, MediaType::Movie));
        let seasons: std::collections::BTreeSet<i32> = eps.iter().map(|e| e.season_number).collect();
        let in_progress_ep = eps.iter().find_map(|ep| {
            let id = ep.id?;
            let p  = prog_repo.get_progress(id).ok()??;
            if !p.completed && p.position_seconds > 30 { Some((id, p.position_seconds)) } else { None }
        });
        let is_fully_watched = !eps.is_empty() && eps.iter().all(|ep| {
            ep.id.and_then(|id| prog_repo.get_progress(id).ok().flatten()).map(|p| p.completed).unwrap_or(false)
        });
        ShowEntry {
            show: show.clone(), is_movie, in_progress_ep, is_fully_watched,
            ep_count: eps.len(), season_count: seasons.len(),
            duration_min: eps.first().and_then(|e| e.duration_seconds).map(|d| d / 60),
            quality:      eps.first().and_then(|e| e.quality.clone()),
            show_rating:  prog_repo.show_rating(show.id.unwrap()).ok().flatten(),
        }
    }).collect()
}

fn populate_episode_panel(
    show_id:         i64,
    show_title:      String,
    highlight_ep_id: Option<i64>,
    episode_list:    &gtk::ListBox,
    detail_title:    &gtk::Label,
    detail_subtitle: &gtk::Label,
    db_path:         &Rc<PathBuf>,
    window:          &adw::ApplicationWindow,
    sender:          &std::sync::mpsc::SyncSender<BackgroundMsg>,
    state:           &Rc<RefCell<AppState>>,
) {
    {
        let mut s = state.borrow_mut();
        s.current_show_id    = Some(show_id);
        s.current_show_title = Some(show_title.clone());
        s.highlight_ep_id    = highlight_ep_id;
    }
    detail_title.set_text(&show_title);
    while let Some(child) = episode_list.first_child() { episode_list.remove(&child); }

    let conn      = init_database(&**db_path).unwrap();
    let ep_repo   = EpisodeRepository::new(&conn);
    let prog_repo = WatchProgressRepository::new(&conn);
    let episodes  = ep_repo.get_by_show(show_id).unwrap_or_default();

    let mut seasons: std::collections::BTreeMap<i32, Vec<Episode>> = std::collections::BTreeMap::new();
    for ep in episodes { seasons.entry(ep.season_number).or_default().push(ep); }

    let show_rating = prog_repo.show_rating(show_id).ok().flatten();
    let is_movie    = seasons.contains_key(&0);
    detail_subtitle.set_text(&if is_movie {
        match show_rating { Some(r) => format!("Movie  \u{2605}{:.1}/10", r), None => "Movie".to_string() }
    } else {
        match show_rating { Some(r) => format!("{} Season(s)  \u{2605}{:.1}/10", seasons.len(), r), None => format!("{} Season(s)", seasons.len()) }
    });

    for (season_num, eps) in &seasons {
        if *season_num > 0 {
            let hdr = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            hdr.set_margin_top(16); hdr.set_margin_bottom(4); hdr.set_margin_start(4);
            let s_lbl = gtk::Label::new(Some(&format!("Season {}", season_num)));
            s_lbl.add_css_class("title-4");
            hdr.append(&s_lbl);
            if let Ok(Some(sr)) = prog_repo.season_rating(show_id, *season_num) {
                let r_lbl = gtk::Label::new(Some(&format!("  \u{2605}{:.1}/10", sr)));
                r_lbl.add_css_class("dim-label");
                hdr.append(&r_lbl);
            }
            episode_list.append(&hdr);
        }

        for ep in eps {
            let ep_id = ep.id.unwrap_or(0);
            let prog  = prog_repo.get_progress(ep_id).ok().flatten().unwrap_or(WatchProgressData {
                position_seconds: 0,
                completed: false,
                rating: None,
                last_watched_at: 0,
                first_watched_at: None,
                flagged: false,
                favorited: false,
                file_deleted: false,
            });
            let pos       = prog.position_seconds;
            let completed = prog.completed;
            let rating    = prog.rating;
            let dur_total = ep.duration_seconds.unwrap_or(0);

            let status = if completed { "\u{2705}" } else if pos > 30 { "\u{25B6}" } else { "\u{25CB}" };
            let ep_title = match ep.media_type {
                MediaType::Movie => show_title.clone(),
                MediaType::Episode => {
                    let t = ep.title.as_deref().unwrap_or("");
                    if t.is_empty() { format!("Episode {:02}", ep.episode_number) }
                    else { format!("E{:02} \u{2013} {}", ep.episode_number, t) }
                }
            };

            let mut parts: Vec<String> = Vec::new();
            if dur_total > 0 { parts.push(fmt_dur(dur_total)); }
            if let Some(q) = &ep.quality   { parts.push(q.clone()); }
            if let Some(c) = &ep.video_codec { parts.push(c.clone()); }
            if completed { parts.push("Watched".to_string()); }
            else if pos > 30 && dur_total > 0 {
                let pct = (pos as f64 / dur_total as f64 * 100.0) as i32;
                parts.push(format!("{}%  stopped at {}", pct, fmt_dur(pos)));
            }
            if let Some(r) = rating { parts.push(format!("\u{2605}{}/10", r)); }

            let row = adw::ActionRow::builder()
                .title(&format!("{} {}", status, ep_title))
                .subtitle(&parts.join("  \u{2022}  "))
                .build();
            row.set_activatable(false);

            let should_highlight = Some(ep_id) == highlight_ep_id || (pos > 30 && !completed && highlight_ep_id.is_none());
            if should_highlight { row.add_css_class("accent"); }

            if completed && rating.is_none() {
                let rate_btn = gtk::Button::from_icon_name("starred-symbolic");
                rate_btn.set_valign(gtk::Align::Center);
                rate_btn.add_css_class("flat");
                rate_btn.set_tooltip_text(Some("Rate this"));
                let win_r  = window.clone();
                let db_r   = db_path.clone();
                let ep_l_r = episode_list.clone();
                let dt_r   = detail_title.clone();
                let ds_r   = detail_subtitle.clone();
                let win_r2 = window.clone();
                let st_r   = show_title.clone();
                let send_r = sender.clone();
                let state_r = state.clone();
                rate_btn.connect_clicked(move |_| {
                    let ep_l  = ep_l_r.clone(); let dt = dt_r.clone(); let ds = ds_r.clone();
                    let db    = db_r.clone();   let win = win_r2.clone();
                    let st    = st_r.clone();   let send = send_r.clone(); let state = state_r.clone();
                    show_rating_dialog(&win_r, ep_id, (*db_r).clone(), move || {
                        populate_episode_panel(show_id, st.clone(), Some(ep_id), &ep_l, &dt, &ds, &db, &win, &send, &state);
                    });
                });
                row.add_suffix(&rate_btn);
            }

            let play_btn = gtk::Button::from_icon_name("media-playback-start-symbolic");
            play_btn.set_valign(gtk::Align::Center);
            play_btn.add_css_class("flat");
            play_btn.set_tooltip_text(Some("Play"));

            let fp       = ep.file_path.clone();
            let db_c     = db_path.clone();
            let win_c    = window.clone();
            let has_prog = pos > 30 && !completed;
            let sv_pos   = pos;
            let ep_dur   = dur_total;
            let send_c   = sender.clone();
            let st_c     = show_title.clone();
            let ep_num   = ep.episode_number;
            let sn_num   = *season_num;

            play_btn.connect_clicked(move |_| {
                check_and_play(fp.clone(), ep_id, ep_num, sn_num, show_id, st_c.clone(), ep_dur, db_c.clone(), win_c.clone(), send_c.clone(), has_prog, sv_pos);
            });
            row.add_suffix(&play_btn);

            let wrapper = gtk::Box::new(gtk::Orientation::Vertical, 0);
            wrapper.append(&row);
            if pos > 30 && dur_total > 0 && !completed {
                let pb = gtk::ProgressBar::new();
                pb.set_fraction((pos as f64 / dur_total as f64).min(1.0));
                pb.set_margin_start(12); pb.set_margin_end(12); pb.set_margin_bottom(6);
                wrapper.append(&pb);
            }
            episode_list.append(&wrapper);
        }
    }
}

/// Task 19.1 — show the About dialog using adw::AboutWindow.
fn show_about(window: &adw::ApplicationWindow) {
    let about = adw::AboutWindow::builder()
        .application_name("Continuum")
        .version(env!("CARGO_PKG_VERSION"))
        .license_type(gtk::License::Gpl30)
        .developer_name("dilaferaw")
        .website("https://github.com/dilaferaw/continuum")
        .transient_for(window)
        .modal(true)
        .build();
    about.present();
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id("com.continuum.app").build();
    app.connect_activate(build_ui);
    app.run()
}

fn build_ui(app: &adw::Application) {
    let db_path = Rc::new(get_db_path());
    let state: Rc<RefCell<AppState>> = Rc::new(RefCell::new(AppState {
        current_show_id: None, current_show_title: None, highlight_ep_id: None,
        active_view: ActiveView::Library,
        layout:      Layout::List,
        movie_sort:  MovieSort::NameAsc,
        theme:       ThemePref::System,
        current_session_id: None,
    }));

    // Task 9.2 — load persisted preferences and populate AppState
    if let Ok(conn) = init_database(&*db_path) {
        let prefs = PreferencesRepository::new(&conn);
        let mut s = state.borrow_mut();
        if let Ok(Some(v)) = prefs.get("theme")      { s.theme      = ThemePref::from_str(&v); }
        if let Ok(Some(v)) = prefs.get("layout")     { s.layout     = Layout::from_str(&v); }
        if let Ok(Some(v)) = prefs.get("movie_sort") { s.movie_sort = MovieSort::from_str(&v); }
    }

    // Apply the loaded theme immediately (task 10.2 / 10.3)
    apply_theme(&state.borrow().theme);

    let (sender, receiver) = std::sync::mpsc::sync_channel::<BackgroundMsg>(8);
    let receiver = Arc::new(Mutex::new(receiver));

    let header  = adw::HeaderBar::new();
    let app_lbl = gtk::Label::new(Some("Continuum"));
    app_lbl.add_css_class("title");
    header.set_title_widget(Some(&app_lbl));

    let scan_btn = gtk::Button::with_label("+ Scan Folder");
    scan_btn.add_css_class("suggested-action");
    header.pack_start(&scan_btn);

    // Task 10.1 — theme toggle MenuButton in the header bar
    let theme_menu = gtk::MenuButton::new();
    theme_menu.set_icon_name("display-brightness-symbolic");
    theme_menu.set_tooltip_text(Some("Theme"));

    let theme_popover = gtk::Popover::new();
    let theme_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    theme_box.set_margin_top(4); theme_box.set_margin_bottom(4);
    theme_box.set_margin_start(4); theme_box.set_margin_end(4);

    for (label, pref) in [("System Default", ThemePref::System), ("Light", ThemePref::Light), ("Dark", ThemePref::Dark)] {
        let btn = gtk::Button::with_label(label);
        btn.add_css_class("flat");
        let db_t    = db_path.clone();
        let state_t = state.clone();
        let pop_t   = theme_popover.clone();
        btn.connect_clicked(move |_| {
            // Task 10.2 / 10.3 — apply and persist
            apply_theme(&pref);
            state_t.borrow_mut().theme = pref.clone();
            save_pref(&db_t, "theme", pref.to_str());
            pop_t.popdown();
        });
        theme_box.append(&btn);
    }
    theme_popover.set_child(Some(&theme_box));
    theme_menu.set_popover(Some(&theme_popover));
    header.pack_end(&theme_menu);

    // Task 18.6 — Dashboard button in the header bar
    let dash_btn = gtk::Button::from_icon_name("org.gnome.Charts-symbolic");
    dash_btn.set_tooltip_text(Some("Dashboard"));
    dash_btn.add_css_class("flat");
    header.pack_end(&dash_btn);

    // Task 19.2 — App menu button (hamburger) for About dialog
    let app_menu_btn = gtk::MenuButton::new();
    app_menu_btn.set_icon_name("open-menu-symbolic");
    app_menu_btn.set_tooltip_text(Some("Menu"));

    let app_menu_popover = gtk::Popover::new();
    let app_menu_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    app_menu_box.set_margin_top(4); app_menu_box.set_margin_bottom(4);
    app_menu_box.set_margin_start(4); app_menu_box.set_margin_end(4);
    // "About" button — wired after window is created below
    let about_btn = gtk::Button::with_label("About Continuum");
    about_btn.add_css_class("flat");
    app_menu_box.append(&about_btn);
    app_menu_popover.set_child(Some(&app_menu_box));
    app_menu_btn.set_popover(Some(&app_menu_popover));
    header.pack_end(&app_menu_btn);

    let detail_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    detail_box.set_margin_top(12); detail_box.set_margin_bottom(12);
    detail_box.set_margin_start(12); detail_box.set_margin_end(12);

    let detail_title = gtk::Label::new(Some("Select something to watch"));
    detail_title.add_css_class("title-1");
    detail_title.set_halign(gtk::Align::Start);
    detail_box.append(&detail_title);

    let detail_sub = gtk::Label::new(None);
    detail_sub.add_css_class("dim-label");
    detail_sub.set_halign(gtk::Align::Start);
    detail_box.append(&detail_sub);

    let ep_list = gtk::ListBox::new();
    ep_list.set_selection_mode(gtk::SelectionMode::None);
    ep_list.add_css_class("boxed-list");

    let ep_scroll = gtk::ScrolledWindow::new();
    ep_scroll.set_child(Some(&ep_list));
    ep_scroll.set_vexpand(true);
    detail_box.append(&ep_scroll);

    // Task 18.6 — wire Dashboard button click handler
    {
        let ep_l  = ep_list.clone();
        let dt    = detail_title.clone();
        let ds    = detail_sub.clone();
        let db    = db_path.clone();
        dash_btn.connect_clicked(move |_| {
            populate_dashboard(&ep_l, &dt, &ds, &db);
        });
    }

    let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let sidebar_rc = Rc::new(sidebar.clone());

    let sidebar_scroll = gtk::ScrolledWindow::new();
    sidebar_scroll.set_child(Some(&sidebar));
    sidebar_scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    sidebar_scroll.set_min_content_width(280);
    sidebar_scroll.set_vexpand(true);

    let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
    paned.set_start_child(Some(&sidebar_scroll));
    paned.set_end_child(Some(&detail_box));
    paned.set_position(300);
    paned.set_resize_start_child(false);
    paned.set_shrink_start_child(false);
    paned.set_vexpand(true);

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&header);
    root.append(&paned);

    // Scan progress UI (task 7.1)
    let progress_revealer = Rc::new(gtk::Revealer::new());
    progress_revealer.set_reveal_child(false);
    progress_revealer.set_transition_type(gtk::RevealerTransitionType::SlideUp);
    
    let progress_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    progress_box.set_margin_top(8);
    progress_box.set_margin_bottom(8);
    progress_box.set_margin_start(12);
    progress_box.set_margin_end(12);
    
    let progress_bar = Rc::new(gtk::ProgressBar::new());
    progress_bar.set_show_text(false);
    progress_box.append(&*progress_bar);
    
    let progress_label = Rc::new(gtk::Label::new(Some("Scanning...")));
    progress_label.set_halign(gtk::Align::Start);
    progress_label.add_css_class("dim-label");
    progress_box.append(&*progress_label);
    
    progress_revealer.set_child(Some(&progress_box));
    root.append(&*progress_revealer);

    let window = adw::ApplicationWindow::builder()
        .application(app).title("Continuum")
        .default_width(960).default_height(640)
        .content(&root).build();

    rebuild_sidebar(&sidebar, &db_path, &ep_list, &detail_title, &detail_sub, &window, &sender, &state);

    // Task 15.2 — thumbnail image registry: episode_id → gtk::Image
    let thumb_registry: ThumbnailRegistry = Rc::new(RefCell::new(std::collections::HashMap::new()));

    {
        let ep_l        = ep_list.clone();
        let dt          = detail_title.clone();
        let ds          = detail_sub.clone();
        let db          = db_path.clone();
        let win         = window.clone();
        let send        = sender.clone();
        let state_c     = state.clone();
        let sidebar_c   = sidebar_rc.clone();
        let recv        = receiver.clone();
        let revealer_c  = progress_revealer.clone();
        let pbar_c      = progress_bar.clone();
        let plabel_c    = progress_label.clone();
        let registry_c  = thumb_registry.clone();

        glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
            loop {
                let msg = recv.lock().unwrap().try_recv().ok();
                match msg {
                    None => break,
                    Some(BackgroundMsg::PlaybackDone(PlaybackDone::Accidental { episode_id, show_id, show_title })) => {
                        rebuild_sidebar(&sidebar_c, &db, &ep_l, &dt, &ds, &win, &send, &state_c);
                        populate_episode_panel(show_id, show_title, Some(episode_id), &ep_l, &dt, &ds, &db, &win, &send, &state_c);
                    }
                    Some(BackgroundMsg::PlaybackDone(PlaybackDone::Paused { episode_id, show_id, show_title })) => {
                        rebuild_sidebar(&sidebar_c, &db, &ep_l, &dt, &ds, &win, &send, &state_c);
                        populate_episode_panel(show_id, show_title, Some(episode_id), &ep_l, &dt, &ds, &db, &win, &send, &state_c);
                    }
                    Some(BackgroundMsg::PlaybackDone(PlaybackDone::LikelyFinished { episode_id, show_id, show_title, position, duration })) => {
                        let ep_l2    = ep_l.clone(); let dt2 = dt.clone(); let ds2 = ds.clone();
                        let db2      = db.clone();   let win2 = win.clone(); let send2 = send.clone();
                        let state2   = state_c.clone(); let sidebar2 = sidebar_c.clone();
                        let st2      = show_title.clone();
                        show_finish_dialog(&win, episode_id, position, duration, (*db).clone(),
                            Rc::new(move || {
                                rebuild_sidebar(&sidebar2, &db2, &ep_l2, &dt2, &ds2, &win2, &send2, &state2);
                                populate_episode_panel(show_id, st2.clone(), Some(episode_id), &ep_l2, &dt2, &ds2, &db2, &win2, &send2, &state2);
                            }),
                        );
                    }
                    Some(BackgroundMsg::ScanProgress { processed, total, skipped }) => {
                        // Reveal the progress bar on first message
                        revealer_c.set_reveal_child(true);
                        // Update fraction
                        let fraction = if total > 0 { processed as f64 / total as f64 } else { 0.0 };
                        pbar_c.set_fraction(fraction.min(1.0));
                        // Update label: "Scanning… 47 / 312 (265 unchanged)"
                        let unchanged = skipped;
                        plabel_c.set_text(&format!(
                            "Scanning\u{2026} {} / {} ({} unchanged)",
                            processed, total, unchanged
                        ));
                        // Keep GTK main loop responsive — the 250ms poll handles this naturally
                    }
                    Some(BackgroundMsg::ScanDone) => {
                        // Hide the progress bar and refresh the sidebar
                        revealer_c.set_reveal_child(false);
                        pbar_c.set_fraction(0.0);
                        plabel_c.set_text("Scanning\u{2026}");
                        rebuild_sidebar_with_registry(&sidebar_c, &db, &ep_l, &dt, &ds, &win, &send, &state_c, &registry_c);

                        // Task 15.1 — spawn thumbnail extraction thread
                        let db_thumb  = (*db).clone();
                        let send_thumb = send.clone();
                        std::thread::spawn(move || {
                            let Ok(conn) = init_database(&db_thumb) else { return; };
                            let ep_repo = EpisodeRepository::new(&conn);
                            let episodes = ep_repo.get_without_thumbnails().unwrap_or_default();
                            for (ep_id, file_path, duration) in episodes {
                                if let Ok(path) = tv_library_core::thumbnail::extract_thumbnail(
                                    std::path::Path::new(&file_path), ep_id, duration,
                                ) {
                                    // Update DB
                                    let _ = ep_repo.set_thumbnail_path(ep_id, &path.to_string_lossy());
                                    let _ = send_thumb.send(BackgroundMsg::ThumbnailReady { episode_id: ep_id, path });
                                }
                            }
                        });
                    }
                    Some(BackgroundMsg::ThumbnailReady { episode_id, path }) => {
                        // Task 15.2 — look up the registered gtk::Image and update it
                        if let Ok(pb) = gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 48, 48, true) {
                            if let Some(img) = registry_c.borrow().get(&episode_id) {
                                img.set_from_pixbuf(Some(&pb));
                            }
                        }
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }

    {
        let db        = db_path.clone();
        let win       = window.clone();
        let send      = sender.clone();

        scan_btn.connect_clicked(move |_| {
            #[allow(deprecated)]
            let dialog = gtk::FileChooserDialog::new(
                Some("Choose folder to scan"), Some(&win),
                gtk::FileChooserAction::SelectFolder,
                &[("Cancel", gtk::ResponseType::Cancel), ("Scan", gtk::ResponseType::Accept)],
            );
            let db2 = db.clone(); let send2 = send.clone();
            dialog.connect_response(move |d, resp| {
                if resp == gtk::ResponseType::Accept {
                    if let Some(f) = d.file() {
                        if let Some(path) = f.path() {
                            let path_clone = path.clone();
                            let db_clone = (*db2).clone(); // Clone the PathBuf out of Rc
                            let sender_clone = send2.clone();
                            
                            // Spawn scan on background thread
                            std::thread::spawn(move || {
                                if let Ok(conn) = init_database(&db_clone) {
                                    let _ = scan_directory_with_progress(&path_clone, &conn, |event| {
                                        match event {
                                            ScanProgressEvent::Total(total) => {
                                                let _ = sender_clone.send(BackgroundMsg::ScanProgress {
                                                    processed: 0,
                                                    total,
                                                    skipped: 0,
                                                });
                                            }
                                            ScanProgressEvent::Progress { processed, total, skipped } => {
                                                let _ = sender_clone.send(BackgroundMsg::ScanProgress {
                                                    processed,
                                                    total,
                                                    skipped,
                                                });
                                            }
                                        }
                                    });
                                    let _ = sender_clone.send(BackgroundMsg::ScanDone);
                                }
                            });
                        }
                    }
                }
                d.close();
            });
            dialog.present();
        });
    }

    // Task 19.2 — wire About button now that window exists
    {
        let win_a = window.clone();
        let pop_a = app_menu_popover.clone();
        about_btn.connect_clicked(move |_| {
            pop_a.popdown();
            show_about(&win_a);
        });
    }

    window.present();
}

fn run_scan(path: &std::path::Path, db_path: &PathBuf) {
    let Ok(conn) = init_database(db_path) else { return; };
    let show_repo = ShowRepository::new(&conn);
    let ep_repo   = EpisodeRepository::new(&conn);

    for video in scan_directory(path).unwrap_or_default() {
        if let Some(parsed) = parse_filename(&video.filename) {
            let meta = extract_metadata(&video.path).ok();
            match &parsed.video_type {
                VideoType::Episode { show_title, season, episode, episode_title } => {
                    if let Ok(show) = show_repo.find_or_create(show_title) {
                        let mut ep = Episode::new_episode(show.id.unwrap(), *season, *episode, video.path.to_string_lossy().to_string());
                        if let Some(ref m) = meta {
                            ep.duration_seconds = m.duration_seconds; ep.resolution_width = m.resolution_width;
                            ep.resolution_height = m.resolution_height; ep.video_codec = m.video_codec.clone();
                            ep.file_size = m.file_size;
                            ep.quality = parsed.quality.clone().or_else(|| m.quality_label());
                        }
                        ep.title = episode_title.clone(); ep.source_tag = parsed.source.clone();
                        let _ = ep_repo.upsert(&ep);
                    }
                }
                VideoType::Movie { title } => {
                    if let Ok(show) = show_repo.find_or_create(title) {
                        let mut ep = Episode::new_movie(show.id.unwrap(), video.path.to_string_lossy().to_string());
                        if let Some(ref m) = meta {
                            ep.duration_seconds = m.duration_seconds; ep.resolution_width = m.resolution_width;
                            ep.resolution_height = m.resolution_height; ep.video_codec = m.video_codec.clone();
                            ep.file_size = m.file_size;
                            ep.quality = parsed.quality.clone().or_else(|| m.quality_label());
                        }
                        ep.source_tag = parsed.source.clone();
                        let _ = ep_repo.upsert(&ep);
                    }
                }
                _ => {}
            }
        }
    }
}
