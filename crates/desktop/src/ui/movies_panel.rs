use gtk::prelude::*;
use adw::prelude::*;
use std::rc::Rc;
use std::cell::RefCell;
use std::path::PathBuf;

use tv_library_core::database::{init_database, ShowRepository, EpisodeRepository, WatchProgressRepository};
use tv_library_core::models::episode::MediaType;

use crate::{AppState, BackgroundMsg, MovieSort, Layout, fmt_dur, save_pref, check_and_play};
use crate::ui::context_menu::{show_context_panel, ContextEpisode};

// ── Movie entry (in-memory, no DB round-trip on sort) ────────────────────────

#[derive(Clone)]
struct MovieEntry {
    show_id:    i64,
    title:      String,
    ep_id:      i64,
    file_path:  String,
    duration:   Option<i32>,
    quality:    Option<String>,
    file_size:  Option<i64>,
    completed:  bool,
    position:   i32,
    rating:     Option<i32>,
    created_at: i64,
}

fn load_movies(db_path: &PathBuf) -> Vec<MovieEntry> {
    let Ok(conn)  = init_database(db_path) else { return vec![]; };
    let show_repo = ShowRepository::new(&conn);
    let ep_repo   = EpisodeRepository::new(&conn);
    let prog_repo = WatchProgressRepository::new(&conn);

    let mut out = Vec::new();
    for show in show_repo.get_all().unwrap_or_default() {
        let eps = ep_repo.get_by_show(show.id.unwrap()).unwrap_or_default();
        for ep in eps {
            if !matches!(ep.media_type, MediaType::Movie) { continue; }
            let ep_id = ep.id.unwrap_or(0);
            let prog  = prog_repo.get_progress(ep_id).ok().flatten();
            out.push(MovieEntry {
                show_id:   show.id.unwrap(),
                title:     show.title.clone(),
                ep_id,
                file_path: ep.file_path.clone(),
                duration:  ep.duration_seconds,
                quality:   ep.quality.clone(),
                file_size: ep.file_size,
                completed: prog.as_ref().map(|p| p.completed).unwrap_or(false),
                position:  prog.as_ref().map(|p| p.position_seconds).unwrap_or(0),
                rating:    prog.as_ref().and_then(|p| p.rating),
                created_at: ep.created_at,
            });
        }
    }
    out
}

fn sort_movies(movies: &mut Vec<MovieEntry>, sort: &MovieSort) {
    match sort {
        MovieSort::NameAsc      => movies.sort_by(|a, b| a.title.cmp(&b.title)),
        MovieSort::NameDesc     => movies.sort_by(|a, b| b.title.cmp(&a.title)),
        MovieSort::SizeDesc     => movies.sort_by(|a, b| b.file_size.unwrap_or(0).cmp(&a.file_size.unwrap_or(0))),
        MovieSort::SizeAsc      => movies.sort_by(|a, b| a.file_size.unwrap_or(0).cmp(&b.file_size.unwrap_or(0))),
        MovieSort::DurationDesc => movies.sort_by(|a, b| b.duration.unwrap_or(0).cmp(&a.duration.unwrap_or(0))),
        MovieSort::DurationAsc  => movies.sort_by(|a, b| a.duration.unwrap_or(0).cmp(&b.duration.unwrap_or(0))),
        MovieSort::QualityDesc  => movies.sort_by(|a, b| b.quality.cmp(&a.quality)),
        MovieSort::DateAdded    => movies.sort_by(|a, b| b.created_at.cmp(&a.created_at)),
    }
}

// ── Row builder ───────────────────────────────────────────────────────────────

