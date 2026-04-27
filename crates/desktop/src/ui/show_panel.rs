use gtk::prelude::*;
use adw::prelude::*;
use std::rc::Rc;
use std::cell::RefCell;
use std::path::PathBuf;
use std::collections::BTreeMap;

use tv_library_core::database::{init_database, EpisodeRepository, WatchProgressRepository, WatchProgressData};
use tv_library_core::models::episode::{Episode, MediaType};

use crate::{AppState, BackgroundMsg, Layout, fmt_dur, check_and_play, show_rating_dialog, save_pref};
use crate::ui::context_menu::{show_context_panel, ContextEpisode};

// ── Season statistics ─────────────────────────────────────────────────────────

struct SeasonStats {
    ep_count:       usize,
    watched:        usize,
    total_duration: i64,
    total_size:     i64,
    has_null_dur:   bool,
}

fn compute_season_stats(eps: &[Episode], prog_repo: &WatchProgressRepository) -> SeasonStats {
    let ep_count = eps.len();
    let watched  = eps.iter().filter(|ep| {
        ep.id.and_then(|id| prog_repo.get_progress(id).ok().flatten())
            .map(|p| p.completed).unwrap_or(false)
    }).count();

    let mut total_dur: i64 = 0;
    let mut has_null = false;
    let mut total_size: i64 = 0;

    for ep in eps {
        match ep.duration_seconds {
            Some(d) => total_dur += d as i64,
            None    => has_null = true,
        }
        total_size += ep.file_size.unwrap_or(0);
    }

    SeasonStats { ep_count, watched, total_duration: total_dur, total_size, has_null_dur: has_null }
}

fn fmt_size(bytes: i64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
    } else {
        format!("{} MB", bytes / 1_048_576)
    }
}

fn fmt_dur_long(secs: i64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    if h > 0 { format!("{}h {}m", h, m) } else { format!("{}m", m) }
}

// ── Season info popover (task 12.5) ──────────────────────────────────────────

fn make_info_popover(stats: &SeasonStats) -> gtk::Popover {
    let popover = gtk::Popover::new();
    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 6);
    vbox.set_margin_top(8); vbox.set_margin_bottom(8);
    vbox.set_margin_start(12); vbox.set_margin_end(12);

    let ep_lbl = gtk::Label::new(Some(&format!("{} episodes", stats.ep_count)));
    ep_lbl.set_halign(gtk::Align::Start);
    vbox.append(&ep_lbl);

    let dur_text = if stats.has_null_dur {
        format!("~{}", fmt_dur_long(stats.total_duration))
    } else {
        fmt_dur_long(stats.total_duration)
    };
    let dur_lbl = gtk::Label::new(Some(&format!("Duration: {}", dur_text)));
    dur_lbl.set_halign(gtk::Align::Start);
    dur_lbl.add_css_class("dim-label");
    vbox.append(&dur_lbl);

    let size_lbl = gtk::Label::new(Some(&format!("Size: {}", fmt_size(stats.total_size))));
    size_lbl.set_halign(gtk::Align::Start);
    size_lbl.add_css_class("dim-label");
    vbox.append(&size_lbl);

    popover.set_child(Some(&vbox));
    popover
}

// ── Season header (tasks 12.2, 12.3, 12.5) ───────────────────────────────────

