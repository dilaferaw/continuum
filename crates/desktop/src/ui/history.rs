use gtk::prelude::*;
use adw::prelude::*;
use gtk::glib;
use std::rc::Rc;
use std::cell::RefCell;
use std::path::PathBuf;

use tv_library_core::database::{init_database, WatchProgressRepository, HistoryEntry};

use crate::{AppState, BackgroundMsg, fmt_dur};

// ── Sort options ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum HistorySort {
    DateWatched,
    TimeToFinish,
    Rating,
    CompletionRate,
    TitleAZ,
}

fn sort_entries(entries: &mut Vec<HistoryEntry>, sort: HistorySort) {
    match sort {
        HistorySort::DateWatched => {
            entries.sort_by(|a, b| b.last_watched_at.cmp(&a.last_watched_at));
        }
        HistorySort::TimeToFinish => {
            entries.sort_by(|a, b| {
                let dur_a = a.first_watched_at.map(|f| a.last_watched_at - f).unwrap_or(0);
                let dur_b = b.first_watched_at.map(|f| b.last_watched_at - f).unwrap_or(0);
                dur_a.cmp(&dur_b)
            });
        }
        HistorySort::Rating => {
            entries.sort_by(|a, b| {
                b.rating.unwrap_or(-1).cmp(&a.rating.unwrap_or(-1))
            });
        }
        HistorySort::CompletionRate => {
            // Movies are always 100%; TV shows sort by ep_num (proxy for completion)
            entries.sort_by(|a, b| {
                let rate_a = if a.is_movie { i32::MAX } else { a.ep_num };
                let rate_b = if b.is_movie { i32::MAX } else { b.ep_num };
                rate_b.cmp(&rate_a)
            });
        }
        HistorySort::TitleAZ => {
            entries.sort_by(|a, b| a.show_title.cmp(&b.show_title));
        }
    }
}

// ── Row builder ───────────────────────────────────────────────────────────────

fn make_history_row(entry: &HistoryEntry) -> adw::ActionRow {
    let ep_label = if entry.is_movie {
        entry.show_title.clone()
    } else {
        let title = entry.ep_title.as_deref().filter(|t| !t.is_empty())
            .map(|t| format!("S{:02}E{:02} – {}", entry.season_num, entry.ep_num, t))
            .unwrap_or_else(|| format!("S{:02}E{:02}", entry.season_num, entry.ep_num));
        format!("{} — {}", entry.show_title, title)
    };

    let mut parts: Vec<String> = Vec::new();
    if let Some(dur) = entry.duration { parts.push(fmt_dur(dur)); }
    if let Some(r) = entry.rating { parts.push(format!("\u{2605}{}/10", r)); }
    if entry.file_deleted { parts.push("(file deleted)".to_string()); }

    let subtitle = parts.join("  \u{2022}  ");

    adw::ActionRow::builder()
        .title(&ep_label)
        .subtitle(&subtitle)
        .activatable(false)
        .build()
}

// ── populate_history_panel ────────────────────────────────────────────────────

