# Continuum

A local video library manager for TV series and movies on Linux (Pop!_OS / Ubuntu).

Built with Rust + GTK4 + libadwaita.

## Features

### Core Features
- Scan folders for video files — parses filenames automatically
- Organizes by show → season → episode
- Tracks watch progress with resume support
- Rating system (1–10) per episode, averaged per season and show
- "Did you finish?" dialog at 85%+ watched
- Predecessor episode warning (don't skip episodes)
- Plays via MPV with bundled fallback

### v2 Enhancements

**Scanning & Performance**
- Incremental scanning — only processes new or changed files
- Real-time scan progress with file counts and skip statistics
- Unicode normalization for international filenames (Amharic, Arabic, CJK, etc.)
- Smart movie detection — no year required for classification

**UI & Navigation**
- Collapsible seasons with auto-expand for in-progress content
- Season info popovers (episode count, duration, file size)
- Progress bars on TV show sidebar entries and season headers
- List/Grid view toggle for movies and episodes
- Dark/Light/System theme selector
- Elapsed time labels on Continue Watching entries

**Organization**
- Favorites tab — curate episodes and movies for quick access
- History tab — permanent watch history with multiple sort options
- Dashboard — weekly/monthly watch time charts and top shows
- Single Movies panel — dedicated view with sorting (name, size, duration, quality, date)

**Episode Actions**
- Context panel with Play, Mark as Watched, Add to Favorites, Flag Episode
- "Open With" — mark finished without playback
- "Show in Files" — open system file manager at file location
- Delete file with confirmation and history retention

**Thumbnails**
- Automatic thumbnail extraction from video files
- Displayed in sidebar, movie panels, and episode rows
- Cached for fast loading

**Watch Sessions**
- Records start/end time for every playback session
- Dashboard analytics based on session data
- Time-to-finish tracking for shows

## Requirements

- Pop!_OS 24.04 / Ubuntu 24.04 (or similar)
- GTK4 + libadwaita 1.5+
- ffmpeg (for metadata and thumbnail extraction)
- mpv (bundled with app, or system installation as fallback)
- Rust 1.86+

## Quick Install

```bash
git clone https://github.com/dilaferaw/continuum.git
cd continuum
./install.sh
```

The install script will:
- Install system dependencies (GTK4, libadwaita, ffmpeg)
- Build the release binaries
- Create desktop entry for application launcher

## Build from source

```bash
# Install dependencies
sudo apt-get install -y libgtk-4-dev libadwaita-1-dev pkg-config build-essential ffmpeg mpv

# Install Rust (if not already installed)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"

# Clone and build
git clone https://github.com/dilaferaw/continuum.git
cd continuum
cargo build --release

# Run the desktop app
./target/release/continuum

# Or run the scan CLI
./target/release/scan ~/Videos
```

## Development build

```bash
# Run desktop app in debug mode
cargo run -p continuum

# Run scan CLI in debug mode
cargo run -p continuum --bin scan -- ~/Videos
```

## Run tests

```bash
# Run all tests
cargo test

# Run core library tests only
cargo test -p tv-library-core

# Run property-based tests (may take longer)
cargo test -p tv-library-core -- --ignored
```

## Usage

1. Launch Continuum from your application menu or run `./target/release/continuum`
2. Click the "+" button to scan a video folder
3. Browse your library in the sidebar (Continue Watching, TV Shows, Movies)
4. Click an episode to play, or right-click for more options
5. Use the Dashboard to view watch statistics and trends

## Configuration

- Database: `~/.local/share/continuum/tv-library.db`
- Thumbnails: `~/.cache/continuum/thumbnails/`
- MPV watch-later: `~/.local/share/continuum/watch-later/`

## Project structure

```
crates/
  core/       — shared library (scanner, parser, database, metadata, thumbnails)
  desktop/    — GTK4 app (Continuum)
```

## License

GPL-3.0
