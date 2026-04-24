use gtk::prelude::*;
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;
use std::cell::RefCell;
use std::path::PathBuf;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tv_library_core::database::{
    init_database, ShowRepository, EpisodeRepository,
    WatchProgressRepository, WatchProgressData,
};
use tv_library_core::models::episode::MediaType;
use tv_library_core::models::{Show, Episode};
use tv_library_core::scanner::{scan_directory, parse_filename};
use tv_library_core::scanner::parser::VideoType;
use tv_library_core::metadata::extract_metadata;

fn get_db_path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/root".to_string()))
        .join("tv-library.db")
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

fn play_episode_async(
    file_path:  String,
    start_pos:  Option<i32>,
    episode_id: i64,
    show_id:    i64,
    show_title: String,
    duration:   i32,
    db_path:    PathBuf,
    sender:     std::sync::mpsc::SyncSender<PlaybackDone>,
) {
    std::thread::spawn(move || {
        let watch_dir = "/tmp/continuum-mpv";
        if let Ok(entries) = std::fs::read_dir(watch_dir) {
            for entry in entries.flatten() { let _ = std::fs::remove_file(entry.path()); }
        }
        std::fs::create_dir_all(watch_dir).ok();

        let mut cmd = std::process::Command::new("mpv");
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
                    }
                    PlaybackDone::Accidental { episode_id, show_id, show_title }
                } else if pct >= 85 {
                    if let Ok(conn) = init_database(&db_path) {
                        let prog = WatchProgressRepository::new(&conn);
                        let _ = prog.save_progress(episode_id, pos, false);
                    }
                    PlaybackDone::LikelyFinished { episode_id, show_id, show_title, position: pos, duration }
                } else {
                    if let Ok(conn) = init_database(&db_path) {
                        let prog = WatchProgressRepository::new(&conn);
                        let _ = prog.save_progress(episode_id, pos, false);
                    }
                    PlaybackDone::Paused { episode_id, show_id, show_title }
                }
            }
        };
        let _ = sender.send(msg);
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
    sender:     std::sync::mpsc::SyncSender<PlaybackDone>,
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
    sender:       std::sync::mpsc::SyncSender<PlaybackDone>,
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

