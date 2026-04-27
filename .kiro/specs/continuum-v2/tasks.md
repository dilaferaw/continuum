# Implementation Tasks — Continuum v2

## Task List

### 1. Database migration and new repositories

- [x] 1.1 Create `crates/core/migrations/002_v2.sql` with all new tables and ALTER TABLE statements (`watch_sessions`, `scan_cache`, `preferences`, new columns on `watch_progress` and `episodes`)
- [x] 1.2 Add `MIGRATION_002` constant to `crates/core/src/database/mod.rs` and run it in `init_database()` after `MIGRATION_001`
- [x] 1.3 Update `WatchProgressData` struct with `first_watched_at`, `flagged`, `favorited`, `file_deleted` fields and update all DB read/write queries accordingly
- [x] 1.4 Implement `WatchSessionRepository` with `begin_session`, `end_session`, `weekly_totals`, `monthly_totals`, `top_shows_for_period`
- [x] 1.5 Implement `PreferencesRepository` with `get` and `set`
- [x] 1.6 Implement `ScanCacheRepository` with `get`, `upsert`, `delete_missing`
- [x] 1.7 Write unit tests for all three new repositories using in-memory SQLite

---

### 2. Core library — parser improvements

- [x] 2.1 Add `unicode-normalization = "0.1"` to `crates/core/Cargo.toml`
- [x] 2.2 Apply NFC normalization at the top of `parse_filename()` before any regex runs
- [x] 2.3 Implement `try_parse_fallback_movie()` — classifies any file with no episode pattern and no year as a movie using the cleaned filename stem
- [x] 2.4 Wire `try_parse_fallback_movie()` as the final fallback in `parse_filename()` after `try_parse_movie()` returns `None`
- [x] 2.5 Add parser tests for Amharic filenames, Arabic filenames, and filenames with no year and no episode pattern

---

### 3. Core library — incremental scanner

- [x] 3.1 Add `file_mtime(path: &Path) -> i64` helper to `file_scanner.rs` using `std::fs::metadata().modified()`
- [x] 3.2 Implement `scan_directory_with_progress()` with two-phase approach: collect all files first, then process only new/changed files using `ScanCacheRepository`
- [x] 3.3 Implement `ScanProgressEvent` enum (`Total`, `Progress`) and `ScanResult` struct
- [x] 3.4 Call `cache_repo.delete_missing()` at the end of each scan to clean up removed files
- [x] 3.5 Write a test that scans a temp directory twice and asserts zero DB upserts on the second scan when no files changed

---

### 4. Core library — thumbnail extraction

- [x] 4.1 Create `crates/core/src/thumbnail/mod.rs` with `extract_thumbnail(video_path, episode_id, duration_seconds)` using ffmpeg
- [x] 4.2 Expose `pub mod thumbnail` from `crates/core/src/lib.rs`
- [x] 4.3 Add thumbnail cache directory creation (`~/.cache/continuum/thumbnails/`)
- [x] 4.4 Skip extraction if the JPEG already exists (idempotent)

---

### 5. Core library — MPV resolution

- [x] 5.1 Create `crates/core/src/playback/mpv_path.rs` with `resolve_mpv()` checking bundled path, `$CONTINUUM_MPV` env var, then system fallback
- [x] 5.2 Expose `pub mod playback` from `crates/core/src/lib.rs`

---

### 6. Desktop — unified background message channel

- [x] 6.1 Define `BackgroundMsg` enum in `main.rs` with variants: `ScanProgress { processed, total, skipped }`, `ScanDone`, `PlaybackDone(PlaybackDone)`, `ThumbnailReady { episode_id, path }`
- [x] 6.2 Replace the existing separate `PlaybackDone` channel with the unified `BackgroundMsg` channel (`mpsc::SyncSender<BackgroundMsg>`)
- [x] 6.3 Update the `glib::timeout_add_local` poll loop to dispatch on `BackgroundMsg` variants

---

### 7. Desktop — scan progress UI

