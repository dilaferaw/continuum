# Requirements Document

## Introduction

Continuum v2 is a major feature update to the existing GTK4/Rust local video library manager.
The update addresses UX issues, adds new organizational features, improves internationalization,
bundles dependencies for portability, and introduces a persistent history system, dashboard
analytics, and richer playback context menus. The existing codebase (Rust workspace with
`crates/core` and `crates/desktop`) is the baseline; all new features extend or modify it.

---

## Glossary

- **App**: The Continuum GTK4 desktop application.
- **Scanner**: The background process in `crates/core` that walks directories and parses video filenames.
- **Parser**: The filename parser in `crates/core/src/scanner/parser.rs` that classifies files as episodes or movies.
- **Database**: The SQLite database managed by `crates/core/src/database/mod.rs`.
- **Sidebar**: The left navigation panel listing tabs and entries.
- **Detail_Panel**: The right-side panel that shows episode/movie lists when a sidebar entry is selected.
- **Episode_Row**: A single row in the Detail_Panel representing one episode or movie file.
- **Season_Header**: The label row in the Detail_Panel that separates seasons within a TV show.
- **Context_Panel**: An overlay or popover that appears when an Episode_Row is activated (non-play click).
- **Thumbnail**: A still-frame image extracted from a video file for display in the UI.
- **MPV**: The media player used for playback, bundled within the App package.
- **Watch_Session**: A single continuous playback event from start to quit.
- **History**: The permanent record of all watched content, retained until explicitly cleared by the user.
- **Dashboard**: A statistics view showing watch-time trends and per-show breakdowns.
- **Favorites**: A user-curated collection of flagged episodes or movies.
- **Progress_Bar**: A GTK ProgressBar widget showing completion percentage.
- **Spinner**: A GTK Spinner or equivalent widget indicating background activity.
- **Theme**: The GTK/libadwaita color scheme (dark or light).

---

## Requirements

### Requirement 1: Scan Progress Feedback

**User Story:** As a user, I want to see scan progress while the App is scanning folders, so that I know the App is working and the OS does not flag it as unresponsive.

#### Acceptance Criteria

1. WHEN the user initiates a folder scan, THE App SHALL display a Spinner and a Progress_Bar in the UI before any file is processed.
2. WHILE a scan is in progress, THE App SHALL update the Progress_Bar fraction to reflect `files_processed / files_total` after each file is processed.
3. WHILE a scan is in progress, THE App SHALL emit a GLib main-context heartbeat at least once every 500 milliseconds to prevent the OS from marking the process as unresponsive.
4. WHEN the scan completes, THE App SHALL hide the Spinner and Progress_Bar and refresh the Sidebar.
5. IF the scan encounters an unreadable file, THEN THE Scanner SHALL skip that file, increment the processed count, and continue without terminating the scan.
6. THE App SHALL run the Scanner on a background thread and communicate progress to the GTK main thread via a GLib channel or async callback.

---

### Requirement 2: Single Movies Navigation

**User Story:** As a user, I want clicking the Single Movies tab to open the movie list in the Detail_Panel, so that I can browse all movies without them appearing inline in the Sidebar.

#### Acceptance Criteria

1. WHEN the user clicks the "Single Movies" tab header in the Sidebar, THE App SHALL populate the Detail_Panel with the full list of single movies.
2. THE Detail_Panel movie list SHALL display each movie as an Episode_Row showing title, duration, quality, and watch status.
3. WHEN the user clicks a movie Episode_Row in the Detail_Panel, THE App SHALL open the Context_Panel for that movie (see Requirement 9).
4. THE Sidebar SHALL NOT display individual movie titles as inline rows beneath the Single Movies tab header.
5. WHEN the Single Movies tab is selected and no movies exist, THE Detail_Panel SHALL display the text "No movies found".

---

### Requirement 3: Internationalization and Unicode Support

**User Story:** As a user, I want the App to correctly parse and display filenames containing Amharic and other non-Latin scripts, so that my international video library is organized correctly.

#### Acceptance Criteria

