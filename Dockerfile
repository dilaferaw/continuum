# ── Stage 1: Build ──────────────────────────────────────────
FROM rust:1.86-bookworm AS builder

RUN apt-get update && apt-get install -y \
    pkg-config \
    libgtk-4-dev \
    libadwaita-1-dev \
    libglib2.0-dev \
    libsqlite3-dev \
    ffmpeg \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY . .

# Build only the core tests first (no GTK needed)
RUN cargo test -p tv-library-core

# Build the scan CLI binary
RUN cargo build --release --bin scan

# ── Stage 2: Runtime ────────────────────────────────────────
FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y \
    ffmpeg \
    mpv \
    libgtk-4-1 \
    libadwaita-1-0 \
    libglib2.0-0 \
    libsqlite3-0 \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /app/target/release/scan /usr/local/bin/scan

# Default: run tests and show help
CMD ["scan", "--help"]
