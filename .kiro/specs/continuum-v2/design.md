# Design Document — Continuum v2

## Overview

Continuum v2 extends the existing Rust + GTK4 workspace without breaking the v1 architecture.
The core library (`crates/core`) gains new database tables, a Unicode-aware parser, thumbnail
extraction, and a watch-session recorder. The desktop crate (`crates/desktop`) gains new UI
panels, a refactored sidebar, a context menu system, a dashboard view, and theme/layout
preferences. MPV is resolved at runtime from a bundled path before falling back to the system.

All new UI follows the existing pattern: GTK main thread owns all widgets; background work runs
on `std::thread` and communicates back via `std::sync::mpsc` channels polled by
`glib::timeout_add_local`.

---

## 1. Database Schema Changes

### 1.1 New migration: `002_v2.sql`

```sql
-- Watch sessions (replaces ad-hoc progress saves for timing)
CREATE TABLE IF NOT EXISTS watch_sessions (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    episode_id      INTEGER NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    session_start   INTEGER NOT NULL,
    session_end     INTEGER,
    duration_seconds INTEGER,
    completed       BOOLEAN DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_sessions_episode ON watch_sessions(episode_id);
CREATE INDEX IF NOT EXISTS idx_sessions_start   ON watch_sessions(session_start);

-- Extend watch_progress
ALTER TABLE watch_progress ADD COLUMN first_watched_at INTEGER;
ALTER TABLE watch_progress ADD COLUMN flagged          BOOLEAN DEFAULT 0;
ALTER TABLE watch_progress ADD COLUMN favorited        BOOLEAN DEFAULT 0;
ALTER TABLE watch_progress ADD COLUMN file_deleted     BOOLEAN DEFAULT 0;

-- Preferences (key/value store)
CREATE TABLE IF NOT EXISTS preferences (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- Thumbnail cache index
ALTER TABLE episodes ADD COLUMN thumbnail_path TEXT;

-- Incremental scan cache: tracks last-seen state of each file
CREATE TABLE IF NOT EXISTS scan_cache (
    file_path       TEXT PRIMARY KEY,
    file_size       INTEGER NOT NULL,
    modified_at     INTEGER NOT NULL,   -- Unix timestamp from filesystem mtime
    last_scanned_at INTEGER NOT NULL    -- Unix timestamp when we last processed this file
);
CREATE INDEX IF NOT EXISTS idx_scan_cache_path ON scan_cache(file_path);
```

### 1.2 Migration strategy

`init_database()` in `crates/core/src/database/mod.rs` already runs `execute_batch` on the
initial SQL. A second constant `MIGRATION_002` will be added and run in the same function after
`MIGRATION_001`. SQLite `ALTER TABLE … ADD COLUMN` is idempotent when wrapped in a
`BEGIN … COMMIT` with error suppression, so re-running on an existing database is safe.

### 1.3 Updated `WatchProgressData`

```rust
pub struct WatchProgressData {
    pub position_seconds:  i32,
    pub completed:         bool,
    pub rating:            Option<i32>,
    pub last_watched_at:   i64,
    pub first_watched_at:  Option<i64>,  // new
    pub flagged:           bool,          // new
    pub favorited:         bool,          // new
    pub file_deleted:      bool,          // new
}
```

### 1.4 New repository: `WatchSessionRepository`

```rust
pub struct WatchSessionRepository<'a> { conn: &'a Connection }

impl<'a> WatchSessionRepository<'a> {
    pub fn begin_session(&self, episode_id: i64) -> Result<i64>;
    pub fn end_session(&self, session_id: i64, completed: bool) -> Result<()>;
    pub fn weekly_totals(&self, weeks: u32) -> Result<Vec<(String, i64)>>;  // (iso_week, seconds)
    pub fn monthly_totals(&self, months: u32) -> Result<Vec<(String, i64)>>; // (yyyy-mm, seconds)
    pub fn top_shows_for_period(&self, start: i64, end: i64) -> Result<Vec<(String, i64)>>;
}
```

### 1.5 New repository: `PreferencesRepository`

```rust
pub struct PreferencesRepository<'a> { conn: &'a Connection }

impl<'a> PreferencesRepository<'a> {
    pub fn get(&self, key: &str) -> Result<Option<String>>;
    pub fn set(&self, key: &str, value: &str) -> Result<()>;
}
```

Preference keys: `theme` (`system`/`light`/`dark`), `movie_sort`, `layout` (`list`/`grid`).

---

## 2. Core Library Changes (`crates/core`)