fn make_movie_row(
    m:       &MovieEntry,
    db_path: &Rc<PathBuf>,
    window:  &adw::ApplicationWindow,
    sender:  &std::sync::mpsc::SyncSender<BackgroundMsg>,
    ep_list: &gtk::ListBox,
    dt:      &gtk::Label,
    ds:      &gtk::Label,
    state:   &Rc<RefCell<AppState>>,
) -> adw::ActionRow {
    let status = if m.completed { "\u{2705}" } else if m.position > 30 { "\u{25B6}" } else { "\u{25CB}" };
    let mut parts: Vec<String> = Vec::new();
    if let Some(d) = m.duration { parts.push(fmt_dur(d)); }
    if let Some(q) = &m.quality { parts.push(q.clone()); }
    if m.completed { parts.push("Watched".to_string()); }
    else if m.position > 30 {
        if let Some(d) = m.duration {
            let pct = (m.position as f64 / d as f64 * 100.0) as i32;
            parts.push(format!("{}%", pct));
        }
    }
    if let Some(r) = m.rating { parts.push(format!("\u{2605}{}/10", r)); }

    let row = adw::ActionRow::builder()
        .title(&format!("{} {}", status, m.title))
        .subtitle(&parts.join("  \u{2022}  "))
        .activatable(true)
        .build();

    // 14.2 — row click opens context panel
    {
        let fp_ctx    = m.file_path.clone();
        let db_ctx    = db_path.clone();
        let win_ctx   = window.clone();
        let send_ctx  = sender.clone();
        let ep_l_ctx  = ep_list.clone();
        let dt_ctx    = dt.clone();
        let ds_ctx    = ds.clone();
        let state_ctx = state.clone();
        let title_ctx = m.title.clone();
        let ep_id_ctx = m.ep_id;
        let show_id_ctx = m.show_id;
        let dur_ctx   = m.duration.unwrap_or(0);
        let pos_ctx   = m.position;
        let comp_ctx  = m.completed;
        row.connect_activated(move |row| {
            let ctx_ep = ContextEpisode {
                ep_id:      ep_id_ctx,
                show_id:    show_id_ctx,
                show_title: title_ctx.clone(),
                season_num: 0,
                ep_num:     0,
                file_path:  fp_ctx.clone(),
                duration:   dur_ctx,
                position:   pos_ctx,
                completed:  comp_ctx,
            };
            show_context_panel(row, ctx_ep, &ep_l_ctx, &dt_ctx, &ds_ctx,
                &db_ctx, &win_ctx, &send_ctx, &state_ctx);
        });
    }

    let play_btn = gtk::Button::from_icon_name("media-playback-start-symbolic");
    play_btn.set_valign(gtk::Align::Center);
    play_btn.add_css_class("flat");
    play_btn.set_tooltip_text(Some("Play"));

    let fp     = m.file_path.clone();
    let ep_id  = m.ep_id;
    let show_id = m.show_id;
    let title  = m.title.clone();
    let dur    = m.duration.unwrap_or(0);
    let has_p  = m.position > 30 && !m.completed;
    let sv_pos = m.position;
    let db_c   = db_path.clone();
    let win_c  = window.clone();
    let send_c = sender.clone();

    play_btn.connect_clicked(move |_| {
        check_and_play(fp.clone(), ep_id, 0, 0, show_id, title.clone(),
            dur, db_c.clone(), win_c.clone(), send_c.clone(), has_p, sv_pos);
    });
    row.add_suffix(&play_btn);
    row
}

// ── Grid card builder (task 13.4) ─────────────────────────────────────────────

