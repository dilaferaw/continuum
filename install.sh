#!/usr/bin/env bash
# Continuum - Install script for Pop!_OS / Ubuntu
set -e

INSTALL_BIN="/usr/local/bin"
INSTALL_SHARE="/usr/local/share"

echo "=== Continuum Installer ==="

# 1. Install system dependencies if missing
echo "Checking dependencies..."
MISSING=()
pkg-config --exists gtk4        2>/dev/null || MISSING+=(libgtk-4-dev)
pkg-config --exists libadwaita-1 2>/dev/null || MISSING+=(libadwaita-1-dev)
command -v ffprobe &>/dev/null  || MISSING+=(ffmpeg)
command -v mpv     &>/dev/null  || MISSING+=(mpv)

if [ ${#MISSING[@]} -gt 0 ]; then
    echo "Installing: ${MISSING[*]}"
    sudo apt-get install -y "${MISSING[@]}"
fi

# 2. Install Rust if missing
if ! command -v cargo &>/dev/null; then
    echo "Installing Rust..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path
    source "$HOME/.cargo/env"
fi
source "$HOME/.cargo/env" 2>/dev/null || true

# 3. Build release binaries
echo "Building Continuum..."
cargo build --release

# 4. Install binaries
echo "Installing binaries..."
sudo install -m 755 target/release/continuum "$INSTALL_BIN/continuum"
sudo install -m 755 target/release/scan       "$INSTALL_BIN/continuum-scan"

# 5. Install desktop entry
echo "Installing desktop entry..."
sudo mkdir -p "$INSTALL_SHARE/applications"
sudo tee "$INSTALL_SHARE/applications/continuum.desktop" > /dev/null << 'DESKTOP'
[Desktop Entry]
Name=Continuum
Comment=Local video library manager for TV series and movies
Exec=continuum
Icon=video-x-generic
Terminal=false
Type=Application
Categories=AudioVideo;Video;Player;
Keywords=video;tv;series;movies;library;
StartupNotify=true
DESKTOP

# 6. Update desktop database
update-desktop-database "$INSTALL_SHARE/applications" 2>/dev/null || true

echo ""
echo "=== Done! ==="
echo "Run 'continuum' to launch the app."
echo "Run 'continuum-scan /path/to/videos' to scan a folder from the terminal."