fn make_season_header(
    season_num: i32,
    stats:      &SeasonStats,
    expanded:   bool,
) -> (gtk::Box, gtk::Revealer, gtk::ToggleButton) {
    let hdr = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    hdr.set_margin_top(8); hdr.set_margin_bottom(2);
    hdr.set_margin_start(4); hdr.set_margin_end(4);

    let toggle = gtk::ToggleButton::new();
    toggle.set_active(expanded);
    toggle.set_icon_name(if expanded { "pan-down-symbolic" } else { "pan-end-symbolic" });
    toggle.add_css_class("flat");
    toggle.add_css_class("circular");

    let season_lbl = gtk::Label::new(Some(&format!("Season {}", season_num)));
    season_lbl.add_css_class("title-4");
    season_lbl.set_hexpand(true);
    season_lbl.set_halign(gtk::Align::Start);

    let fraction = if stats.ep_count > 0 {
        stats.watched as f64 / stats.ep_count as f64
    } else { 0.0 };
    let pb = gtk::ProgressBar::new();
    pb.set_fraction(fraction.min(1.0));
    pb.set_size_request(80, -1);
    pb.set_valign(gtk::Align::Center);

    let pct_lbl = gtk::Label::new(Some(&format!("{}%", (fraction * 100.0) as u32)));
    pct_lbl.add_css_class("dim-label");
    pct_lbl.set_width_chars(4);

    let info_btn = gtk::MenuButton::new();
    info_btn.set_icon_name("dialog-information-symbolic");
    info_btn.add_css_class("flat");
    info_btn.add_css_class("circular");
    let popover = make_info_popover(stats);
    info_btn.set_popover(Some(&popover));

    hdr.append(&toggle);
    hdr.append(&season_lbl);
    hdr.append(&pb);
    hdr.append(&pct_lbl);
    hdr.append(&info_btn);

    let revealer = gtk::Revealer::new();
    revealer.set_reveal_child(expanded);
    revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);

    let rev_c = revealer.clone();
    let tog_c = toggle.clone();
    toggle.connect_toggled(move |btn| {
        let open = btn.is_active();
        rev_c.set_reveal_child(open);
        tog_c.set_icon_name(if open { "pan-down-symbolic" } else { "pan-end-symbolic" });
    });

    (hdr, revealer, toggle)
}

// ── Episode row builder (list view) ──────────────────────────────────────────

fn make_episode_row(
    ep:         &Episode,
    show_id:    i64,
    show_title: &str,
    season_num: i32,
    prog:       &WatchProgressData,
    db_path:    &Rc<PathBuf>,
    window:     &adw::ApplicationWindow,
    sender:     &std::sync::mpsc::SyncSender<BackgroundMsg>,
    ep_list:    &gtk::ListBox,
    dt:         &gtk::Label,
    ds:         &gtk::Label,
    state:      &Rc<RefCell<AppState>>,
) -> gtk::Box {
    let ep_id     = ep.id.unwrap_or(0);
    let pos       = prog.position_seconds;
    let completed = prog.completed;
    let rating    = prog.rating;
    let dur_total = ep.duration_seconds.unwrap_or(0);

    let status = if completed { "\u{2705}" } else if pos > 30 { "\u{25B6}" } else { "\u{25CB}" };
    let ep_title = match ep.media_type {
        MediaType::Movie => show_title.to_string(),
        MediaType::Episode => {
            let t = ep.title.as_deref().unwrap_or("");
            if t.is_empty() { format!("Episode {:02}", ep.episode_number) }
            else { format!("E{:02} \u{2013} {}", ep.episode_number, t) }
        }
    };

    let mut parts: Vec<String> = Vec::new();
    if dur_total > 0 { parts.push(fmt_dur(dur_total)); }
    if let Some(q) = &ep.quality     { parts.push(q.clone()); }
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
    row.set_activatable(true);

    // 14.2 — row click opens context panel
    {
        let fp_ctx    = ep.file_path.clone();
        let db_ctx    = db_path.clone();
        let win_ctx   = window.clone();
        let send_ctx  = sender.clone();
        let ep_l_ctx  = ep_list.clone();
        let dt_ctx    = dt.clone();
        let ds_ctx    = ds.clone();
        let state_ctx = state.clone();
        let st_ctx    = show_title.to_string();
        let ep_num_ctx = ep.episode_number;
        row.connect_activated(move |row| {
            let ctx_ep = ContextEpisode {
                ep_id:      ep_id,
                show_id,
                show_title: st_ctx.clone(),
                season_num,
                ep_num:     ep_num_ctx,
                file_path:  fp_ctx.clone(),
                duration:   dur_total,
                position:   pos,
                completed,
            };
            show_context_panel(row, ctx_ep, &ep_l_ctx, &dt_ctx, &ds_ctx,
                &db_ctx, &win_ctx, &send_ctx, &state_ctx);
        });
    }

    if completed && rating.is_none() {
        let rate_btn = gtk::Button::from_icon_name("starred-symbolic");
        rate_btn.set_valign(gtk::Align::Center);
        rate_btn.add_css_class("flat");
        rate_btn.set_tooltip_text(Some("Rate this"));
        let win_r   = window.clone();
        let db_r    = db_path.clone();
        let ep_l_r  = ep_list.clone();
        let dt_r    = dt.clone();
        let ds_r    = ds.clone();
        let st_r    = show_title.to_string();
        let send_r  = sender.clone();
        let state_r = state.clone();
        rate_btn.connect_clicked(move |_| {
            let ep_l  = ep_l_r.clone(); let dt2 = dt_r.clone(); let ds2 = ds_r.clone();
            let db    = db_r.clone();   let win2 = win_r.clone();
            let st    = st_r.clone();   let send2 = send_r.clone(); let state2 = state_r.clone();
            show_rating_dialog(&win_r, ep_id, (*db_r).clone(), move || {
                populate_show_panel(show_id, st.clone(), Some(ep_id), &ep_l, &dt2, &ds2, &db, &win2, &send2, &state2);
            });
        });
        row.add_suffix(&rate_btn);
    }

    let play_btn = gtk::Button::from_icon_name("media-playback-start-symbolic");
    play_btn.set_valign(gtk::Align::Center);
    play_btn.add_css_class("flat");
    play_btn.set_tooltip_text(Some("Play"));

    let fp     = ep.file_path.clone();
    let db_c   = db_path.clone();
    let win_c  = window.clone();
    let has_p  = pos > 30 && !completed;
    let sv_pos = pos;
    let ep_dur = dur_total;
    let send_c = sender.clone();
    let st_c   = show_title.to_string();
    let ep_num = ep.episode_number;

    play_btn.connect_clicked(move |_| {
        check_and_play(fp.clone(), ep_id, ep_num, season_num, show_id, st_c.clone(),
            ep_dur, db_c.clone(), win_c.clone(), send_c.clone(), has_p, sv_pos);
    });
    row.add_suffix(&play_btn);

    let wrapper = gtk::Box::new(gtk::Orientation::Vertical, 0);
    wrapper.append(&row);
    if pos > 30 && dur_total > 0 && !completed {
        let pb = gtk::ProgressBar::new();
        pb.set_fraction((pos as f64 / dur_total as f64).min(1.0));
        pb.set_margin_start(12); pb.set_margin_end(12); pb.set_margin_bottom(4);
        wrapper.append(&pb);
    }
    wrapper
}

