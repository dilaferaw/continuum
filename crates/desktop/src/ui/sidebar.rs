use gtk::prelude::*;
use adw::prelude::*;
use std::rc::Rc;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

extern crate gdk_pixbuf;

use tv_library_core::database::{init_database, EpisodeRepository, WatchProgressRepository};

use crate::{AppState, ShowEntry, BackgroundMsg, load_entries, fmt_dur};
use crate::ui::show_panel::populate_show_panel;
use crate::ui::movies_panel::populate_movies_panel;
use crate::ui::favorites::populate_favorites_panel;
use crate::ui::history::populate_history_panel;

/// Shared registry: episode_id → gtk::Image widget, so ThumbnailReady can update it.
pub type ThumbnailRegistry = Rc<RefCell<HashMap<i64, gtk::Image>>>;

// ── Elapsed-time helper (task 11.5) ──────────────────────────────────────────

/// Format a Unix timestamp as a human-readable elapsed string: "3 days ago", "2h 14m ago", etc.
pub fn fmt_elapsed(first_watched_at: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let secs = (now - first_watched_at).max(0);
    if secs < 3600 {
        let m = secs / 60;
        format!("{}m ago", m.max(1))
    } else if secs < 86400 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        if m > 0 { format!("{}h {}m ago", h, m) } else { format!("{}h ago", h) }
    } else {
        let d = secs / 86400;
        if d == 1 { "1 day ago".to_string() } else { format!("{} days ago", d) }
    }
}

// ── SidebarSection ────────────────────────────────────────────────────────────

pub struct SidebarSection {
    pub container: gtk::Box,
    pub list:      gtk::ListBox,
}

pub fn make_section(label: &str, max_visible: usize, items: Vec<adw::ActionRow>) -> SidebarSection {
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

// ── TV Shows row with progress bar (task 11.3) ───────────────────────────────

fn make_tv_row(entry: &ShowEntry, db_path: &PathBuf, thumb_registry: &ThumbnailRegistry) -> adw::ActionRow {
    let r = entry.show_rating.map(|r| format!("  \u{2605}{:.1}/10", r)).unwrap_or_default();

    // Compute watched/total for the progress bar
    let (watched, total) = if let Ok(conn) = init_database(db_path) {
        let ep_repo   = EpisodeRepository::new(&conn);
        let prog_repo = WatchProgressRepository::new(&conn);
        let eps = ep_repo.get_by_show(entry.show.id.unwrap()).unwrap_or_default();
        let total   = eps.len();
        let watched = eps.iter().filter(|ep| {
            ep.id.and_then(|id| prog_repo.get_progress(id).ok().flatten())
                .map(|p| p.completed).unwrap_or(false)
        }).count();
        (watched, total)
    } else {
        (0, entry.ep_count)
    };

    let pct = if total > 0 { (watched as f64 / total as f64 * 100.0) as u32 } else { 0 };
    let subtitle = format!(
        "{} season(s) \u{2022} {} eps{}  {}%",
        entry.season_count, entry.ep_count, r, pct
    );

    let row = adw::ActionRow::builder()
        .title(&format!("\u{1F4FA} {}", entry.show.title))
        .subtitle(&subtitle)
        .activatable(true)
        .build();

    // Task 15.4 — thumbnail image on the leading side
    let thumb_img = gtk::Image::from_icon_name("video-x-generic-symbolic");
    thumb_img.set_pixel_size(48);
    thumb_img.set_valign(gtk::Align::Center);

    // Look up the first episode's thumbnail_path from DB and load immediately if present
    if let Ok(conn) = init_database(db_path) {
        let ep_repo = EpisodeRepository::new(&conn);
        if let Ok(eps) = ep_repo.get_by_show(entry.show.id.unwrap()) {
            if let Some(first_ep) = eps.first() {
                // Check if thumbnail_path is set via a direct query
                let thumb_path: Option<String> = conn.query_row(
                    "SELECT thumbnail_path FROM episodes WHERE id = ?1",
                    [first_ep.id.unwrap_or(0)],
                    |row| row.get(0),
                ).ok().flatten();

                if let Some(path) = thumb_path {
                    if let Ok(pb) = gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 48, 48, true) {
                        thumb_img.set_from_pixbuf(Some(&pb));
                    }
                }

                // Register in thumbnail registry for future ThumbnailReady updates
                if let Some(ep_id) = first_ep.id {
                    thumb_registry.borrow_mut().insert(ep_id, thumb_img.clone());
                }
            }
        }
    }

    row.add_prefix(&thumb_img);

    // Append a small progress bar as a suffix widget
    if total > 0 {
        let pb = gtk::ProgressBar::new();
        pb.set_fraction((watched as f64 / total as f64).min(1.0));
        pb.set_valign(gtk::Align::Center);
        pb.set_size_request(60, -1);
        row.add_suffix(&pb);
    }

    row
}

