use gtk::prelude::*;
use adw::prelude::*;
use std::rc::Rc;
use std::path::PathBuf;

use tv_library_core::database::{init_database, WatchSessionRepository};

use crate::fmt_dur;

// ── Bar chart ─────────────────────────────────────────────────────────────────

fn draw_bar_chart(area: &gtk::DrawingArea, data: Vec<(String, i64)>) {
    area.set_draw_func(move |_, cr, w, h| {
        let max = data.iter().map(|(_, v)| *v).max().unwrap_or(1);
        let n = data.len();
        if n == 0 { return; }
        let bar_w = w as f64 / n as f64;

        // Use theme accent colour (fallback to a blue)
        cr.set_source_rgb(0.25, 0.55, 0.95);

        for (i, (label, val)) in data.iter().enumerate() {
            let bar_h = (*val as f64 / max as f64) * (h as f64 - 24.0);
            let x = i as f64 * bar_w + 2.0;
            cr.rectangle(x, h as f64 - 24.0 - bar_h, bar_w - 4.0, bar_h);
            cr.fill().ok();

            // Draw label below the bar
            cr.set_source_rgb(0.5, 0.5, 0.5);
            cr.set_font_size(9.0);
            let short = label.chars().take(6).collect::<String>();
            let lx = if let Ok(te) = cr.text_extents(&short) {
                x + (bar_w - 4.0) / 2.0 - te.width() / 2.0
            } else {
                x + 2.0
            };
            cr.move_to(lx, h as f64 - 6.0);
            cr.show_text(&short).ok();
            cr.set_source_rgb(0.25, 0.55, 0.95);
        }
    });
}

// ── populate_dashboard ────────────────────────────────────────────────────────