// ── Episode card builder (grid view, task 12.6) ───────────────────────────────

fn make_episode_card(
    ep:         &Episode,
    show_id:    i64,
    show_title: &str,
    season_num: i32,
    prog:       &WatchProgressData,
    db_path:    &Rc<PathBuf>,
    window:     &adw::ApplicationWindow,
    sender:     &std::sync::mpsc::SyncSender<BackgroundMsg>,
    ep_list:    &gtk::ListBox,
    dt:         &gtk::Label,
    ds:         &gtk::Label,
    state:      &Rc<RefCell<AppState>>,
) -> gtk::Box {
    let ep_id     = ep.id.unwrap_or(0);
    let pos       = prog.position_seconds;
    let completed = prog.completed;
    let dur_total = ep.duration_seconds.unwrap_or(0);

    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.set_size_request(160, -1);
    card.add_css_class("card");
    card.set_margin_top(4); card.set_margin_bottom(4);
    card.set_margin_start(4); card.set_margin_end(4);

    // Thumbnail placeholder
    let img = gtk::Image::from_icon_name("video-x-generic-symbolic");
    img.set_pixel_size(64);
    img.set_margin_top(8);
    card.append(&img);

    // Episode title
    let ep_title = match ep.media_type {
        MediaType::Movie => show_title.to_string(),
        MediaType::Episode => {
            let t = ep.title.as_deref().unwrap_or("");
            if t.is_empty() { format!("E{:02}", ep.episode_number) }
            else { format!("E{:02} {}", ep.episode_number, t) }
        }
    };
    let title_lbl = gtk::Label::new(Some(&ep_title));
    title_lbl.set_wrap(true);
    title_lbl.set_max_width_chars(20);
    title_lbl.set_halign(gtk::Align::Center);
    title_lbl.add_css_class("caption");
    card.append(&title_lbl);

    // Watch status
    let status = if completed { "\u{2705} Watched" } else if pos > 30 { "\u{25B6} In progress" } else { "" };
    if !status.is_empty() {
        let st_lbl = gtk::Label::new(Some(status));
        st_lbl.add_css_class("dim-label");
        st_lbl.add_css_class("caption");
        st_lbl.set_halign(gtk::Align::Center);
        card.append(&st_lbl);
    }

    // Play button
    let play_btn = gtk::Button::from_icon_name("media-playback-start-symbolic");
    play_btn.add_css_class("flat");
    play_btn.set_halign(gtk::Align::Center);
    play_btn.set_margin_bottom(4);

    let fp     = ep.file_path.clone();
    let db_c   = db_path.clone();
    let win_c  = window.clone();
    let has_p  = pos > 30 && !completed;
    let sv_pos = pos;
    let ep_dur = dur_total;
    let send_c = sender.clone();
    let st_c   = show_title.to_string();
    let ep_num = ep.episode_number;

    play_btn.connect_clicked(move |_| {
        check_and_play(fp.clone(), ep_id, ep_num, season_num, show_id, st_c.clone(),
            ep_dur, db_c.clone(), win_c.clone(), send_c.clone(), has_p, sv_pos);
    });
    card.append(&play_btn);

    // 14.2 — right-click / secondary click opens context panel
    {
        let fp_ctx    = ep.file_path.clone();
        let db_ctx    = db_path.clone();
        let win_ctx   = window.clone();
        let send_ctx  = sender.clone();
        let ep_l_ctx  = ep_list.clone();
        let dt_ctx    = dt.clone();
        let ds_ctx    = ds.clone();
        let state_ctx = state.clone();
        let st_ctx    = show_title.to_string();
        let ep_num_ctx = ep.episode_number;
        let card_c    = card.clone();
        let gesture   = gtk::GestureClick::new();
        gesture.set_button(3); // right mouse button
        gesture.connect_pressed(move |_, _, _, _| {
            let ctx_ep = ContextEpisode {
                ep_id,
                show_id,
                show_title: st_ctx.clone(),
                season_num,
                ep_num:     ep_num_ctx,
                file_path:  fp_ctx.clone(),
                duration:   dur_total,
                position:   pos,
                completed,
            };
            show_context_panel(&card_c, ctx_ep, &ep_l_ctx, &dt_ctx, &ds_ctx,
                &db_ctx, &win_ctx, &send_ctx, &state_ctx);
        });
        card.add_controller(gesture);
    }

    card
}