/// Task 17.1 – 17.5: populate the History detail panel.
pub fn populate_history_panel(
    episode_list:  &gtk::ListBox,
    detail_title:  &gtk::Label,
    detail_sub:    &gtk::Label,
    db_path:       &Rc<PathBuf>,
    window:        &adw::ApplicationWindow,
    sender:        &std::sync::mpsc::SyncSender<BackgroundMsg>,
    state:         &Rc<RefCell<AppState>>,
) {
    detail_title.set_text("History");
    detail_sub.set_text("");
    while let Some(child) = episode_list.first_child() { episode_list.remove(&child); }

    let Ok(conn)  = init_database(&**db_path) else { return; };
    let prog_repo = WatchProgressRepository::new(&conn);
    let all_entries = prog_repo.get_history().unwrap_or_default();

    // Task 17.3 — sort dropdown at the top
    let sort_labels = gtk::StringList::new(&[
        "Date Watched",
        "Time to Finish",
        "Rating",
        "Completion Rate",
        "Title A\u{2013}Z",
    ]);
    let sort_dropdown = gtk::DropDown::new(Some(sort_labels), gtk::Expression::NONE);
    sort_dropdown.set_margin_top(8);
    sort_dropdown.set_margin_bottom(8);
    sort_dropdown.set_margin_start(12);
    sort_dropdown.set_margin_end(12);
    sort_dropdown.set_halign(gtk::Align::Start);

    // Wrap entries in Rc<RefCell> so the sort callback can re-render
    let entries_rc: Rc<RefCell<Vec<HistoryEntry>>> = Rc::new(RefCell::new(all_entries));

    // Container for the two section list boxes (TV Shows + Movies)
    let sections_box = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let render_sections = {
        let entries_rc  = entries_rc.clone();
        let sections_box = sections_box.clone();
        move |sort: HistorySort| {
            // Clear previous sections
            while let Some(child) = sections_box.first_child() { sections_box.remove(&child); }

            let mut entries = entries_rc.borrow().clone();
            sort_entries(&mut entries, sort);

            let tv_entries: Vec<&HistoryEntry>    = entries.iter().filter(|e| !e.is_movie).collect();
            let movie_entries: Vec<&HistoryEntry> = entries.iter().filter(|e| e.is_movie).collect();

            // Task 17.2 — TV Shows section
            if !tv_entries.is_empty() {
                let hdr = gtk::Label::new(Some("TV Shows"));
                hdr.add_css_class("caption-heading");
                hdr.set_halign(gtk::Align::Start);
                hdr.set_margin_top(12); hdr.set_margin_bottom(4); hdr.set_margin_start(12);
                sections_box.append(&hdr);

                let tv_list = gtk::ListBox::new();
                tv_list.set_selection_mode(gtk::SelectionMode::None);
                tv_list.add_css_class("boxed-list");
                tv_list.set_margin_start(12); tv_list.set_margin_end(12);
                for entry in &tv_entries {
                    tv_list.append(&make_history_row(entry));
                }
                sections_box.append(&tv_list);
            }

            // Task 17.2 — Movies section
            if !movie_entries.is_empty() {
                let hdr = gtk::Label::new(Some("Movies"));
                hdr.add_css_class("caption-heading");
                hdr.set_halign(gtk::Align::Start);
                hdr.set_margin_top(12); hdr.set_margin_bottom(4); hdr.set_margin_start(12);
                sections_box.append(&hdr);

                let movie_list = gtk::ListBox::new();
                movie_list.set_selection_mode(gtk::SelectionMode::None);
                movie_list.add_css_class("boxed-list");
                movie_list.set_margin_start(12); movie_list.set_margin_end(12);
                for entry in &movie_entries {
                    movie_list.append(&make_history_row(entry));
                }
                sections_box.append(&movie_list);
            }

            if tv_entries.is_empty() && movie_entries.is_empty() {
                let row = adw::ActionRow::builder().title("No history yet").build();
                let placeholder_list = gtk::ListBox::new();
                placeholder_list.set_selection_mode(gtk::SelectionMode::None);
                placeholder_list.add_css_class("boxed-list");
                placeholder_list.set_margin_start(12); placeholder_list.set_margin_end(12);
                placeholder_list.append(&row);
                sections_box.append(&placeholder_list);
            }
        }
    };

    // Initial render
    render_sections(HistorySort::DateWatched);

    // Wire sort dropdown
    let render_on_sort = {
        let render_sections = render_sections.clone();
        move |dropdown: &gtk::DropDown, _: &glib::ParamSpec| {
            let sort = match dropdown.selected() {
                1 => HistorySort::TimeToFinish,
                2 => HistorySort::Rating,
                3 => HistorySort::CompletionRate,
                4 => HistorySort::TitleAZ,
                _ => HistorySort::DateWatched,
            };
            render_sections(sort);
        }
    };
    sort_dropdown.connect_notify_local(Some("selected"), render_on_sort);

    // Task 17.5 — "Clear History" destructive button at the bottom
    let clear_btn = gtk::Button::with_label("Clear History");
    clear_btn.add_css_class("destructive-action");
    clear_btn.set_margin_top(16);
    clear_btn.set_margin_bottom(8);
    clear_btn.set_margin_start(12);
    clear_btn.set_margin_end(12);
    clear_btn.set_halign(gtk::Align::Start);

    let db_c    = db_path.clone();
    let win_c   = window.clone();
    let send_c  = sender.clone();
    let state_c = state.clone();
    let ep_l_c  = episode_list.clone();
    let dt_c    = detail_title.clone();
    let ds_c    = detail_sub.clone();

    clear_btn.connect_clicked(move |_| {
        let dialog = adw::MessageDialog::new(
            Some(&win_c),
            Some("Clear History?"),
            Some("This will permanently delete all watch history. This cannot be undone."),
        );
        dialog.add_response("cancel",  "Cancel");
        dialog.add_response("confirm", "Clear History");
        dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));

        let db2    = db_c.clone();
        let win2   = win_c.clone();
        let send2  = send_c.clone();
        let state2 = state_c.clone();
        let ep_l2  = ep_l_c.clone();
        let dt2    = dt_c.clone();
        let ds2    = ds_c.clone();

        dialog.connect_response(None, move |_, resp| {
            if resp == "confirm" {
                if let Ok(conn) = init_database(&*db2) {
                    let _ = WatchProgressRepository::new(&conn).clear_history();
                }
                // Rebuild sidebar and re-populate history panel (now empty)
                // We need a sidebar reference — use a fresh call via rebuild_sidebar
                // For now, just clear the panel and show empty state
                dt2.set_text("History");
                ds2.set_text("");
                while let Some(child) = ep_l2.first_child() { ep_l2.remove(&child); }
                let row = adw::ActionRow::builder().title("No history yet").build();
                let placeholder_list = gtk::ListBox::new();
                placeholder_list.set_selection_mode(gtk::SelectionMode::None);
                placeholder_list.add_css_class("boxed-list");
                placeholder_list.set_margin_start(12); placeholder_list.set_margin_end(12);
                placeholder_list.append(&row);
                ep_l2.append(&placeholder_list);
                let _ = (&win2, &send2, &state2);
            }
        });
        dialog.present();
    });

    // Assemble the panel: sort dropdown → sections → clear button
    episode_list.append(&sort_dropdown);
    episode_list.append(&sections_box);
    episode_list.append(&clear_btn);
}