- [x] 7.1 Add a `gtk::Revealer` containing a `gtk::ProgressBar` and `gtk::Label` at the bottom of the main window, hidden by default
- [x] 7.2 Update the scan button handler to spawn `scan_directory_with_progress()` on a background thread sending `BackgroundMsg::ScanProgress`
- [x] 7.3 Update the poll loop to reveal the progress bar on first `ScanProgress`, update fraction and label text (`"Scanning… 47 / 312 (265 unchanged)"`), and hide on `ScanDone`
- [x] 7.4 Replace hardcoded `"mpv"` in `play_episode_async()` with `resolve_mpv()`

---

### 8. Desktop — watch session recording

- [x] 8.1 Call `WatchSessionRepository::begin_session()` before spawning the MPV thread and pass `session_id` into the thread
- [x] 8.2 Call `WatchSessionRepository::end_session()` after MPV exits inside the background thread

---

### 9. Desktop — AppState and preferences

- [x] 9.1 Extend `AppState` with `active_view: ActiveView`, `layout: Layout`, `movie_sort: MovieSort`, `theme: ThemePref`, `current_session_id: Option<i64>`
- [x] 9.2 On app startup, load `theme`, `layout`, `movie_sort` from `PreferencesRepository` and populate `AppState`
- [x] 9.3 Persist preference changes to DB whenever the user changes theme, layout, or sort

---

### 10. Desktop — theme toggle

- [x] 10.1 Add a theme toggle button to the header bar (`gtk::MenuButton` with System / Light / Dark options)
- [x] 10.2 Implement `apply_theme()` calling `adw::StyleManager::set_color_scheme()`
- [x] 10.3 Connect theme toggle to `apply_theme()` and persist selection via `PreferencesRepository`

---

### 11. Desktop — sidebar refactor

- [x] 11.1 Extract `rebuild_sidebar()` and all sidebar helper functions into `crates/desktop/src/ui/sidebar.rs`
- [x] 11.2 Update sidebar tab order to: Continue Watching → TV Shows → Single Movies → Finished → Favorites → History
- [x] 11.3 Add per-show `gtk::ProgressBar` + percentage label to TV Shows sidebar rows
- [x] 11.4 Make the Single Movies section header activatable — clicking it calls `populate_movies_panel()` instead of listing movies inline
- [x] 11.5 Add elapsed-time label to Continue Watching rows (`"3 days ago"` format)
- [x] 11.6 Add Favorites section calling `populate_favorites_panel()`
- [x] 11.7 Add History section calling `populate_history_panel()`

---

### 12. Desktop — TV show panel with collapsible seasons

- [x] 12.1 Create `crates/desktop/src/ui/show_panel.rs` with `populate_show_panel()`
- [x] 12.2 Implement `make_season_header()` returning a `gtk::Box` with toggle button, label, progress bar, percentage label, and info button
- [x] 12.3 Wrap each season's episode rows in a `gtk::Revealer`; toggle button controls `set_reveal_child()`
- [x] 12.4 On panel load, auto-expand the season containing the most recent in-progress episode; collapse all others
- [x] 12.5 Implement the season info popover (`adw::Popover`) showing episode count, total duration, total file size
- [x] 12.6 Add layout toggle button (list / grid) to the show panel header

---

### 13. Desktop — movies panel

- [x] 13.1 Create `crates/desktop/src/ui/movies_panel.rs` with `populate_movies_panel()`
- [x] 13.2 Render all movies as `adw::ActionRow` list rows with thumbnail, title, duration, quality, watch status
- [x] 13.3 Add `gtk::DropDown` sort control bound to `MovieSort` enum; re-render on change without DB round-trip
- [x] 13.4 Implement grid view using `gtk::FlowBox` with thumbnail cards (min 160px width)
- [x] 13.5 Load and persist `movie_sort` and `layout` preferences via `PreferencesRepository`

---

### 14. Desktop — episode context menu