### 2.1 Parser — Unicode and smart movie detection

**File:** `crates/core/src/scanner/parser.rs`

Two changes:

1. **NFC normalization** — before any regex is applied, normalize the filename with the `unicode-normalization` crate:
   ```rust
   use unicode_normalization::UnicodeNormalization;
   let name = strip_extension(filename).nfc().collect::<String>();
   ```

2. **Fallback movie rule** — after all episode patterns fail and `try_parse_movie` returns `None`
   (no year found), apply a final fallback:
   ```rust
   fn try_parse_fallback_movie(name: &str) -> Option<VideoType> {
       let title = clean_show_title(name);
       if title.is_empty() { return None; }
       Some(VideoType::Movie { title })
   }
   ```
   This handles filenames with no year and no episode pattern — including pure Amharic titles.

**New dependency in `crates/core/Cargo.toml`:**
```toml
unicode-normalization = "0.1"
```

### 2.2 Scanner — incremental scanning and progress reporting

**File:** `crates/core/src/scanner/file_scanner.rs`

#### How incremental scanning works

Before processing a file, the scanner checks the `scan_cache` table:

1. Walk the directory and collect all video file paths with their `mtime` and `size` (fast, no DB).
2. For each file, query `scan_cache` by `file_path`.
3. **Skip** the file if `scan_cache.file_size == current_size AND scan_cache.modified_at == current_mtime`. The file hasn't changed — no re-parse, no ffprobe, no DB upsert needed.
4. **Process** the file if it is new (not in cache) or changed (size or mtime differs). After processing, upsert the `scan_cache` row.
5. After the full walk, delete `scan_cache` rows whose `file_path` no longer exists on disk (handles deleted files).

This means a second scan of a 500-file library where nothing changed completes in milliseconds — it's just 500 filesystem stat calls and 500 DB lookups.

```rust
pub struct ScanCacheEntry {
    pub file_path:   String,
    pub file_size:   i64,
    pub modified_at: i64,
}

pub struct ScanCacheRepository<'a> { conn: &'a Connection }

impl<'a> ScanCacheRepository<'a> {
    pub fn get(&self, path: &str) -> Result<Option<ScanCacheEntry>>;
    pub fn upsert(&self, entry: &ScanCacheEntry) -> Result<()>;
    pub fn delete_missing(&self, existing_paths: &[String]) -> Result<usize>;
}
```

#### Progress-reporting scan function

```rust
pub fn scan_directory_with_progress<P, F>(
    path:        P,
    conn:        &Connection,
    on_progress: F,
) -> Result<ScanResult>
where
    P: AsRef<Path>,
    F: Fn(ScanProgressEvent),
{
    // Phase 1: collect all video files (fast)
    let files = collect_video_files(&path)?;
    on_progress(ScanProgressEvent::Total(files.len()));

    let cache_repo = ScanCacheRepository::new(conn);
    let mut processed = 0usize;
    let mut skipped   = 0usize;
    let mut failed    = 0usize;

    for vf in &files {
        let mtime = file_mtime(&vf.path);
        let cached = cache_repo.get(&vf.path.to_string_lossy())?;

        let needs_processing = match cached {
            None => true,
            Some(c) => c.file_size != vf.size as i64 || c.modified_at != mtime,
        };

        if needs_processing {
            match process_file(vf, conn) {
                Ok(_) => {
                    cache_repo.upsert(&ScanCacheEntry {
                        file_path:   vf.path.to_string_lossy().to_string(),
                        file_size:   vf.size as i64,
                        modified_at: mtime,
                    })?;
                }
                Err(_) => { failed += 1; }
            }
        } else {
            skipped += 1;
        }

        processed += 1;
        on_progress(ScanProgressEvent::Progress { processed, total: files.len(), skipped });
    }

    // Remove cache entries for deleted files
    let all_paths: Vec<String> = files.iter()
        .map(|f| f.path.to_string_lossy().to_string())
        .collect();
    let removed = cache_repo.delete_missing(&all_paths)?;

    Ok(ScanResult { processed, skipped, failed, removed })
}

pub enum ScanProgressEvent {
    Total(usize),
    Progress { processed: usize, total: usize, skipped: usize },
}
```

The `on_progress` closure sends a `BackgroundMsg::ScanProgress` over the mpsc channel to the GTK thread. The progress bar label shows `"Scanning… 47 / 312 (265 unchanged)"` so the user understands why it's fast on repeat scans.

### 2.3 Thumbnail extraction

**New file:** `crates/core/src/thumbnail/mod.rs`