// ── Continue Watching row with elapsed time (task 11.5) ──────────────────────

fn make_continue_row(entry: &ShowEntry, db_path: &PathBuf) -> adw::ActionRow {
    let (_, pos) = entry.in_progress_ep.unwrap();

    // Look up first_watched_at for the in-progress episode
    let elapsed = if let Some((ep_id, _)) = entry.in_progress_ep {
        if let Ok(conn) = init_database(db_path) {
            let prog_repo = WatchProgressRepository::new(&conn);
            prog_repo.get_progress(ep_id).ok().flatten()
                .and_then(|p| p.first_watched_at)
                .map(fmt_elapsed)
        } else { None }
    } else { None };

    let subtitle = match elapsed {
        Some(e) => format!("Stopped at {}  \u{2022}  {}", fmt_dur(pos), e),
        None    => format!("Stopped at {}", fmt_dur(pos)),
    };

    adw::ActionRow::builder()
        .title(&format!("\u{25B6} {}", entry.show.title))
        .subtitle(&subtitle)
        .activatable(true)
        .build()
}

// ── Single Movies activatable header (task 11.4) ─────────────────────────────

/// Build the Single Movies section with an activatable header button instead of inline rows.
fn make_movies_section_header(
    movie_count: usize,
    ep_list:     &gtk::ListBox,
    detail_title: &gtk::Label,
    detail_sub:   &gtk::Label,
    db_path:     &Rc<PathBuf>,
    window:      &adw::ApplicationWindow,
    sender:      &std::sync::mpsc::SyncSender<BackgroundMsg>,
    state:       &Rc<RefCell<AppState>>,
) -> gtk::Box {
    let container = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let btn = gtk::Button::new();
    btn.add_css_class("flat");

    let btn_inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    btn_inner.set_margin_top(8); btn_inner.set_margin_bottom(4);
    btn_inner.set_margin_start(12); btn_inner.set_margin_end(12);

    let lbl = gtk::Label::new(Some(&format!("\u{1F3AC} Single Movies ({})", movie_count)));
    lbl.add_css_class("caption-heading");
    lbl.set_halign(gtk::Align::Start);
    lbl.set_hexpand(true);
    btn_inner.append(&lbl);

    let chevron = gtk::Label::new(Some("\u{203A}"));
    chevron.add_css_class("dim-label");
    btn_inner.append(&chevron);

    btn.set_child(Some(&btn_inner));

    let ep_l  = ep_list.clone();
    let dt    = detail_title.clone();
    let ds    = detail_sub.clone();
    let db    = db_path.clone();
    let win   = window.clone();
    let send  = sender.clone();
    let state = state.clone();

    btn.connect_clicked(move |_| {
        // Populate movies panel in the detail area (task 13)
        populate_movies_panel(&ep_l, &dt, &ds, &db, &win, &send, &state);
    });

    container.append(&btn);
    container
}

// ── Favorites stub (task 11.6) ────────────────────────────────────────────────