// ── Season content renderer (list or grid) ────────────────────────────────────

/// Builds the widget placed inside a season's Revealer for the given layout.
fn make_season_content(
    eps:            &[Episode],
    show_id:        i64,
    show_title:     &str,
    season_num:     i32,
    highlight_ep_id: Option<i64>,
    layout:         &Layout,
    prog_repo:      &WatchProgressRepository,
    db_path:        &Rc<PathBuf>,
    window:         &adw::ApplicationWindow,
    sender:         &std::sync::mpsc::SyncSender<BackgroundMsg>,
    ep_list:        &gtk::ListBox,
    dt:             &gtk::Label,
    ds:             &gtk::Label,
    state:          &Rc<RefCell<AppState>>,
) -> gtk::Widget {
    match layout {
        Layout::List => {
            let rows_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
            for ep in eps {
                let ep_id = ep.id.unwrap_or(0);
                let prog  = prog_repo.get_progress(ep_id).ok().flatten().unwrap_or(WatchProgressData {
                    position_seconds: 0, completed: false, rating: None, last_watched_at: 0,
                    first_watched_at: None, flagged: false, favorited: false, file_deleted: false,
                });
                let should_highlight = Some(ep_id) == highlight_ep_id
                    || (prog.position_seconds > 30 && !prog.completed && highlight_ep_id.is_none());
                let row = make_episode_row(ep, show_id, show_title, season_num, &prog,
                    db_path, window, sender, ep_list, dt, ds, state);
                if should_highlight {
                    if let Some(first) = row.first_child() {
                        if let Ok(ar) = first.downcast::<adw::ActionRow>() {
                            ar.add_css_class("accent");
                        }
                    }
                }
                rows_box.append(&row);
            }
            rows_box.upcast()
        }
        Layout::Grid => {
            let flow = gtk::FlowBox::new();
            flow.set_min_children_per_line(2);
            flow.set_max_children_per_line(6);
            flow.set_selection_mode(gtk::SelectionMode::None);
            flow.set_homogeneous(true);
            for ep in eps {
                let ep_id = ep.id.unwrap_or(0);
                let prog  = prog_repo.get_progress(ep_id).ok().flatten().unwrap_or(WatchProgressData {
                    position_seconds: 0, completed: false, rating: None, last_watched_at: 0,
                    first_watched_at: None, flagged: false, favorited: false, file_deleted: false,
                });
                let card = make_episode_card(ep, show_id, show_title, season_num, &prog,
                    db_path, window, sender, ep_list, dt, ds, state);
                flow.insert(&card, -1);
            }
            flow.upcast()
        }
    }
}