```rust
pub fn extract_thumbnail(
    video_path: &Path,
    episode_id: i64,
    duration_seconds: Option<i32>,
) -> Result<PathBuf> {
    let cache_dir = dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("continuum/thumbnails");
    std::fs::create_dir_all(&cache_dir)?;

    let out_path = cache_dir.join(format!("{}.jpg", episode_id));
    if out_path.exists() { return Ok(out_path); }

    let seek = duration_seconds.unwrap_or(60) / 10;
    let status = Command::new("ffmpeg")
        .args(["-ss", &seek.to_string(), "-i", &video_path.to_string_lossy(),
               "-vframes", "1", "-q:v", "5", &out_path.to_string_lossy()])
        .status()?;

    if status.success() { Ok(out_path) } else { anyhow::bail!("ffmpeg thumbnail failed") }
}
```

Exposed from `crates/core/src/lib.rs` as `pub mod thumbnail`.

### 2.4 MPV resolution

**New file:** `crates/core/src/playback/mpv_path.rs`

```rust
pub fn resolve_mpv() -> PathBuf {
    // 1. Check next to the running executable
    if let Ok(exe) = std::env::current_exe() {
        let bundled = exe.parent().unwrap_or(Path::new(".")).join("mpv");
        if bundled.exists() { return bundled; }
    }
    // 2. Check $CONTINUUM_MPV env override
    if let Ok(p) = std::env::var("CONTINUUM_MPV") {
        let p = PathBuf::from(p);
        if p.exists() { return p; }
    }
    // 3. Fall back to system mpv
    PathBuf::from("mpv")
}
```

`play_episode_async` in `main.rs` replaces the hardcoded `"mpv"` string with
`tv_library_core::playback::resolve_mpv()`.

---

## 3. Desktop UI Architecture (`crates/desktop`)

### 3.1 Application state

The existing `AppState` struct is extended:

```rust
struct AppState {
    current_show_id:    Option<i64>,
    current_show_title: Option<String>,
    highlight_ep_id:    Option<i64>,
    // new
    active_view:        ActiveView,
    layout:             Layout,
    movie_sort:         MovieSort,
    theme:              ThemePref,
    current_session_id: Option<i64>,  // open watch session
}

enum ActiveView { Library, Dashboard, Favorites, History }
enum Layout     { List, Grid }
enum MovieSort  { NameAsc, NameDesc, SizeDesc, SizeAsc, DurationDesc, DurationAsc, QualityDesc, DateAdded }
enum ThemePref  { System, Light, Dark }
```

State is held in `Rc<RefCell<AppState>>` as before.

### 3.2 Top-level layout

```
┌─ adw::ApplicationWindow ──────────────────────────────────┐
│  adw::HeaderBar                                            │
│    [≡ menu]  "Continuum"  [⊞ layout] [◑ theme] [📊 dash] │
├────────────────────────────────────────────────────────────┤
│  gtk::Paned (horizontal)                                   │
│  ┌─ Sidebar (280px) ──┐  ┌─ Detail Panel ───────────────┐ │
│  │ Continue Watching  │  │  (populated by selection)    │ │
│  │ TV Shows           │  │                              │ │
│  │ Single Movies      │  │                              │ │
│  │ Finished           │  │                              │ │
│  │ Favorites          │  │                              │ │
│  │ History            │  │                              │ │
│  └────────────────────┘  └──────────────────────────────┘ │
│  [scan progress bar — hidden when idle]                    │
└────────────────────────────────────────────────────────────┘
```

The scan progress bar lives in a `gtk::Revealer` at the bottom of the window, revealed only
during active scans.

### 3.3 Sidebar sections

Each section is built by `make_section()` (existing) with these changes:

- **Continue Watching** — rows show elapsed time since first session (`"3 days ago"`)
- **TV Shows** — rows include a `gtk::ProgressBar` + `"42%"` label beneath the title
- **Single Movies** — the section header row is itself activatable; clicking it calls
  `populate_movies_panel()` instead of listing movies inline
- **Finished** — unchanged from v1
- **Favorites** — new section, calls `populate_favorites_panel()`
- **History** — new section, calls `populate_history_panel()`

All sections cap at 3 visible rows with a "Show more" button (already implemented in v1).

### 3.4 Scan progress flow