fn make_movie_card(
    m:       &MovieEntry,
    db_path: &Rc<PathBuf>,
    window:  &adw::ApplicationWindow,
    sender:  &std::sync::mpsc::SyncSender<BackgroundMsg>,
) -> gtk::Box {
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

    let title_lbl = gtk::Label::new(Some(&m.title));
    title_lbl.set_wrap(true);
    title_lbl.set_max_width_chars(20);
    title_lbl.set_halign(gtk::Align::Center);
    title_lbl.add_css_class("caption");
    card.append(&title_lbl);

    let status = if m.completed { "\u{2705} Watched" } else if m.position > 30 { "\u{25B6} In progress" } else { "" };
    if !status.is_empty() {
        let st_lbl = gtk::Label::new(Some(status));
        st_lbl.add_css_class("dim-label");
        st_lbl.add_css_class("caption");
        st_lbl.set_halign(gtk::Align::Center);
        card.append(&st_lbl);
    }

    let play_btn = gtk::Button::from_icon_name("media-playback-start-symbolic");
    play_btn.add_css_class("flat");
    play_btn.set_halign(gtk::Align::Center);
    play_btn.set_margin_bottom(4);

    let fp     = m.file_path.clone();
    let ep_id  = m.ep_id;
    let show_id = m.show_id;
    let title  = m.title.clone();
    let dur    = m.duration.unwrap_or(0);
    let has_p  = m.position > 30 && !m.completed;
    let sv_pos = m.position;
    let db_c   = db_path.clone();
    let win_c  = window.clone();
    let send_c = sender.clone();

    play_btn.connect_clicked(move |_| {
        check_and_play(fp.clone(), ep_id, 0, 0, show_id, title.clone(),
            dur, db_c.clone(), win_c.clone(), send_c.clone(), has_p, sv_pos);
    });
    card.append(&play_btn);
    card
}

// ── populate_movies_panel (tasks 13.1 – 13.5) ────────────────────────────────

pub fn populate_movies_panel(
    episode_list:  &gtk::ListBox,
    detail_title:  &gtk::Label,
    detail_sub:    &gtk::Label,
    db_path:       &Rc<PathBuf>,
    window:        &adw::ApplicationWindow,
    sender:        &std::sync::mpsc::SyncSender<BackgroundMsg>,
    state:         &Rc<RefCell<AppState>>,
) {
    detail_title.set_text("Single Movies");
    while let Some(child) = episode_list.first_child() { episode_list.remove(&child); }

    let mut movies = load_movies(db_path);
    let current_sort   = state.borrow().movie_sort.clone();
    let current_layout = state.borrow().layout.clone();
    sort_movies(&mut movies, &current_sort);

    let movie_count = movies.len();
    detail_sub.set_text(&format!("{} movie{}", movie_count, if movie_count == 1 { "" } else { "s" }));

    if movies.is_empty() {
        let row = adw::ActionRow::builder().title("No movies found").build();
        episode_list.append(&row);
        return;
    }

    // ── Controls row: sort dropdown + layout toggle ───────────────────────────
    let ctrl_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    ctrl_row.set_margin_top(4); ctrl_row.set_margin_bottom(4);
    ctrl_row.set_margin_start(8); ctrl_row.set_margin_end(8);

    // Sort dropdown (task 13.3)
    let sort_labels = gtk::StringList::new(&[
        "Name A–Z", "Name Z–A", "Size ↓", "Size ↑",
        "Duration ↓", "Duration ↑", "Quality ↓", "Date Added",
    ]);
    let sort_values = [
        MovieSort::NameAsc, MovieSort::NameDesc,
        MovieSort::SizeDesc, MovieSort::SizeAsc,
        MovieSort::DurationDesc, MovieSort::DurationAsc,
        MovieSort::QualityDesc, MovieSort::DateAdded,
    ];
    let initial_idx = sort_values.iter().position(|s| s == &current_sort).unwrap_or(0) as u32;
    let sort_dd = gtk::DropDown::new(Some(sort_labels), gtk::Expression::NONE);
    sort_dd.set_selected(initial_idx);

    let movies_cell: Rc<RefCell<Vec<MovieEntry>>> = Rc::new(RefCell::new(movies.clone()));
    let ep_l_s   = episode_list.clone();
    let db_s     = db_path.clone();
    let win_s    = window.clone();
    let send_s   = sender.clone();
    let state_s  = state.clone();
    let dt_s     = detail_title.clone();
    let ds_s     = detail_sub.clone();

    sort_dd.connect_selected_notify(move |dd| {
        let idx = dd.selected() as usize;
        let new_sort = sort_values.get(idx).cloned().unwrap_or(MovieSort::NameAsc);
        state_s.borrow_mut().movie_sort = new_sort.clone();
        save_pref(&db_s, "movie_sort", new_sort.to_str());

        let mut ms = movies_cell.borrow().clone();
        sort_movies(&mut ms, &new_sort);
        *movies_cell.borrow_mut() = ms.clone();

        let layout = state_s.borrow().layout.clone();
        render_movies(&ep_l_s, &ms, &layout, &db_s, &win_s, &send_s, &dt_s, &ds_s, &state_s);
    });

    let sort_lbl = gtk::Label::new(Some("Sort:"));
    sort_lbl.add_css_class("dim-label");
    ctrl_row.append(&sort_lbl);
    ctrl_row.append(&sort_dd);

    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    ctrl_row.append(&spacer);

    // Layout toggle (task 13.4)
    let layout_btn = gtk::ToggleButton::new();
    layout_btn.set_icon_name("view-grid-symbolic");
    layout_btn.set_tooltip_text(Some("Toggle grid/list view"));
    layout_btn.add_css_class("flat");
    layout_btn.set_active(matches!(current_layout, Layout::Grid));

    let movies_for_layout = movies.clone();
    let ep_l_l   = episode_list.clone();
    let db_l     = db_path.clone();
    let win_l    = window.clone();
    let send_l   = sender.clone();
    let state_l  = state.clone();
    let dt_l     = detail_title.clone();
    let ds_l     = detail_sub.clone();

    layout_btn.connect_toggled(move |btn| {
        let new_layout = if btn.is_active() { Layout::Grid } else { Layout::List };
        state_l.borrow_mut().layout = new_layout.clone();
        save_pref(&db_l, "layout", new_layout.to_str());
        render_movies(&ep_l_l, &movies_for_layout, &new_layout, &db_l, &win_l, &send_l, &dt_l, &ds_l, &state_l);
    });
    ctrl_row.append(&layout_btn);

    episode_list.append(&ctrl_row);

    // Initial render
    render_movies(episode_list, &movies, &current_layout, db_path, window, sender, detail_title, detail_sub, state);
}

