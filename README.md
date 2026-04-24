# Continuum

A local video library manager for TV series and movies on Linux (Pop!_OS / Ubuntu).

Built with Rust + GTK4 + libadwaita.

## Features

- Scan folders for video files — parses filenames automatically
- Organizes by show → season → episode
- Tracks watch progress with resume support
- Rating system (1–10) per episode, averaged per season and show
- "Did you finish?" dialog at 85%+ watched
- Predecessor episode warning (don't skip episodes)
- Continue Watching / Finished / TV Shows / Movies sidebar sections
- Plays via MPV

## Requirements

- Pop!_OS 24.04 / Ubuntu 24.04 (or similar)
- GTK4 + libadwaita
- ffmpeg (for metadata)
- mpv (for playback)
- Rust 1.86+

## Quick Install

```bash
git clone https://github.com/YOUR_USERNAME/continuum.git
cd continuum
./install.sh
```

## Build from source

```bash
# Install dependencies
sudo apt-get install -y libgtk-4-dev libadwaita-1-dev pkg-config build-essential ffmpeg mpv

# Install Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"

# Build and run
cargo run -p continuum

# Or release build
cargo build --release
./target/release/continuum
```

## Scan CLI

```bash
# Scan a folder and populate the database
continuum-scan ~/Videos
continuum-scan ~/Downloads
```

## Run tests

```bash
cargo test -p tv-library-core
```

## Project structure

```
crates/
  core/       — shared library (scanner, parser, database, metadata)
  desktop/    — GTK4 app (Continuum)
```

## License

GPL-3.0