1. THE Parser SHALL correctly extract show titles, episode numbers, and movie titles from filenames containing Unicode characters in any Unicode block, including Ethiopic (Amharic), Arabic, CJK, Cyrillic, and Latin Extended scripts.
2. THE Database SHALL store and retrieve show titles and episode titles as UTF-8 encoded text without data loss or corruption.
3. THE App SHALL render non-Latin text in all labels, rows, and panels using the system's default Unicode-capable font.
4. THE Scanner SHALL normalize Unicode filenames using NFC normalization before parsing, so that visually identical filenames with different byte representations are treated as equivalent.
5. WHEN a filename contains only non-Latin characters with no year or episode pattern, THE Parser SHALL treat it as a movie title and classify it as a Single Movie (see Requirement 14).
6. THE App SHALL support locale-aware collation when sorting titles, so that non-Latin titles sort in a predictable order.

---

### Requirement 4: Bundled MPV

**User Story:** As a user, I want MPV to be bundled with the App, so that playback works on any supported system without requiring a separate MPV installation.

#### Acceptance Criteria

1. THE App SHALL include a statically linked or vendored MPV binary within its distribution package.
2. WHEN launching playback, THE App SHALL use the bundled MPV binary by resolving its path relative to the App's installation directory before falling back to any system-installed MPV.
3. IF the bundled MPV binary is not executable on the current system, THEN THE App SHALL log an error and fall back to the system MPV, displaying a warning notification to the user.
4. THE bundled MPV SHALL support the `--save-position-on-quit` and `--watch-later-dir` flags required by the existing playback logic.
5. THE App's build system SHALL produce a single distributable artifact (e.g., Flatpak or AppImage) that includes the bundled MPV and all required shared libraries.

---

### Requirement 5: Collapsible Seasons

**User Story:** As a user, I want TV show seasons to be collapsible, so that I can focus on the season I am currently watching without scrolling past others.

#### Acceptance Criteria

1. WHEN the Detail_Panel is populated for a TV show, THE App SHALL render each season as a collapsible section with a Season_Header toggle.
2. WHEN the Detail_Panel is first populated for a TV show, THE App SHALL expand the season that contains the most recently in-progress episode and collapse all other seasons.
3. IF no in-progress episode exists for a show, THEN THE App SHALL expand the first season and collapse all others.
4. WHEN the user clicks a Season_Header toggle, THE App SHALL toggle the visibility of all Episode_Rows belonging to that season.
5. THE Season_Header SHALL display a chevron icon indicating the current collapsed or expanded state.
6. THE collapsed or expanded state of each season SHALL persist for the duration of the current Detail_Panel session but need not persist across app restarts.

---

### Requirement 6: Season Info Button

**User Story:** As a user, I want to see at-a-glance statistics for each season, so that I can quickly assess a season's size and content before expanding it.

#### Acceptance Criteria

1. THE Season_Header SHALL include an info button that, when activated, displays a popover containing: total number of episodes, total duration in hours and minutes, and total file size in megabytes or gigabytes.
2. WHEN the Detail_Panel is populated, THE App SHALL compute season statistics by summing `duration_seconds` and `file_size` values from the Database for all episodes in that season.
3. IF `duration_seconds` is NULL for one or more episodes in a season, THEN THE App SHALL display the total duration as "~Xh Ym" with a tilde prefix to indicate an estimate.
4. THE season info popover SHALL close when the user clicks outside it or presses Escape.

---

### Requirement 7: Single Movie Sorting

**User Story:** As a user, I want to sort my single movies by different criteria, so that I can find movies quickly.

#### Acceptance Criteria

1. THE Detail_Panel movie list SHALL provide a sort control with the following options: Name (A–Z), Name (Z–A), File Size (largest first), File Size (smallest first), Duration (longest first), Duration (shortest first), Quality (highest first), Date Added (newest first).
2. WHEN the user selects a sort option, THE App SHALL re-render the movie list in the Detail_Panel in the selected order without reloading from disk.
3. THE App SHALL persist the user's last-selected sort option across app restarts using a local preferences file.
4. THE sort control SHALL default to Name (A–Z) on first launch.

---

### Requirement 8: Episode Context Panel

**User Story:** As a user, I want to access episode actions from a context panel, so that I can delete, flag, favorite, or open episodes without accidentally starting playback.

#### Acceptance Criteria