- [x] 14.1 Create `crates/desktop/src/ui/context_menu.rs` with `show_context_panel()`
- [x] 14.2 Make `adw::ActionRow` clicks (outside the play button) open the context panel
- [x] 14.3 Implement "Play" action — calls existing `check_and_play()`
- [x] 14.4 Implement "Mark as Watched" action — sets `completed = true` in DB, refreshes panel
- [x] 14.5 Implement "Add to Favorites" action — sets `favorited = true` in DB, refreshes Favorites tab
- [x] 14.6 Implement "Flag Episode" action — toggles `flagged` in DB, updates row icon
- [x] 14.7 Implement "Open With" action — marks episode as completed without playback
- [x] 14.8 Implement "Show in Files" action — opens system file manager at the file's directory using `xdg-open`
- [x] 14.9 Implement "Delete File" action — confirmation dialog, `std::fs::remove_file`, sets `file_deleted = true` in DB, refreshes sidebar

---

### 15. Desktop — thumbnails

- [x] 15.1 After `ScanDone`, spawn a background thread that iterates episodes with no `thumbnail_path`, calls `extract_thumbnail()`, and sends `BackgroundMsg::ThumbnailReady`
- [x] 15.2 In the poll loop, handle `ThumbnailReady` by loading the JPEG with `gdk_pixbuf::Pixbuf::from_file_at_scale` and updating the relevant `gtk::Image` widget
- [x] 15.3 Add `gdk-pixbuf = "0.20"` to `crates/desktop/Cargo.toml`
- [x] 15.4 Display thumbnails in TV Shows sidebar rows (first episode of first season)
- [x] 15.5 Display thumbnail of in-progress (or most recent) movie in the Single Movies section header

---

### 16. Desktop — favorites panel

- [x] 16.1 Create `crates/desktop/src/ui/favorites.rs` with `populate_favorites_panel()`
- [x] 16.2 Query all episodes/movies where `favorited = true`, grouped by show title
- [x] 16.3 Render as `adw::ActionRow` list with play button and context menu access
- [x] 16.4 Show "No favorites yet" when the list is empty

---

### 17. Desktop — history panel

- [x] 17.1 Create `crates/desktop/src/ui/history.rs` with `populate_history_panel()`
- [x] 17.2 Render two `gtk::ListBox` sections: TV Shows and Movies
- [x] 17.3 Add `gtk::DropDown` sort control with options: Date Watched, Time to Finish, Rating, Completion Rate, Title A–Z
- [x] 17.4 Show `"(file deleted)"` suffix on rows where `file_deleted = true`
- [x] 17.5 Implement "Clear History" destructive button with `adw::MessageDialog` confirmation

---

### 18. Desktop — dashboard

- [x] 18.1 Create `crates/desktop/src/ui/dashboard.rs` with `populate_dashboard()`
- [x] 18.2 Display total watch time for current week and current month from `WatchSessionRepository`
- [x] 18.3 Implement `draw_bar_chart()` using `gtk::DrawingArea` and Cairo for weekly/monthly bar charts (12 bars each)
- [x] 18.4 Add Weekly / Monthly toggle buttons that re-render the chart and top-shows list
- [x] 18.5 Render top shows list in decreasing order of watch time for the selected period
- [x] 18.6 Add Dashboard button to the header bar

---

### 19. Desktop — about dialog

- [x] 19.1 Implement `show_about()` using `adw::AboutWindow` with app name, version, license, developer name, and GitHub URL
- [x] 19.2 Wire the About dialog to the header bar application menu (`gtk::MenuButton`)

---

### 20. Property-based tests

- [x] 20.1 Add `proptest = "1"` to `crates/core/Cargo.toml` dev-dependencies
- [x] 20.2 Write PBT for P1 (parser idempotence) and P2 (parser no-panic) using arbitrary UTF-8 strings
- [x] 20.3 Write PBT for P3 (fallback movie title non-empty)
- [x] 20.4 Write PBT for P7 (preference round-trip)
- [x] 20.5 Write PBT for P8 (scan cache idempotence) and P9 (scan cache invalidation)

---

### 21. Final integration and git

- [x] 21.1 Run `cargo test` across the full workspace and fix any regressions
- [x] 21.2 Run `cargo build --release` and verify both `continuum` and `scan` binaries build cleanly
- [x] 21.3 Update `README.md` with v2 feature list and new build instructions
- [~] 21.4 Commit all changes and push to `github.com/dilaferaw/continuum`