/// Re-render the movie list in the current layout, clearing everything below the controls row.
fn render_movies(
    episode_list: &gtk::ListBox,
    movies:       &[MovieEntry],
    layout:       &Layout,
    db_path:      &Rc<PathBuf>,
    window:       &adw::ApplicationWindow,
    sender:       &std::sync::mpsc::SyncSender<BackgroundMsg>,
    detail_title: &gtk::Label,
    detail_sub:   &gtk::Label,
    state:        &Rc<RefCell<AppState>>,
) {
    // Remove all children except the first (controls row)
    let mut to_remove = Vec::new();
    let mut child = episode_list.first_child();
    let mut first = true;
    while let Some(c) = child {
        if first { first = false; } else { to_remove.push(c.clone()); }
        child = c.next_sibling();
    }
    for c in to_remove { episode_list.remove(&c); }

    match layout {
        Layout::List => {
            for m in movies {
                let row = make_movie_row(m, db_path, window, sender, episode_list, detail_title, detail_sub, state);
                episode_list.append(&row);
            }
        }
        Layout::Grid => {
            // Wrap cards in a FlowBox (task 13.4)
            let flow = gtk::FlowBox::new();
            flow.set_min_children_per_line(2);
            flow.set_max_children_per_line(6);
            flow.set_selection_mode(gtk::SelectionMode::None);
            flow.set_homogeneous(true);
            for m in movies {
                let card = make_movie_card(m, db_path, window, sender);
                flow.insert(&card, -1);
            }
            // Wrap in a ListBoxRow so it fits in the ListBox
            let wrapper_row = gtk::ListBoxRow::new();
            wrapper_row.set_child(Some(&flow));
            wrapper_row.set_activatable(false);
            episode_list.append(&wrapper_row);
        }
    }
}