/// Tasks 18.1–18.5: populate the Dashboard detail panel.
pub fn populate_dashboard(
    episode_list: &gtk::ListBox,
    detail_title: &gtk::Label,
    detail_sub:   &gtk::Label,
    db_path:      &Rc<PathBuf>,
) {
    detail_title.set_text("Dashboard");
    detail_sub.set_text("");
    while let Some(child) = episode_list.first_child() { episode_list.remove(&child); }

    // ── Fetch totals ──────────────────────────────────────────────────────────
    let Ok(conn) = init_database(&**db_path) else { return; };
    let repo = WatchSessionRepository::new(&conn);

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let week_start  = now - 7 * 86400;
    let month_start = now - 30 * 86400;

    // Aggregate totals for the summary line
    let week_secs: i64 = repo.top_shows_for_period(week_start, now)
        .unwrap_or_default().iter().map(|(_, s)| s).sum();
    let month_secs: i64 = repo.top_shows_for_period(month_start, now)
        .unwrap_or_default().iter().map(|(_, s)| s).sum();

    // Chart data
    let weekly_data  = repo.weekly_totals(12).unwrap_or_default();
    let monthly_data = repo.monthly_totals(12).unwrap_or_default();

    // Top shows
    let top_week  = repo.top_shows_for_period(week_start, now).unwrap_or_default();
    let top_month = repo.top_shows_for_period(month_start, now).unwrap_or_default();

    // ── Summary row ───────────────────────────────────────────────────────────
    let summary = gtk::Label::new(Some(&format!(
        "This week: {}    This month: {}",
        fmt_dur(week_secs as i32),
        fmt_dur(month_secs as i32),
    )));
    summary.add_css_class("title-4");
    summary.set_halign(gtk::Align::Start);
    summary.set_margin_top(12);
    summary.set_margin_bottom(4);
    summary.set_margin_start(12);
    summary.set_margin_end(12);
    episode_list.append(&summary);

    // ── Toggle buttons ────────────────────────────────────────────────────────
    let toggle_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    toggle_box.set_margin_start(12);
    toggle_box.set_margin_end(12);
    toggle_box.set_margin_top(4);
    toggle_box.set_margin_bottom(8);

    let btn_weekly  = gtk::ToggleButton::with_label("Weekly");
    let btn_monthly = gtk::ToggleButton::with_label("Monthly");
    btn_weekly.set_active(true);
    btn_monthly.set_group(Some(&btn_weekly));
    toggle_box.append(&btn_weekly);
    toggle_box.append(&btn_monthly);
    episode_list.append(&toggle_box);

    // ── Bar chart ─────────────────────────────────────────────────────────────
    let chart_area = gtk::DrawingArea::new();
    chart_area.set_content_height(160);
    chart_area.set_margin_start(12);
    chart_area.set_margin_end(12);
    chart_area.set_margin_bottom(8);
    draw_bar_chart(&chart_area, weekly_data.clone());
    episode_list.append(&chart_area);

    // ── Top shows section ─────────────────────────────────────────────────────
    let top_hdr = gtk::Label::new(Some("Top shows this week:"));
    top_hdr.add_css_class("caption-heading");
    top_hdr.set_halign(gtk::Align::Start);
    top_hdr.set_margin_top(8);
    top_hdr.set_margin_bottom(4);
    top_hdr.set_margin_start(12);
    episode_list.append(&top_hdr);

    let top_list = gtk::ListBox::new();
    top_list.set_selection_mode(gtk::SelectionMode::None);
    top_list.add_css_class("boxed-list");
    top_list.set_margin_start(12);
    top_list.set_margin_end(12);
    top_list.set_margin_bottom(12);

    if top_week.is_empty() {
        top_list.append(&adw::ActionRow::builder().title("No data for this week").build());
    } else {
        for (i, (title, secs)) in top_week.iter().enumerate() {
            let row = adw::ActionRow::builder()
                .title(title.as_str())
                .subtitle(&fmt_dur(*secs as i32))
                .build();
            let rank = gtk::Label::new(Some(&format!("{}.", i + 1)));
            rank.add_css_class("dim-label");
            rank.set_margin_end(8);
            row.add_prefix(&rank);
            top_list.append(&row);
        }
    }
    episode_list.append(&top_list);

    // ── Wire toggle buttons ───────────────────────────────────────────────────
    {
        let chart_area   = chart_area.clone();
        let top_list     = top_list.clone();
        let top_hdr      = top_hdr.clone();
        let weekly_data  = weekly_data.clone();
        let monthly_data = monthly_data.clone();
        let top_week     = top_week.clone();
        let top_month    = top_month.clone();

        let redraw = Rc::new(move |is_weekly: bool| {
            // Redraw chart
            if is_weekly {
                draw_bar_chart(&chart_area, weekly_data.clone());
            } else {
                draw_bar_chart(&chart_area, monthly_data.clone());
            }
            chart_area.queue_draw();

            // Update header
            top_hdr.set_text(if is_weekly { "Top shows this week:" } else { "Top shows this month:" });

            // Rebuild top list
            while let Some(child) = top_list.first_child() { top_list.remove(&child); }
            let shows = if is_weekly { &top_week } else { &top_month };
            if shows.is_empty() {
                top_list.append(&adw::ActionRow::builder().title("No data for this period").build());
            } else {
                for (i, (title, secs)) in shows.iter().enumerate() {
                    let row = adw::ActionRow::builder()
                        .title(title.as_str())
                        .subtitle(&fmt_dur(*secs as i32))
                        .build();
                    let rank = gtk::Label::new(Some(&format!("{}.", i + 1)));
                    rank.add_css_class("dim-label");
                    rank.set_margin_end(8);
                    row.add_prefix(&rank);
                    top_list.append(&row);
                }
            }
        });

        let redraw_w = redraw.clone();
        btn_weekly.connect_toggled(move |btn| {
            if btn.is_active() { redraw_w(true); }
        });

        let redraw_m = redraw.clone();
        btn_monthly.connect_toggled(move |btn| {
            if btn.is_active() { redraw_m(false); }
        });
    }
}