// ── Re-render seasons in new layout (task 12.6) ───────────────────────────────

/// Re-renders all season content (revealers) in the new layout.
/// Keeps the header row (index 0) and season header rows; replaces only revealer children.
fn rerender_seasons(
    episode_list:    &gtk::ListBox,
    seasons:         &BTreeMap<i32, Vec<Episode>>,
    active_season:   i32,
    highlight_ep_id: Option<i64>,
    layout:          &Layout,
    prog_repo:       &WatchProgressRepository,
    show_id:         i64,
    show_title:      &str,
    db_path:         &Rc<PathBuf>,
    window:          &adw::ApplicationWindow,
    sender:          &std::sync::mpsc::SyncSender<BackgroundMsg>,
    ep_list:         &gtk::ListBox,
    dt:              &gtk::Label,
    ds:              &gtk::Label,
    state:           &Rc<RefCell<AppState>>,
) {
    // Remove everything after the header row (first child)
    let mut to_remove: Vec<gtk::Widget> = Vec::new();
    let mut child = episode_list.first_child();
    let mut first = true;
    while let Some(c) = child {
        if first { first = false; } else { to_remove.push(c.clone()); }
        child = c.next_sibling();
    }
    for c in to_remove { episode_list.remove(&c); }

    // Re-add season headers + revealers in the new layout
    for (season_num, eps) in seasons {
        if *season_num == 0 {
            // Movie — flat list or grid
            match layout {
                Layout::List => {
                    for ep in eps {
                        let ep_id = ep.id.unwrap_or(0);
                        let prog  = prog_repo.get_progress(ep_id).ok().flatten().unwrap_or(WatchProgressData {
                            position_seconds: 0, completed: false, rating: None, last_watched_at: 0,
                            first_watched_at: None, flagged: false, favorited: false, file_deleted: false,
                        });
                        let row = make_episode_row(ep, show_id, show_title, 0, &prog,
                            db_path, window, sender, ep_list, dt, ds, state);
                        episode_list.append(&row);
                    }
                }
                Layout::Grid => {
                    let flow = gtk::FlowBox::new();
                    flow.set_min_children_per_line(2);
                    flow.set_max_children_per_line(6);
                    flow.set_selection_mode(gtk::SelectionMode::None);
                    flow.set_homogeneous(true);
                    for ep in eps {
                        let ep_id = ep.id.unwrap_or(0);
                        let prog  = prog_repo.get_progress(ep_id).ok().flatten().unwrap_or(WatchProgressData {
                            position_seconds: 0, completed: false, rating: None, last_watched_at: 0,
                            first_watched_at: None, flagged: false, favorited: false, file_deleted: false,
                        });
                        let card = make_episode_card(ep, show_id, show_title, 0, &prog,
                            db_path, window, sender, ep_list, dt, ds, state);
                        flow.insert(&card, -1);
                    }
                    let wrapper = gtk::ListBoxRow::new();
                    wrapper.set_child(Some(&flow));
                    wrapper.set_activatable(false);
                    episode_list.append(&wrapper);
                }
            }
            continue;
        }

        let stats    = compute_season_stats(eps, prog_repo);
        let expanded = *season_num == active_season;
        let (hdr, revealer, _toggle) = make_season_header(*season_num, &stats, expanded);

        let content = make_season_content(eps, show_id, show_title, *season_num,
            highlight_ep_id, layout, prog_repo, db_path, window, sender, ep_list, dt, ds, state);
        revealer.set_child(Some(&content));

        episode_list.append(&hdr);
        episode_list.append(&revealer);
    }
}

// ── populate_show_panel (tasks 12.1 – 12.6) ──────────────────────────────────