```
User clicks "+ Scan Folder"
  → FileChooserDialog
  → on Accept: spawn std::thread running scan_directory_with_progress()
      → Phase 1: collect all video file paths (stat only, fast)
      → sends ScanProgress { processed: 0, total, skipped: 0 } via mpsc::SyncSender
      → Phase 2: for each file:
          check scan_cache (mtime + size match?) → skip if unchanged
          else: parse filename + ffprobe + upsert DB + upsert scan_cache
          sends ScanProgress { processed, total, skipped }
  → glib::timeout_add_local(100ms) polls receiver:
      → updates gtk::ProgressBar fraction
      → updates gtk::Label "Scanning… 47 / 312 (265 unchanged)"
      → calls gtk::main_iteration_do(false) to keep OS heartbeat
  → on ScanDone: hide Revealer, rebuild_sidebar()
```

**New message type:**
```rust
enum BackgroundMsg {
    ScanProgress { processed: usize, total: usize, skipped: usize },
    ScanDone,
    PlaybackDone(PlaybackDone),
    ThumbnailReady { episode_id: i64, path: PathBuf },
}
```

All background threads share one `mpsc::SyncSender<BackgroundMsg>`. The GTK poll loop
dispatches on the enum variant.

### 3.5 Detail Panel — TV show view

`populate_episode_panel()` is refactored into `populate_show_panel()`:

```
┌─ Detail Panel ─────────────────────────────────────────────┐
│  [Thumbnail 64px]  Show Title          [⊞ list/grid toggle]│
│  "4 Seasons  ★8.2/10"                                      │
├────────────────────────────────────────────────────────────┤
│  ▼ Season 1  ████████░░ 80%  [ℹ]                          │  ← expanded
│    ▶ E01 – Pilot          47m • 1080P • Watched  ★9        │
│    ▶ E02 – …              44m • 1080P • Watched  ★8        │
│  ▶ Season 2  ████░░░░░░ 40%  [ℹ]                          │  ← collapsed
│  ▶ Season 3  ░░░░░░░░░░  0%  [ℹ]                          │  ← collapsed
└────────────────────────────────────────────────────────────┘
```

**Season header widget** (`make_season_header()`):

```rust
fn make_season_header(
    season_num:   i32,
    stats:        SeasonStats,
    expanded:     bool,
    on_toggle:    impl Fn(bool) + 'static,
    on_info:      impl Fn() + 'static,
) -> gtk::Box
```

Returns a `gtk::Box` containing:
- `gtk::ToggleButton` with chevron icon (▶ / ▼)
- `gtk::Label` "Season N"
- `gtk::ProgressBar` (always visible)
- `gtk::Label` "N%"
- `gtk::Button` with info icon → triggers `adw::Popover` with stats

**Season collapse:** episode rows are wrapped in a `gtk::Revealer` per season. Toggling the
header button calls `revealer.set_reveal_child(!revealer.reveals_child())`.

### 3.6 Detail Panel — Movies view

`populate_movies_panel()` replaces inline sidebar listing:

```
┌─ Detail Panel ─────────────────────────────────────────────┐
│  Single Movies (23)          Sort: [Name A–Z ▼]  [⊞ / ☰] │
├────────────────────────────────────────────────────────────┤
│  [thumb] Ali (2001)          123m • 720P • Watched  ★7     │
│  [thumb] Black Panther       134m • 1080P • Not watched    │
│  …                                                         │
└────────────────────────────────────────────────────────────┘
```

Sort dropdown is a `gtk::DropDown` bound to `MovieSort` enum. Changing it re-sorts the in-memory
`Vec<ShowEntry>` and re-renders without a DB round-trip.

Grid view renders a `gtk::FlowBox` with `gtk::FlowBoxChild` cards (thumbnail + title label).

### 3.7 Episode context panel

Clicking an `adw::ActionRow` (anywhere except the play button suffix) opens an
`adw::ActionSheet` (or `gtk::Popover` on older libadwaita) anchored to the row:

```
┌─ Context Panel ──────────────┐
│  ▶  Play                     │
│  ✓  Mark as Watched          │
│  ★  Add to Favorites         │
│  ⚑  Flag Episode             │
│  ⊞  Open With (mark finished)│
│  📁 Show in Files            │
│  🗑  Delete File…             │
└──────────────────────────────┘
```

Implementation: `adw::ActionSheet` is available in libadwaita ≥ 1.5. For the current target
(libadwaita 1.5.0 on Pop!_OS 24.04) this is available. Each action calls a dedicated handler
function.