1. WHEN the user clicks anywhere on an Episode_Row except the play button, THE App SHALL open the Context_Panel for that episode.
2. THE Context_Panel SHALL contain the following actions: Play, Delete File, Flag Episode, Add to Favorites, Open With (mark as finished), Show in Files, and Mark as Watched.
3. WHEN the user selects "Play" from the Context_Panel, THE App SHALL initiate playback using the existing `check_and_play` logic.
4. WHEN the user selects "Delete File" from the Context_Panel, THE App SHALL display a confirmation dialog before permanently deleting the file from disk and removing the episode record from the Database.
5. WHEN the user selects "Flag Episode", THE App SHALL toggle a flagged state on the episode in the Database and update the Episode_Row icon to reflect the flag.
6. WHEN the user selects "Add to Favorites", THE App SHALL add the episode to the Favorites collection and update the Favorites tab (see Requirement 10).
7. WHEN the user selects "Open With", THE App SHALL mark the episode as completed in the Database and treat it as finished without requiring playback.
8. WHEN the user selects "Show in Files", THE App SHALL open the system file manager at the directory containing the episode file.
9. WHEN the user selects "Mark as Watched", THE App SHALL mark the episode as completed in the Database and refresh the Detail_Panel.
10. THE Context_Panel SHALL close when the user presses Escape or clicks outside it.

---

### Requirement 9: Video Thumbnails

**User Story:** As a user, I want to see thumbnail images for movies and episodes, so that I can visually identify content at a glance.

#### Acceptance Criteria

1. WHEN a show or movie is first scanned, THE App SHALL extract a thumbnail image from the video file using `ffmpeg` at a seek position of 10% of the total duration.
2. THE App SHALL store extracted thumbnails as JPEG files in a dedicated cache directory (`~/.cache/continuum/thumbnails/`) named by the episode's database ID.
3. THE Sidebar TV Shows tab SHALL display the thumbnail from the first episode of the first season for each show.
4. THE Sidebar Single Movies tab header area SHALL display the thumbnail of the currently-watched (in-progress) movie, or the most recently added movie if none is in progress.
5. WHEN a thumbnail file already exists in the cache for an episode, THE App SHALL use the cached file and SHALL NOT re-extract it.
6. IF thumbnail extraction fails for a file, THEN THE App SHALL display a placeholder icon and SHALL NOT retry extraction until the next scan.
7. THE App SHALL extract thumbnails asynchronously on a background thread so that thumbnail loading does not block the GTK main thread.

---

### Requirement 10: Favorites Tab

**User Story:** As a user, I want a Favorites tab where I can collect episodes and movies I want to revisit, so that I can find them quickly.

#### Acceptance Criteria

1. THE Sidebar SHALL include a "Favorites" tab displaying all episodes and movies that have been added to Favorites via the Context_Panel.
2. WHEN the user selects the Favorites tab, THE App SHALL populate the Detail_Panel with all favorited items grouped by show title.
3. THE Database SHALL store a `favorited` boolean column on the `watch_progress` table (or equivalent) to persist Favorites across restarts.
4. WHEN the user removes an item from Favorites via the Context_Panel, THE App SHALL update the Database and refresh the Favorites tab.
5. WHEN the Favorites tab is selected and no favorites exist, THE Detail_Panel SHALL display the text "No favorites yet".

---

### Requirement 11: Layout Toggle (List / Grid View)

**User Story:** As a user, I want to switch between list view and grid view for the movie library, so that I can choose the display density that suits me.

#### Acceptance Criteria

1. THE Detail_Panel SHALL provide a toggle button allowing the user to switch between list view and grid view.
2. WHILE in list view, THE App SHALL render each movie or episode as an Episode_Row (current behavior).
3. WHILE in grid view, THE App SHALL render each movie or episode as a card showing the Thumbnail, title, and watch status in a responsive grid with a minimum card width of 160 pixels.
4. THE App SHALL persist the user's layout preference (list or grid) across app restarts.
5. THE layout toggle SHALL be available for the Single Movies Detail_Panel and the TV Shows Detail_Panel.

---

### Requirement 12: History Tab and Persistent Watch History

**User Story:** As a user, I want a History tab that records everything I have watched, so that I can review my viewing history and clear it if needed.

#### Acceptance Criteria