pub fn populate_show_panel(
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

    let Ok(conn)  = init_database(&**db_path) else { return; };
    let ep_repo   = EpisodeRepository::new(&conn);
    let prog_repo = WatchProgressRepository::new(&conn);
    let episodes  = ep_repo.get_by_show(show_id).unwrap_or_default();

    let mut seasons: BTreeMap<i32, Vec<Episode>> = BTreeMap::new();
    for ep in episodes { seasons.entry(ep.season_number).or_default().push(ep); }

    let show_rating = prog_repo.show_rating(show_id).ok().flatten();
    let is_movie    = seasons.contains_key(&0);

    detail_subtitle.set_text(&if is_movie {
        match show_rating { Some(r) => format!("Movie  \u{2605}{:.1}/10", r), None => "Movie".to_string() }
    } else {
        match show_rating { Some(r) => format!("{} Season(s)  \u{2605}{:.1}/10", seasons.len(), r),
                            None    => format!("{} Season(s)", seasons.len()) }
    });

    // ── Panel header row with layout toggle (task 12.6) ──────────────────────
    let initial_layout = state.borrow().layout.clone();

    let panel_hdr = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    panel_hdr.set_margin_start(4); panel_hdr.set_margin_end(4);
    panel_hdr.set_margin_bottom(4);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    panel_hdr.append(&spacer);

    let layout_btn = gtk::ToggleButton::new();
    layout_btn.set_icon_name(if matches!(initial_layout, Layout::Grid) {
        "view-list-symbolic"
    } else {
        "view-grid-symbolic"
    });
    layout_btn.set_tooltip_text(Some("Toggle grid/list view"));
    layout_btn.add_css_class("flat");
    layout_btn.set_active(matches!(initial_layout, Layout::Grid));

    panel_hdr.append(&layout_btn);
    episode_list.append(&panel_hdr);

    // ── Determine active season for auto-expand (task 12.4) ──────────────────
    let active_season: i32 = {
        let mut candidates: Vec<(i32, i64)> = Vec::new();
        for (sn, eps) in &seasons {
            for ep in eps {
                if let Some(id) = ep.id {
                    if let Ok(Some(p)) = prog_repo.get_progress(id) {
                        if !p.completed && p.position_seconds > 0 {
                            candidates.push((*sn, p.last_watched_at));
                        }
                    }
                }
            }
        }
        candidates.sort_by(|a, b| b.1.cmp(&a.1));
        candidates.first()
            .map(|(sn, _)| *sn)
            .unwrap_or_else(|| *seasons.keys().next().unwrap_or(&1))
    };

    // ── Initial render ────────────────────────────────────────────────────────
    rerender_seasons(
        episode_list, &seasons, active_season, highlight_ep_id, &initial_layout,
        &prog_repo, show_id, &show_title, db_path, window, sender,
        episode_list, detail_title, detail_subtitle, state,
    );

    // ── Wire layout toggle to re-render (task 12.6) ───────────────────────────
    let seasons_rc   = Rc::new(seasons);
    let ep_list_lt   = episode_list.clone();
    let db_lt        = db_path.clone();
    let win_lt       = window.clone();
    let send_lt      = sender.clone();
    let state_lt     = state.clone();
    let dt_lt        = detail_title.clone();
    let ds_lt        = detail_subtitle.clone();
    let show_title_lt = show_title.clone();

    layout_btn.connect_toggled(move |btn| {
        let new_layout = if btn.is_active() { Layout::Grid } else { Layout::List };
        // Update icon to reflect current mode
        btn.set_icon_name(if matches!(new_layout, Layout::Grid) {
            "view-list-symbolic"
        } else {
            "view-grid-symbolic"
        });
        state_lt.borrow_mut().layout = new_layout.clone();
        save_pref(&db_lt, "layout", new_layout.to_str());

        let Ok(conn2)  = init_database(&**db_lt) else { return; };
        let prog_repo2 = WatchProgressRepository::new(&conn2);

        rerender_seasons(
            &ep_list_lt, &seasons_rc, active_season, highlight_ep_id, &new_layout,
            &prog_repo2, show_id, &show_title_lt, &db_lt, &win_lt, &send_lt,
            &ep_list_lt, &dt_lt, &ds_lt, &state_lt,
        );
    });
}