fn make_favorites_section(
    ep_list:      &gtk::ListBox,
    detail_title: &gtk::Label,
    detail_sub:   &gtk::Label,
    db_path:      &Rc<PathBuf>,
    window:       &adw::ApplicationWindow,
    sender:       &std::sync::mpsc::SyncSender<BackgroundMsg>,
    state:        &Rc<RefCell<AppState>>,
) -> gtk::Box {
    let container = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let btn = gtk::Button::new();
    btn.add_css_class("flat");

    let btn_inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    btn_inner.set_margin_top(8); btn_inner.set_margin_bottom(4);
    btn_inner.set_margin_start(12); btn_inner.set_margin_end(12);

    let lbl = gtk::Label::new(Some("\u{2605} Favorites"));
    lbl.add_css_class("caption-heading");
    lbl.set_halign(gtk::Align::Start);
    lbl.set_hexpand(true);
    btn_inner.append(&lbl);

    let chevron = gtk::Label::new(Some("\u{203A}"));
    chevron.add_css_class("dim-label");
    btn_inner.append(&chevron);

    btn.set_child(Some(&btn_inner));

    let ep_l  = ep_list.clone();
    let dt    = detail_title.clone();
    let ds    = detail_sub.clone();
    let db    = db_path.clone();
    let win   = window.clone();
    let send  = sender.clone();
    let state = state.clone();

    btn.connect_clicked(move |_| {
        // Task 16 — populate favorites panel
        populate_favorites_panel(&ep_l, &dt, &ds, &db, &win, &send, &state);
    });

    container.append(&btn);
    container
}

// ── History stub (task 11.7) ──────────────────────────────────────────────────

fn make_history_section(
    ep_list:      &gtk::ListBox,
    detail_title: &gtk::Label,
    detail_sub:   &gtk::Label,
    db_path:      &Rc<PathBuf>,
    window:       &adw::ApplicationWindow,
    sender:       &std::sync::mpsc::SyncSender<BackgroundMsg>,
    state:        &Rc<RefCell<AppState>>,
) -> gtk::Box {
    let container = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let btn = gtk::Button::new();
    btn.add_css_class("flat");

    let btn_inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    btn_inner.set_margin_top(8); btn_inner.set_margin_bottom(4);
    btn_inner.set_margin_start(12); btn_inner.set_margin_end(12);

    let lbl = gtk::Label::new(Some("\u{1F4DC} History"));
    lbl.add_css_class("caption-heading");
    lbl.set_halign(gtk::Align::Start);
    lbl.set_hexpand(true);
    btn_inner.append(&lbl);

    let chevron = gtk::Label::new(Some("\u{203A}"));
    chevron.add_css_class("dim-label");
    btn_inner.append(&chevron);

    btn.set_child(Some(&btn_inner));

    let ep_l  = ep_list.clone();
    let dt    = detail_title.clone();
    let ds    = detail_sub.clone();
    let db    = db_path.clone();
    let win   = window.clone();
    let send  = sender.clone();
    let state = state.clone();

    btn.connect_clicked(move |_| {
        // Task 17 — populate history panel
        populate_history_panel(&ep_l, &dt, &ds, &db, &win, &send, &state);
    });

    container.append(&btn);
    container
}

// ── rebuild_sidebar (tasks 11.1 – 11.7) ──────────────────────────────────────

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

pub fn rebuild_sidebar(
    sidebar:      &gtk::Box,
    db_path:      &Rc<PathBuf>,
    ep_list:      &gtk::ListBox,
    detail_title: &gtk::Label,
    detail_sub:   &gtk::Label,
    window:       &adw::ApplicationWindow,
    sender:       &std::sync::mpsc::SyncSender<BackgroundMsg>,
    state:        &Rc<RefCell<AppState>>,
) {
    rebuild_sidebar_with_registry(sidebar, db_path, ep_list, detail_title, detail_sub, window, sender, state, &Rc::new(RefCell::new(HashMap::new())));
}