1. THE Sidebar SHALL include a "History" tab with two sub-sections: "TV Shows" and "Movies".
2. WHEN an episode or movie is marked as completed, THE Database SHALL record `first_watched_at` (Unix timestamp of first completion) and `last_watched_at` (Unix timestamp of most recent completion) for that item.
3. THE History tab SHALL display completed shows and movies sorted by the user's selected sort option.
4. THE History tab SHALL provide sort options: Date Watched (most recent first), Time to Finish (calculated as `last_watched_at - first_watched_at`), Rating (highest first), Completion Rate (percentage of episodes watched for TV shows), and Title (A–Z).
5. WHEN the user selects "Clear History" in the History tab, THE App SHALL display a confirmation dialog and, upon confirmation, delete all `watch_progress` records from the Database.
6. WHEN a file is deleted via the Context_Panel, THE App SHALL remove the item from the Finished tab but retain it in the History tab with a "File deleted" indicator.
7. THE Database SHALL store `first_watched_at` as a non-nullable column added via a migration, defaulting to `last_watched_at` for existing records.

---

### Requirement 13: Dark / Light Mode

**User Story:** As a user, I want the App to follow my system theme by default and allow me to override it manually, so that the App always looks comfortable.

#### Acceptance Criteria

1. THE App SHALL default to following the system color scheme as reported by `adw::StyleManager::color_scheme()`.
2. THE App SHALL provide a theme toggle in the preferences or header bar allowing the user to select: System Default, Light, or Dark.
3. WHEN the user selects a theme override, THE App SHALL apply it immediately by calling `adw::StyleManager::set_color_scheme()` and persist the selection to the preferences file.
4. WHEN the system theme changes while the App is running and the user has selected "System Default", THE App SHALL update its appearance automatically without requiring a restart.

---

### Requirement 14: Smart Movie Detection (No Year Required)

**User Story:** As a user, I want video files without a year or episode number to be treated as movies, so that my library is organized correctly even for files with minimal metadata in their names.

#### Acceptance Criteria

1. WHEN the Parser encounters a filename that contains no episode pattern (SxxExx, NxNN, or fansub format) and no year, THE Parser SHALL classify it as a Movie with the cleaned filename stem as the title.
2. THE Parser SHALL apply the existing `clean_show_title` logic to derive the movie title from the filename stem.
3. WHEN a file is classified as a Movie under this rule, THE App SHALL list it under Single Movies in the Sidebar.
4. THE Parser SHALL still prefer episode classification over movie classification when an episode pattern is present, regardless of whether a year is present.

---

### Requirement 15: Continue Watching Enhancements

**User Story:** As a user, I want the Continue Watching section to show elapsed time, automatically remove finished content, and limit visible entries, so that it stays relevant and uncluttered.

#### Acceptance Criteria

1. WHEN rendering a Continue Watching entry, THE App SHALL display the elapsed time since the first Watch_Session began for that item, formatted as "X days ago" or "Xh Ym ago" for items started within the last 24 hours.
2. WHEN an episode or movie reaches the 85% completion threshold and is marked as finished, THE App SHALL remove it from the Continue Watching section and the TV Shows / Single Movies tabs and add it to the Finished tab.
3. WHEN a file is deleted via the Context_Panel, THE App SHALL remove the item from the Finished tab and retain it only in the History tab.
4. THE Continue Watching, TV Shows, Single Movies, and Finished tabs SHALL each display a maximum of 3 entries by default, with a "Show more" button revealing the remaining entries.
5. WHEN the user clicks "Show more", THE App SHALL reveal all remaining entries in that section without navigating away.

---

### Requirement 16: Tab Order

**User Story:** As a user, I want the Sidebar tabs in a logical order, so that the most frequently used sections are at the top.

#### Acceptance Criteria

1. THE Sidebar SHALL display tabs in the following top-to-bottom order: Continue Watching, TV Shows, Single Movies, Finished, Favorites, History.
2. THE App SHALL not display any tabs outside this defined order.

---

### Requirement 17: About Page

**User Story:** As a user, I want an About page listing developer contact information, so that I know who made the App and how to reach them.

#### Acceptance Criteria

1. THE App SHALL provide an "About Continuum" dialog accessible from the application menu or header bar.
2. THE About dialog SHALL display: application name ("Continuum"), version number, license (GPL-3.0), developer name, and a contact email or URL.
3. THE App SHALL use the `adw::AboutWindow` widget to render the About dialog.

---

### Requirement 18: Progress Tracking on Sidebar

**User Story:** As a user, I want to see progress bars on the TV Shows tab and on each season header, so that I can tell at a glance how far I am through a show or season.

#### Acceptance Criteria