#[derive(Clone)]
struct AppState {
    current_show_id:    Option<i64>,
    current_show_title: Option<String>,
    highlight_ep_id:    Option<i64>,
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
    sender:          &std::sync::mpsc::SyncSender<PlaybackDone>,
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
                position_seconds: 0, completed: false, rating: None, last_watched_at: 0,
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

struct SidebarSection { container: gtk::Box, list: gtk::ListBox }

fn make_section(label: &str, max_visible: usize, items: Vec<adw::ActionRow>) -> SidebarSection {
    let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let hdr = gtk::Label::new(Some(label));
    hdr.add_css_class("caption-heading");
    hdr.set_halign(gtk::Align::Start);
    hdr.set_margin_top(12); hdr.set_margin_bottom(4); hdr.set_margin_start(12);
    container.append(&hdr);

    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    list.add_css_class("navigation-sidebar");

    let total = items.len();
    for (i, row) in items.into_iter().enumerate() {
        row.set_visible(i < max_visible);
        list.append(&row);
    }
    container.append(&list);

    if total == 0 {
        let lbl = gtk::Label::new(Some("Nothing here yet"));
        lbl.add_css_class("dim-label");
        lbl.set_halign(gtk::Align::Start);
        lbl.set_margin_start(12); lbl.set_margin_top(4);
        container.append(&lbl);
    } else if total > max_visible {
        let remaining = total - max_visible;
        let btn = gtk::Button::with_label(&format!("Show {} more\u{2026}", remaining));
        btn.add_css_class("flat");
        btn.set_halign(gtk::Align::Start);
        btn.set_margin_start(8);
        let list_c = list.clone();
        let btn_c  = btn.clone();
        btn.connect_clicked(move |_| {
            let mut child = list_c.first_child();
            while let Some(c) = child { c.set_visible(true); child = c.next_sibling(); }
            btn_c.set_visible(false);
        });
        container.append(&btn);
    }
    SidebarSection { container, list }
}

fn rebuild_sidebar(
    sidebar:      &gtk::Box,
    db_path:      &Rc<PathBuf>,
    ep_list:      &gtk::ListBox,
    detail_title: &gtk::Label,
    detail_sub:   &gtk::Label,
    window:       &adw::ApplicationWindow,
    sender:       &std::sync::mpsc::SyncSender<PlaybackDone>,
    state:        &Rc<RefCell<AppState>>,
) {
    while let Some(child) = sidebar.first_child() { sidebar.remove(&child); }

    let entries    = Rc::new(load_entries(db_path));
    let title_map: Rc<HashMap<i64, String>> = Rc::new(
        entries.iter().map(|e| (e.show.id.unwrap(), e.show.title.clone())).collect()
    );

    let continue_rows: Vec<adw::ActionRow> = entries.iter()
        .filter(|e| e.in_progress_ep.is_some() && !e.is_fully_watched)
        .map(|e| {
            let (_, pos) = e.in_progress_ep.unwrap();
            adw::ActionRow::builder().title(&format!("\u{25B6} {}", e.show.title))
                .subtitle(&format!("Stopped at {}", fmt_dur(pos))).activatable(true).build()
        }).collect();

    let finished_rows: Vec<adw::ActionRow> = entries.iter()
        .filter(|e| e.is_fully_watched)
        .map(|e| {
            let r = e.show_rating.map(|r| format!("  \u{2605}{:.1}/10", r)).unwrap_or_default();
            adw::ActionRow::builder().title(&format!("\u{2705} {}", e.show.title))
                .subtitle(&format!("Finished{}", r)).activatable(true).build()
        }).collect();

    let tv_rows: Vec<adw::ActionRow> = entries.iter()
        .filter(|e| !e.is_movie)
        .map(|e| {
            let r = e.show_rating.map(|r| format!("  \u{2605}{:.1}/10", r)).unwrap_or_default();
            adw::ActionRow::builder().title(&format!("\u{1F4FA} {}", e.show.title))
                .subtitle(&format!("{} season(s) \u{2022} {} eps{}", e.season_count, e.ep_count, r))
                .activatable(true).build()
        }).collect();

    let movie_rows: Vec<adw::ActionRow> = entries.iter()
        .filter(|e| e.is_movie)
        .map(|e| {
            let dur = e.duration_min.map(|m| format!("{}m", m)).unwrap_or("?".to_string());
            let q   = e.quality.as_deref().unwrap_or("?");
            let r   = e.show_rating.map(|r| format!("  \u{2605}{:.1}/10", r)).unwrap_or_default();
            adw::ActionRow::builder().title(&format!("\u{1F3AC} {}", e.show.title))
                .subtitle(&format!("{} \u{2022} {}{}", dur, q, r)).activatable(true).build()
        }).collect();

    let continue_ids: Rc<Vec<(i64, Option<i64>)>> = Rc::new(
        entries.iter().filter(|e| e.in_progress_ep.is_some() && !e.is_fully_watched)
            .map(|e| (e.show.id.unwrap(), e.in_progress_ep.map(|(id, _)| id))).collect()
    );
    let finished_ids: Rc<Vec<i64>> = Rc::new(
        entries.iter().filter(|e| e.is_fully_watched).map(|e| e.show.id.unwrap()).collect()
    );
    let tv_ids: Rc<Vec<i64>> = Rc::new(
        entries.iter().filter(|e| !e.is_movie).map(|e| e.show.id.unwrap()).collect()
    );
    let movie_ids: Rc<Vec<i64>> = Rc::new(
        entries.iter().filter(|e| e.is_movie).map(|e| e.show.id.unwrap()).collect()
    );

    let sec_continue = make_section("Continue Watching", 3, continue_rows);
    let sec_finished = make_section("Finished",          3, finished_rows);
    let sec_tv       = make_section("TV Shows",         10, tv_rows);
    let sec_movies   = make_section("Single Movies",    10, movie_rows);

    sidebar.append(&sec_continue.container);
    sidebar.append(&sec_finished.container);
    sidebar.append(&sec_tv.container);
    sidebar.append(&sec_movies.container);

    fn visible_idx(list: &gtk::ListBox, target: &gtk::ListBoxRow) -> usize {
        let mut idx = 0;
        let mut child = list.first_child();
        while let Some(c) = child {
            if let Ok(row) = c.clone().downcast::<gtk::ListBoxRow>() {
                if row.is_visible() { if &row == target { return idx; } idx += 1; }
            }
            child = c.next_sibling();
        }
        idx
    }

    macro_rules! wire {
        ($sec:expr, $ids:expr, $get:expr) => {{
            let list   = $sec.list.clone();
            let ep_l   = ep_list.clone();
            let dt     = detail_title.clone();
            let ds     = detail_sub.clone();
            let db     = db_path.clone();
            let ids    = $ids.clone();
            let titles = title_map.clone();
            let win    = window.clone();
            let send   = sender.clone();
            let state  = state.clone();
            $sec.list.connect_row_activated(move |_, row| {
                let i = visible_idx(&list, row);
                if let Some(entry) = ids.get(i) {
                    let (show_id, highlight) = $get(entry);
                    let title = titles.get(&show_id).cloned().unwrap_or_default();
                    populate_episode_panel(show_id, title, highlight, &ep_l, &dt, &ds, &db, &win, &send, &state);
                }
            });
        }};
    }

    wire!(sec_continue, continue_ids, |v: &(i64, Option<i64>)| *v);
    wire!(sec_finished, finished_ids, |v: &i64| (*v, None));
    wire!(sec_tv,       tv_ids,       |v: &i64| (*v, None));
    wire!(sec_movies,   movie_ids,    |v: &i64| (*v, None));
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
    }));

    let (sender, receiver) = std::sync::mpsc::sync_channel::<PlaybackDone>(8);
    let receiver = Arc::new(Mutex::new(receiver));

    let header  = adw::HeaderBar::new();
    let app_lbl = gtk::Label::new(Some("Continuum"));
    app_lbl.add_css_class("title");
    header.set_title_widget(Some(&app_lbl));

    let scan_btn = gtk::Button::with_label("+ Scan Folder");
    scan_btn.add_css_class("suggested-action");
    header.pack_start(&scan_btn);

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

    let window = adw::ApplicationWindow::builder()
        .application(app).title("Continuum")
        .default_width(960).default_height(640)
        .content(&root).build();

    rebuild_sidebar(&sidebar, &db_path, &ep_list, &detail_title, &detail_sub, &window, &sender, &state);

    {
        let ep_l      = ep_list.clone();
        let dt        = detail_title.clone();
        let ds        = detail_sub.clone();
        let db        = db_path.clone();
        let win       = window.clone();
        let send      = sender.clone();
        let state_c   = state.clone();
        let sidebar_c = sidebar_rc.clone();
        let recv      = receiver.clone();

        glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
            loop {
                let msg = recv.lock().unwrap().try_recv().ok();
                match msg {
                    None => break,
                    Some(PlaybackDone::Accidental { episode_id, show_id, show_title }) => {
                        rebuild_sidebar(&sidebar_c, &db, &ep_l, &dt, &ds, &win, &send, &state_c);
                        populate_episode_panel(show_id, show_title, Some(episode_id), &ep_l, &dt, &ds, &db, &win, &send, &state_c);
                    }
                    Some(PlaybackDone::Paused { episode_id, show_id, show_title }) => {
                        rebuild_sidebar(&sidebar_c, &db, &ep_l, &dt, &ds, &win, &send, &state_c);
                        populate_episode_panel(show_id, show_title, Some(episode_id), &ep_l, &dt, &ds, &db, &win, &send, &state_c);
                    }
                    Some(PlaybackDone::LikelyFinished { episode_id, show_id, show_title, position, duration }) => {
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
                }
            }
            glib::ControlFlow::Continue
        });
    }

    {
        let db        = db_path.clone();
        let win       = window.clone();
        let ep_l      = ep_list.clone();
        let dt        = detail_title.clone();
        let ds        = detail_sub.clone();
        let send      = sender.clone();
        let state_c   = state.clone();
        let sidebar_c = sidebar_rc.clone();

        scan_btn.connect_clicked(move |_| {
            #[allow(deprecated)]
            let dialog = gtk::FileChooserDialog::new(
                Some("Choose folder to scan"), Some(&win),
                gtk::FileChooserAction::SelectFolder,
                &[("Cancel", gtk::ResponseType::Cancel), ("Scan", gtk::ResponseType::Accept)],
            );
            let db2 = db.clone(); let ep_l2 = ep_l.clone(); let dt2 = dt.clone();
            let ds2 = ds.clone(); let win2 = win.clone(); let send2 = send.clone();
            let state2 = state_c.clone(); let sidebar2 = sidebar_c.clone();
            dialog.connect_response(move |d, resp| {
                if resp == gtk::ResponseType::Accept {
                    if let Some(f) = d.file() {
                        if let Some(path) = f.path() {
                            run_scan(&path, &db2);
                            rebuild_sidebar(&sidebar2, &db2, &ep_l2, &dt2, &ds2, &win2, &send2, &state2);
                        }
                    }
                }
                d.close();
            });
            dialog.present();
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
