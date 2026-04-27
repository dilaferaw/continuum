use gtk::prelude::*;
use adw::prelude::*;
use std::rc::Rc;
use std::cell::RefCell;
use std::path::PathBuf;
use std::collections::HashMap;

use tv_library_core::database::{init_database, ShowRepository, EpisodeRepository, WatchProgressRepository};

use crate::{AppState, BackgroundMsg, fmt_dur, check_and_play};
use crate::ui::show_panel::populate_show_panel;

/// Task 16.1 – 16.4: populate the Favorites detail panel.
pub fn populate_favorites_panel(
    episode_list:  &gtk::ListBox,
    detail_title:  &gtk::Label,
    detail_sub:    &gtk::Label,
    db_path:       &Rc<PathBuf>,
    window:        &adw::ApplicationWindow,
    sender:        &std::sync::mpsc::SyncSender<BackgroundMsg>,
    state:         &Rc<RefCell<AppState>>,
) {
    detail_title.set_text("Favorites");
    detail_sub.set_text("");
    while let Some(child) = episode_list.first_child() { episode_list.remove(&child); }

    // Task 16.2 — query all favorited episodes grouped by show title
    let Ok(conn)  = init_database(&**db_path) else { return; };
    let show_repo = ShowRepository::new(&conn);
    let ep_repo   = EpisodeRepository::new(&conn);
    let prog_repo = WatchProgressRepository::new(&conn);

    // get_favorited returns Vec<(show_id, episode_id)>
    let favorited = prog_repo.get_favorited().unwrap_or_default();

    if favorited.is_empty() {
        // Task 16.4 — "No favorites yet"
        let row = adw::ActionRow::builder().title("No favorites yet").build();
        episode_list.append(&row);
        return;
    }

    // Build show_id → title map
    let show_titles: HashMap<i64, String> = show_repo.get_all().unwrap_or_default()
        .into_iter().filter_map(|s| s.id.map(|id| (id, s.title))).collect();

    // Group by show
    let mut by_show: std::collections::BTreeMap<String, Vec<(i64, i64)>> = std::collections::BTreeMap::new();
    for (show_id, ep_id) in &favorited {
        let title = show_titles.get(show_id).cloned().unwrap_or_else(|| "Unknown".to_string());
        by_show.entry(title).or_default().push((*show_id, *ep_id));
    }

    // Task 16.3 — render as ActionRow list with play button
    for (show_title, eps) in &by_show {
        // Section header
        let hdr = gtk::Label::new(Some(show_title));
        hdr.add_css_class("caption-heading");
        hdr.set_halign(gtk::Align::Start);
        hdr.set_margin_top(12); hdr.set_margin_bottom(4); hdr.set_margin_start(12);
        episode_list.append(&hdr);

        for (show_id, ep_id) in eps {
            let show_id = *show_id;
            let ep_id   = *ep_id;

            // Get episode details
            let eps_for_show = ep_repo.get_by_show(show_id).unwrap_or_default();
            let Some(ep) = eps_for_show.iter().find(|e| e.id == Some(ep_id)) else { continue; };

            let prog = prog_repo.get_progress(ep_id).ok().flatten();
            let completed = prog.as_ref().map(|p| p.completed).unwrap_or(false);
            let position  = prog.as_ref().map(|p| p.position_seconds).unwrap_or(0);
            let dur_total = ep.duration_seconds.unwrap_or(0);

            let status = if completed { "\u{2705}" } else if position > 30 { "\u{25B6}" } else { "\u{25CB}" };
            let ep_label = ep.title.as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| format!("E{:02} \u{2013} {}", ep.episode_number, t))
                .unwrap_or_else(|| format!("Episode {:02}", ep.episode_number));

            let mut parts: Vec<String> = Vec::new();
            if dur_total > 0 { parts.push(fmt_dur(dur_total)); }
            if let Some(q) = &ep.quality { parts.push(q.clone()); }
            if completed { parts.push("Watched".to_string()); }

            let row = adw::ActionRow::builder()
                .title(&format!("{} {}", status, ep_label))
                .subtitle(&parts.join("  \u{2022}  "))
                .activatable(false)
                .build();

            // Play button
            let play_btn = gtk::Button::from_icon_name("media-playback-start-symbolic");
            play_btn.set_valign(gtk::Align::Center);
            play_btn.add_css_class("flat");
            play_btn.set_tooltip_text(Some("Play"));

            let fp     = ep.file_path.clone();
            let ep_num = ep.episode_number;
            let sn_num = ep.season_number;
            let dur    = dur_total;
            let has_p  = position > 30 && !completed;
            let sv_pos = position;
            let db_c   = db_path.clone();
            let win_c  = window.clone();
            let send_c = sender.clone();
            let st_c   = show_title.clone();

            play_btn.connect_clicked(move |_| {
                check_and_play(fp.clone(), ep_id, ep_num, sn_num, show_id, st_c.clone(),
                    dur, db_c.clone(), win_c.clone(), send_c.clone(), has_p, sv_pos);
            });
            row.add_suffix(&play_btn);

            // "Go to show" button
            let goto_btn = gtk::Button::from_icon_name("go-next-symbolic");
            goto_btn.set_valign(gtk::Align::Center);
            goto_btn.add_css_class("flat");
            goto_btn.set_tooltip_text(Some("Go to show"));

            let ep_l2   = episode_list.clone();
            let dt2     = detail_title.clone();
            let ds2     = detail_sub.clone();
            let db2     = db_path.clone();
            let win2    = window.clone();
            let send2   = sender.clone();
            let state2  = state.clone();
            let st2     = show_title.clone();

            goto_btn.connect_clicked(move |_| {
                populate_show_panel(show_id, st2.clone(), Some(ep_id), &ep_l2, &dt2, &ds2, &db2, &win2, &send2, &state2);
            });
            row.add_suffix(&goto_btn);

            episode_list.append(&row);
        }
    }
}