1. THE TV Shows tab SHALL display a Progress_Bar beneath each show entry in the Sidebar showing `watched_episodes / total_episodes` as a fraction.
2. THE TV Shows tab SHALL display a percentage label next to the Progress_Bar (e.g., "42%").
3. THE Season_Header in the Detail_Panel SHALL display a Progress_Bar showing `watched_episodes_in_season / total_episodes_in_season` as a fraction.
4. WHEN the watch progress for a show or season changes (e.g., after playback), THE App SHALL refresh the Sidebar and Detail_Panel progress indicators without requiring a full app restart.
5. THE Progress_Bar fraction SHALL be computed as `completed_episodes / total_episodes` where `completed` is determined by the `watch_progress.completed` flag in the Database.

---

### Requirement 19: Dashboard

**User Story:** As a user, I want a Dashboard showing my watch-time trends, so that I can understand my viewing habits over time.

#### Acceptance Criteria

1. THE App SHALL provide a "Dashboard" view accessible from the Sidebar or header bar.
2. THE Dashboard SHALL display total watch time for the current week and current month, computed from Watch_Session data stored in the Database.
3. THE Dashboard SHALL display a bar chart showing watch time per week for the past 12 weeks and per month for the past 12 months.
4. THE Dashboard SHALL list shows in decreasing order of watch time for the selected period (week or month), showing show title and total watch time.
5. THE Database SHALL record watch time per Watch_Session by storing `session_start`, `session_end`, and `episode_id` in a new `watch_sessions` table, so that Dashboard queries can aggregate by calendar week and month.
6. WHEN the user switches between "Weekly" and "Monthly" views on the Dashboard, THE App SHALL re-render the bar chart and show list for the selected period.
7. THE bar chart SHALL be rendered using a GTK DrawingArea or compatible widget; no external charting library is required.

---

### Requirement 20: Season Progress Bar

**User Story:** As a user, I want a progress bar on each season header showing how far I am through that season, so that I can track my progress without expanding the season.

#### Acceptance Criteria

1. THE Season_Header SHALL display a Progress_Bar showing `completed_episodes / total_episodes` for that season.
2. THE Season_Header Progress_Bar SHALL be visible whether the season is collapsed or expanded.
3. WHEN all episodes in a season are marked as completed, THE Season_Header Progress_Bar SHALL display a full (1.0 fraction) bar.

*(Note: This requirement elaborates on Requirement 18 criterion 3 with the additional constraint that the bar is visible in the collapsed state.)*

---

### Requirement 21: Watch Session Timing

**User Story:** As a user, I want the App to record when I start and stop watching, so that the History tab and Dashboard can show accurate timing data.

#### Acceptance Criteria

1. WHEN a Watch_Session begins (MPV is launched), THE Database SHALL record `session_start` as the current Unix timestamp in the `watch_sessions` table.
2. WHEN a Watch_Session ends (MPV exits), THE Database SHALL record `session_end` as the current Unix timestamp and `duration_seconds` as `session_end - session_start`.
3. THE `watch_sessions` table SHALL store: `id`, `episode_id`, `session_start`, `session_end`, `duration_seconds`, and `completed` (whether the session ended with the episode marked finished).
4. THE Dashboard SHALL aggregate `duration_seconds` from `watch_sessions` grouped by ISO calendar week and calendar month for its charts and totals.
5. THE History tab "Time to Finish" sort SHALL use `MIN(session_start)` and `MAX(session_end)` across all sessions for a show to compute elapsed calendar time.

---

### Requirement 22: File Parser Round-Trip Integrity

**User Story:** As a developer, I want the filename parser to produce stable, lossless output, so that re-scanning a library does not create duplicate or corrupted entries.

#### Acceptance Criteria

1. THE Parser SHALL produce identical output when called twice on the same filename string (idempotence).
2. FOR ALL filenames that the Parser classifies as Episode or Movie, the extracted title SHALL be a non-empty string after `clean_show_title` is applied.
3. THE Parser SHALL not panic or return an error for any valid UTF-8 filename string, including empty strings and strings containing only whitespace.
4. FOR ALL filenames classified as Episode, the `season` field SHALL be a positive integer and the `episode` field SHALL be a positive integer.
5. THE Scanner SHALL produce the same set of `VideoFile` entries when scanning the same directory twice without filesystem changes (determinism).

