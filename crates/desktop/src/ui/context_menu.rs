use gtk::prelude::*;
use adw::prelude::*;
use std::rc::Rc;
use std::cell::RefCell;
use std::path::PathBuf;

use tv_library_core::database::{init_database, WatchProgressRepository};

use crate::{AppState, BackgroundMsg, check_and_play, show_rating_dialog};
use crate::ui::show_panel::populate_show_panel;

/// Context data for a single episode/movie row.
pub struct ContextEpisode {
    pub ep_id:      i64,
    pub show_id:    i64,
    pub show_title: String,
    pub season_num: i32,
    pub ep_num:     i32,
    pub file_path:  String,
    pub duration:   i32,
    pub position:   i32,
    pub completed:  bool,
}

/// Show the context panel (popover) anchored to `anchor_widget`.
/// Implements tasks 14.1 – 14.9.
pub fn show_context_panel(
    anchor:     &impl gtk::prelude::IsA<gtk::Widget>,
    ep:         ContextEpisode,
    episode_list: &gtk::ListBox,
    detail_title: &gtk::Label,
    detail_sub:   &gtk::Label,
    db_path:    &Rc<PathBuf>,
    window:     &adw::ApplicationWindow,
    sender:     &std::sync::mpsc::SyncSender<BackgroundMsg>,
    state:      &Rc<RefCell<AppState>>,
) {
    let popover = gtk::Popover::new();
    popover.set_parent(anchor);

    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 2);
    vbox.set_margin_top(4); vbox.set_margin_bottom(4);
    vbox.set_margin_start(4); vbox.set_margin_end(4);

    // ── Helper: make a flat action button ────────────────────────────────────
    let make_btn = |icon: &str, label: &str| -> gtk::Button {
        let btn = gtk::Button::new();
        btn.add_css_class("flat");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_margin_top(4); row.set_margin_bottom(4);
        row.set_margin_start(8); row.set_margin_end(8);
        let img = gtk::Image::from_icon_name(icon);
        let lbl = gtk::Label::new(Some(label));
        lbl.set_halign(gtk::Align::Start);
        row.append(&img);
        row.append(&lbl);
        btn.set_child(Some(&row));
        btn
    };

    // ── 14.3 Play ─────────────────────────────────────────────────────────────
    let play_btn = make_btn("media-playback-start-symbolic", "Play");
    {
        let fp     = ep.file_path.clone();
        let ep_id  = ep.ep_id;
        let ep_num = ep.ep_num;
        let sn_num = ep.season_num;
        let sid    = ep.show_id;
        let st     = ep.show_title.clone();
        let dur    = ep.duration;
        let has_p  = ep.position > 30 && !ep.completed;
        let sv_pos = ep.position;
        let db_c   = db_path.clone();
        let win_c  = window.clone();
        let send_c = sender.clone();
        let pop_c  = popover.clone();
        play_btn.connect_clicked(move |_| {
            pop_c.popdown();
            check_and_play(fp.clone(), ep_id, ep_num, sn_num, sid, st.clone(),
                dur, db_c.clone(), win_c.clone(), send_c.clone(), has_p, sv_pos);
        });
    }
    vbox.append(&play_btn);

    // ── 14.4 Mark as Watched ──────────────────────────────────────────────────
    let watched_btn = make_btn("object-select-symbolic", "Mark as Watched");
    {
        let ep_id  = ep.ep_id;
        let show_id = ep.show_id;
        let st     = ep.show_title.clone();
        let db_c   = db_path.clone();
        let win_c  = window.clone();
        let send_c = sender.clone();
        let ep_l   = episode_list.clone();
        let dt     = detail_title.clone();
        let ds     = detail_sub.clone();
        let state_c = state.clone();
        let pop_c  = popover.clone();
        watched_btn.connect_clicked(move |_| {
            pop_c.popdown();
            if let Ok(conn) = init_database(&*db_c) {
                let _ = WatchProgressRepository::new(&conn).mark_watched(ep_id);
            }
            populate_show_panel(show_id, st.clone(), Some(ep_id), &ep_l, &dt, &ds, &db_c, &win_c, &send_c, &state_c);
        });
    }
    vbox.append(&watched_btn);

    // ── 14.5 Add to Favorites ─────────────────────────────────────────────────
    let fav_btn = make_btn("starred-symbolic", "Add to Favorites");
    {
        let ep_id  = ep.ep_id;
        let show_id = ep.show_id;
        let st     = ep.show_title.clone();
        let db_c   = db_path.clone();
        let win_c  = window.clone();
        let send_c = sender.clone();
        let ep_l   = episode_list.clone();
        let dt     = detail_title.clone();
        let ds     = detail_sub.clone();
        let state_c = state.clone();
        let pop_c  = popover.clone();
        fav_btn.connect_clicked(move |_| {
            pop_c.popdown();
            if let Ok(conn) = init_database(&*db_c) {
                let _ = WatchProgressRepository::new(&conn).set_favorited(ep_id, true);
            }
            populate_show_panel(show_id, st.clone(), Some(ep_id), &ep_l, &dt, &ds, &db_c, &win_c, &send_c, &state_c);
        });
    }
    vbox.append(&fav_btn);

    // ── 14.6 Flag Episode ─────────────────────────────────────────────────────
    let flag_btn = make_btn("flag-symbolic", "Flag Episode");
    {
        let ep_id  = ep.ep_id;
        let show_id = ep.show_id;
        let st     = ep.show_title.clone();
        let db_c   = db_path.clone();
        let win_c  = window.clone();
        let send_c = sender.clone();
        let ep_l   = episode_list.clone();
        let dt     = detail_title.clone();
        let ds     = detail_sub.clone();
        let state_c = state.clone();
        let pop_c  = popover.clone();
        flag_btn.connect_clicked(move |_| {
            pop_c.popdown();
            // Toggle flagged state
            let new_flag = if let Ok(conn) = init_database(&*db_c) {
                let prog_repo = WatchProgressRepository::new(&conn);
                let current = prog_repo.get_progress(ep_id).ok().flatten()
                    .map(|p| p.flagged).unwrap_or(false);
                let _ = prog_repo.set_flagged(ep_id, !current);
                !current
            } else { false };
            let _ = new_flag; // used for icon update in future
            populate_show_panel(show_id, st.clone(), Some(ep_id), &ep_l, &dt, &ds, &db_c, &win_c, &send_c, &state_c);
        });
    }
    vbox.append(&flag_btn);

    // ── 14.7 Open With (mark finished without playback) ───────────────────────
    let open_with_btn = make_btn("document-open-symbolic", "Open With (mark finished)");
    {
        let ep_id  = ep.ep_id;
        let show_id = ep.show_id;
        let st     = ep.show_title.clone();
        let dur    = ep.duration;
        let db_c   = db_path.clone();
        let win_c  = window.clone();
        let send_c = sender.clone();
        let ep_l   = episode_list.clone();
        let dt     = detail_title.clone();
        let ds     = detail_sub.clone();
        let state_c = state.clone();
        let pop_c  = popover.clone();
        open_with_btn.connect_clicked(move |_| {
            pop_c.popdown();
            if let Ok(conn) = init_database(&*db_c) {
                let _ = WatchProgressRepository::new(&conn).save_progress(ep_id, dur, true);
            }
            show_rating_dialog(&win_c, ep_id, (*db_c).clone(), {
                let ep_l2 = ep_l.clone(); let dt2 = dt.clone(); let ds2 = ds.clone();
                let db2 = db_c.clone(); let win2 = win_c.clone(); let send2 = send_c.clone();
                let state2 = state_c.clone(); let st2 = st.clone();
                move || {
                    populate_show_panel(show_id, st2.clone(), Some(ep_id), &ep_l2, &dt2, &ds2, &db2, &win2, &send2, &state2);
                }
            });
        });
    }
    vbox.append(&open_with_btn);

    // ── 14.8 Show in Files ────────────────────────────────────────────────────
    let files_btn = make_btn("folder-open-symbolic", "Show in Files");
    {
        let fp    = ep.file_path.clone();
        let pop_c = popover.clone();
        files_btn.connect_clicked(move |_| {
            pop_c.popdown();
            if let Some(parent) = std::path::Path::new(&fp).parent() {
                let _ = std::process::Command::new("xdg-open")
                    .arg(parent)
                    .spawn();
            }
        });
    }
    vbox.append(&files_btn);

    // ── 14.9 Delete File ──────────────────────────────────────────────────────
    let delete_btn = make_btn("user-trash-symbolic", "Delete File…");
    delete_btn.add_css_class("destructive-action");
    {
        let ep_id  = ep.ep_id;
        let show_id = ep.show_id;
        let st     = ep.show_title.clone();
        let fp     = ep.file_path.clone();
        let db_c   = db_path.clone();
        let win_c  = window.clone();
        let send_c = sender.clone();
        let ep_l   = episode_list.clone();
        let dt     = detail_title.clone();
        let ds     = detail_sub.clone();
        let state_c = state.clone();
        let pop_c  = popover.clone();
        delete_btn.connect_clicked(move |_| {
            pop_c.popdown();
            let confirm = adw::MessageDialog::new(
                Some(&win_c),
                Some("Delete file?"),
                Some(&format!("Permanently delete \"{}\"?\nThis cannot be undone.", fp)),
            );
            confirm.add_response("cancel", "Cancel");
            confirm.add_response("delete", "Delete");
            confirm.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
            confirm.set_default_response(Some("cancel"));

            let fp2     = fp.clone();
            let db2     = db_c.clone();
            let win2    = win_c.clone();
            let send2   = send_c.clone();
            let ep_l2   = ep_l.clone();
            let dt2     = dt.clone();
            let ds2     = ds.clone();
            let state2  = state_c.clone();
            let st2     = st.clone();
            confirm.connect_response(None, move |_, resp| {
                if resp == "delete" {
                    let _ = std::fs::remove_file(&fp2);
                    if let Ok(conn) = init_database(&*db2) {
                        let _ = WatchProgressRepository::new(&conn).set_file_deleted(ep_id);
                    }
                    populate_show_panel(show_id, st2.clone(), None, &ep_l2, &dt2, &ds2, &db2, &win2, &send2, &state2);
                }
            });
            confirm.present();
        });
    }
    vbox.append(&delete_btn);

    popover.set_child(Some(&vbox));
    popover.popup();
}