pub fn rebuild_sidebar_with_registry(
    sidebar:      &gtk::Box,
    db_path:      &Rc<PathBuf>,
    ep_list:      &gtk::ListBox,
    detail_title: &gtk::Label,
    detail_sub:   &gtk::Label,
    window:       &adw::ApplicationWindow,
    sender:       &std::sync::mpsc::SyncSender<BackgroundMsg>,
    state:        &Rc<RefCell<AppState>>,
    thumb_registry: &ThumbnailRegistry,
) {
    while let Some(child) = sidebar.first_child() { sidebar.remove(&child); }

    let entries    = Rc::new(load_entries(db_path));
    let title_map: Rc<HashMap<i64, String>> = Rc::new(
        entries.iter().map(|e| (e.show.id.unwrap(), e.show.title.clone())).collect()
    );

    // ── Continue Watching rows (with elapsed time) ────────────────────────────
    let continue_rows: Vec<adw::ActionRow> = entries.iter()
        .filter(|e| e.in_progress_ep.is_some() && !e.is_fully_watched)
        .map(|e| make_continue_row(e, db_path))
        .collect();

    // ── TV Shows rows (with progress bar) ─────────────────────────────────────
    let tv_rows: Vec<adw::ActionRow> = entries.iter()
        .filter(|e| !e.is_movie)
        .map(|e| make_tv_row(e, db_path, thumb_registry))
        .collect();

    // ── Finished rows ─────────────────────────────────────────────────────────
    let finished_rows: Vec<adw::ActionRow> = entries.iter()
        .filter(|e| e.is_fully_watched)
        .map(|e| {
            let r = e.show_rating.map(|r| format!("  \u{2605}{:.1}/10", r)).unwrap_or_default();
            adw::ActionRow::builder()
                .title(&format!("\u{2705} {}", e.show.title))
                .subtitle(&format!("Finished{}", r))
                .activatable(true).build()
        }).collect();

    // ── ID lists for click handlers ───────────────────────────────────────────
    let continue_ids: Rc<Vec<(i64, Option<i64>)>> = Rc::new(
        entries.iter().filter(|e| e.in_progress_ep.is_some() && !e.is_fully_watched)
            .map(|e| (e.show.id.unwrap(), e.in_progress_ep.map(|(id, _)| id))).collect()
    );
    let tv_ids: Rc<Vec<i64>> = Rc::new(
        entries.iter().filter(|e| !e.is_movie).map(|e| e.show.id.unwrap()).collect()
    );
    let finished_ids: Rc<Vec<i64>> = Rc::new(
        entries.iter().filter(|e| e.is_fully_watched).map(|e| e.show.id.unwrap()).collect()
    );
    let movie_count = entries.iter().filter(|e| e.is_movie).count();

    // ── Build sections ────────────────────────────────────────────────────────
    let sec_continue = make_section("Continue Watching", 3, continue_rows);
    let sec_tv       = make_section("TV Shows",         10, tv_rows);
    let sec_finished = make_section("Finished",          3, finished_rows);

    // Tab order: Continue Watching → TV Shows → Single Movies → Finished → Favorites → History
    sidebar.append(&sec_continue.container);
    sidebar.append(&sec_tv.container);

    // Single Movies — activatable header (task 11.4)
    sidebar.append(&make_movies_section_header(
        movie_count, ep_list, detail_title, detail_sub, db_path, window, sender, state,
    ));

    sidebar.append(&sec_finished.container);

    // Favorites (task 11.6)
    sidebar.append(&make_favorites_section(
        ep_list, detail_title, detail_sub, db_path, window, sender, state,
    ));

    // History (task 11.7)
    sidebar.append(&make_history_section(
        ep_list, detail_title, detail_sub, db_path, window, sender, state,
    ));

    // ── Wire click handlers ───────────────────────────────────────────────────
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
                    // Use populate_show_panel for TV shows (task 12), populate_episode_panel for others
                    populate_show_panel(show_id, title, highlight, &ep_l, &dt, &ds, &db, &win, &send, &state);
                }
            });
        }};
    }

    wire!(sec_continue, continue_ids, |v: &(i64, Option<i64>)| *v);
    wire!(sec_tv,       tv_ids,       |v: &i64| (*v, None));
    wire!(sec_finished, finished_ids, |v: &i64| (*v, None));
}