**Delete flow:**
```rust
fn handle_delete(episode_id: i64, file_path: &str, db_path: &PathBuf, window: &adw::ApplicationWindow) {
    // 1. Show adw::MessageDialog confirmation
    // 2. On confirm: std::fs::remove_file(file_path)
    // 3. Set watch_progress.file_deleted = 1
    // 4. Do NOT delete watch_progress row (history retention)
    // 5. rebuild_sidebar() + refresh panel
}
```

### 3.8 Thumbnail loading

Thumbnails are loaded asynchronously. The sidebar and detail panel use `gtk::Image` widgets
initialized with a placeholder icon (`video-x-generic-symbolic`). After a scan completes, a
background thread iterates episodes without a `thumbnail_path`, calls `extract_thumbnail()`,
and sends `BackgroundMsg::ThumbnailReady { episode_id, path }`. The GTK poll loop updates the
corresponding `gtk::Image` by loading the JPEG with `gtk::gdk_pixbuf::Pixbuf::from_file_at_scale`.

### 3.9 Dashboard view

Activated by a toolbar button or sidebar entry. Replaces the Detail Panel content:

```
┌─ Dashboard ────────────────────────────────────────────────┐
│  This week: 4h 32m    This month: 18h 10m                  │
│  [Weekly ●] [Monthly ○]                                    │
├────────────────────────────────────────────────────────────┤
│  Bar chart (gtk::DrawingArea)                              │
│  ████ ██ ███ █ ████ ██ ███ ████ ██ █ ███ ████             │
│  W1   W2  W3 W4  W5  W6  W7  W8  W9 W10 W11 W12          │
├────────────────────────────────────────────────────────────┤
│  Top shows this week:                                      │
│  1. Vikings          2h 14m                               │
│  2. Invincible       1h 52m                               │
│  3. Adventure Time   26m                                   │
└────────────────────────────────────────────────────────────┘
```

**Bar chart rendering** (`draw_bar_chart()`):

```rust
fn draw_bar_chart(area: &gtk::DrawingArea, data: &[(String, i64)]) {
    area.set_draw_func(move |_, cr, w, h| {
        let max = data.iter().map(|(_, v)| *v).max().unwrap_or(1);
        let bar_w = w as f64 / data.len() as f64;
        for (i, (label, val)) in data.iter().enumerate() {
            let bar_h = (*val as f64 / max as f64) * (h as f64 - 24.0);
            let x = i as f64 * bar_w + 2.0;
            cr.rectangle(x, h as f64 - 24.0 - bar_h, bar_w - 4.0, bar_h);
            cr.fill().ok();
            // draw label below
        }
    });
}
```

Colors follow the active libadwaita accent color via `adw::StyleManager`.

### 3.10 History panel

`populate_history_panel()` renders two `gtk::ListBox` sections (TV Shows, Movies) with a sort
`gtk::DropDown` at the top. Items with `file_deleted = 1` show a `"(file deleted)"` suffix in
the subtitle. "Clear History" is a destructive `gtk::Button` at the bottom.

### 3.11 Theme toggle

In the header bar menu (`adw::PreferencesWindow` or inline `gtk::MenuButton`):

```rust
fn apply_theme(pref: ThemePref, style_manager: &adw::StyleManager) {
    let scheme = match pref {
        ThemePref::System => adw::ColorScheme::Default,
        ThemePref::Light  => adw::ColorScheme::ForceLight,
        ThemePref::Dark   => adw::ColorScheme::ForceDark,
    };
    style_manager.set_color_scheme(scheme);
}
```

Persisted to `preferences` table via `PreferencesRepository`.

### 3.12 About dialog

```rust
fn show_about(app: &adw::Application) {
    adw::AboutWindow::builder()
        .application_name("Continuum")
        .version(env!("CARGO_PKG_VERSION"))
        .license_type(gtk::License::Gpl30)
        .developer_name("dilaferaw")
        .website("https://github.com/dilaferaw/continuum")
        .transient_for(&app.active_window().unwrap())
        .build()
        .present();
}
```

### 3.13 Watch session recording

`play_episode_async()` is updated:

```rust
// Before spawning MPV thread:
let session_id = {
    let conn = init_database(&db_path)?;
    WatchSessionRepository::new(&conn).begin_session(episode_id)?
};

// After MPV exits (inside thread):
let conn = init_database(&db_path)?;
WatchSessionRepository::new(&conn).end_session(session_id, completed)?;
```

`session_id` is passed into the thread via move closure.

---

## 4. Data Flow Diagrams

### 4.1 Scan with progress

```
GTK Thread                          Background Thread
─────────────────────────────────   ──────────────────────────────
User clicks Scan
  → show Revealer (progress bar)
  → spawn thread ──────────────────→ scan_directory_with_progress()
  → start timeout_add_local(100ms)      for each file:
                                          parse + upsert DB
poll receiver ←──────────────────────── send ScanProgress{i, n}
  → update ProgressBar
  → gtk::main_iteration_do(false)
                                      send ScanDone
poll receiver ←──────────────────────── (ScanDone)
  → hide Revealer
  → rebuild_sidebar()
  → start thumbnail thread
```

### 4.2 Playback with session

```
GTK Thread                          Background Thread
─────────────────────────────────   ──────────────────────────────
User clicks Play
  → begin_session() → session_id
  → spawn thread ──────────────────→ launch mpv (resolve_mpv())
                                      wait for exit
                                      end_session(session_id)
                                      save_progress()
                                      send PlaybackDone
poll receiver ←──────────────────────── PlaybackDone
  → show finish/rating dialog
  → rebuild_sidebar()
```

---

## 5. Correctness Properties (PBT)

The following properties are testable with `proptest` or `quickcheck`:

| Property | Description |
|---|---|
| **P1 Parser idempotence** | `parse_filename(f) == parse_filename(f)` for all valid UTF-8 `f` |
| **P2 Parser no-panic** | `parse_filename(f)` never panics for any UTF-8 string |
| **P3 Fallback movie non-empty** | If fallback movie rule fires, title is non-empty |
| **P4 Session accounting** | `end - start >= 0` for all completed sessions |
| **P5 Progress monotone** | ScanProgress `processed` is non-decreasing across messages |
| **P6 Thumbnail idempotence** | Calling `extract_thumbnail` twice returns the same path |
| **P7 Preference round-trip** | `set(k, v); get(k) == Some(v)` for all string pairs |
| **P8 Scan cache idempotence** | Scanning the same directory twice with no filesystem changes produces zero new DB upserts on the second scan |
| **P9 Scan cache invalidation** | If a file's mtime or size changes, it is re-processed on the next scan |

---

## 6. File and Module Map

```
crates/core/src/
  lib.rs                    ← add: pub mod thumbnail, pub mod playback
  scanner/
    parser.rs               ← NFC normalization, fallback movie rule
    file_scanner.rs         ← scan_directory_with_progress()
  database/
    mod.rs                  ← WatchSessionRepository, PreferencesRepository,
                               ScanCacheRepository, updated WatchProgressData,
                               MIGRATION_002
  metadata/mod.rs           ← unchanged
  thumbnail/mod.rs          ← new: extract_thumbnail()
  playback/
    mpv_path.rs             ← new: resolve_mpv()

crates/desktop/src/
  main.rs                   ← AppState extensions, BackgroundMsg enum,
                               unified poll loop, theme init, about dialog
  ui/
    sidebar.rs              ← new: rebuild_sidebar() extracted here
    show_panel.rs           ← new: populate_show_panel(), make_season_header()
    movies_panel.rs         ← new: populate_movies_panel(), sort/grid logic
    context_menu.rs         ← new: show_context_panel()
    dashboard.rs            ← new: populate_dashboard(), draw_bar_chart()
    history.rs              ← new: populate_history_panel()
    favorites.rs            ← new: populate_favorites_panel()
    scan_progress.rs        ← new: ScanProgressBar widget wrapper
```

---

## 7. Dependencies to Add

| Crate | Where | Purpose |
|---|---|---|
| `unicode-normalization = "0.1"` | `crates/core` | NFC normalization for filenames |
| `gdk-pixbuf = "0.20"` | `crates/desktop` | Load JPEG thumbnails into gtk::Image |

No other new dependencies are required. The bar chart uses `gtk::DrawingArea` + Cairo (already
transitively available via gtk4). `adw::ActionSheet` and `adw::AboutWindow` are in the already-
pinned `libadwaita = "0.7"`.

---

## 8. Migration and Backwards Compatibility

- The v1 database (`~/tv-library.db`) is upgraded in-place by `MIGRATION_002`.
- `ALTER TABLE … ADD COLUMN` with a default value is safe on existing rows.
- All new columns are nullable or have defaults, so v1 code reading the DB will not break.
- The `watch_sessions` table is new; v1 had no session tracking, so no data migration is needed.
- `first_watched_at` defaults to `last_watched_at` for existing `watch_progress` rows via:
  ```sql
  UPDATE watch_progress SET first_watched_at = last_watched_at WHERE first_watched_at IS NULL;
  ```
  This runs once as part of `MIGRATION_002`.
