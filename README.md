# Herolapse Studio

**Herolapse Studio v2.1** is a fast, cross-platform **Rust** desktop application designed for long-term timelapse photographers and videographers. Built from the ground up for **100,000+ photo workloads** (including multi-terabyte NAS datasets), it streamlines photo filtering, manual frame inspection, EXIF timestamp watermarking, Premiere Pro sequence renaming, and quick MP4 preview rendering.

*(The legacy Python/CustomTkinter version is preserved in git history under tag `v1-python-legacy`.)*

---

## Key Features

### 1. Hero Select (High-Throughput Timelapse Filter)
Scan massive photo directories once into a local WAL-mode SQLite cache (`herolapse_studio_cache.db`) and filter interactively in milliseconds:
- **3-Stage Bounded Pipeline & Fast NAS Mode:** Dedicated I/O intake workers, parallel CPU decoding with pure-Rust **JPEG DCT downscaling**, batched SQLite WAL writes, live `photos/s` throughput & ETA, and an optional **Fast NAS Mode** that reads only the first 64 KB JPEG header to extract embedded EXIF thumbnails (up to 10×–30× faster over SMB/NFS).
- **Automatic Cache Pruning:** Automatically removes deleted or moved photos from the SQLite cache on every scan.
- **Time, Exposure & Sharpness Filtering with Live Histograms:** Filter by date range, time-of-day, weekdays, **EV100** exposure range, and **Laplacian sharpness** — backed by SQL-aggregated inline distribution histograms directly inside the filter cards.
- **Lightbox Inspector & Manual Frame Exclusion:** Click any thumbnail to open a full-resolution Lightbox modal with EXIF HUD (`date`, `EV100`, `sharpness`, `dimensions`, `filename`), keyboard navigation (`←` / `→` / `Esc`), and one-key manual frame exclusion (`X` / `Delete`) persisted in SQLite with one-click reset.
- **Persistent Settings & Named Filter Presets:** Automatically remembers your language, Fast NAS preference, and last directories across restarts, and lets you save, load, and delete reusable filter presets (`JSON` in your OS config directory).
- **Direct Filtered Pipeline (`Send to...`):** Hand off your filtered (and manually curated) photo list directly to **TimeStamper**, **Sequence Builder**, or **Quick Timelapse** without duplicating gigabytes of photos on disk first.

### 2. TimeStamper (Interactive EXIF Watermark Tool)
Burn EXIF `DateTimeOriginal` timestamps directly onto JPEG frames while preserving original EXIF metadata verbatim:
- **Interactive Draggable Placement:** Drag the timestamp overlay directly on a live sample photo preview using normalized coordinates that scale cleanly to any resolution.
- **Crisp Typography & Filtered Handoff:** Renders anti-aliased **Inter** TrueType glyphs in parallel across all CPU cores, supporting both whole directories and direct filtered selections from Hero Select.

### 3. Sequence Builder (Premiere Pro Renamer)
Prepare chronological, zero-padded image sequences (`timelapse_000001.jpg`, `timelapse_000002.jpg`, ...) for Adobe Premiere Pro and other NLEs:
- **Fast Parallel EXIF-Header Sorting:** Reads EXIF capture timestamps without decoding pixel buffers (with `mtime` fallback), or preserves exact Hero Select filtered order.
- **Copy or Collision-Safe In-Place Mode:** Supports copying to a new folder or two-phase in-place renaming with automatic Phase-1 rollback on cancel.

### 4. Quick Timelapse (Streaming MP4 Preview Renderer)
Generate smooth `1920×1080` H.264 `.mp4` previews directly from indexed folders or Hero Select filtered selections:
- **Index-First Sampling:** Only decodes the exact subset of frames required for the target duration and FPS.
- **Anti-Flicker Cross-Fade:** Optional 50% opacity frame blending between consecutive frames.
- **O(1) Memory Streaming & On-Demand FFmpeg Download:** Pipes Lanczos-resized RGB24 frames directly into `ffmpeg` (`libx264` / `yuv420p` / `+faststart`). On Windows, if `ffmpeg` is not installed, Herolapse Studio prompts to download the matching `ffmpeg-windows-x86_64.exe` release asset automatically.

### 5. Multi-Language & Branded Studio UI
- Live **English / Italiano** language switcher in the header.
- Custom dark studio theme (`#167BFF` accent, bundled `Inter` font, ambient gradient canvas, crisp SVG icons, and embedded Windows PE executable icon).

---

## Prerequisites

- **Linux Prebuilt AppImage:** Self-contained cross-distro `AppImage` (includes `ffmpeg`) — no installation required.
- **Windows Prebuilt Binary:** Standalone `herolapse-studio-windows-x86_64.exe`. If `ffmpeg` is not on `PATH`, Quick Timelapse offers a one-click prompt to download `ffmpeg-windows-x86_64.exe` from the matching GitHub Release.
- **Building from source:** Rust stable toolchain (`rustc` + `cargo`). On Linux, standard X11/Wayland/OpenGL dev libraries (`libxkbcommon`, `libwayland`, `libgtk-3`, `libxcb`) and `ffmpeg` for running tests.

---

## Running & Building

### Prebuilt Binaries
Download the latest release from the **[GitHub Releases](../../releases)** page:
- **Linux:** `herolapse-studio-x86_64.AppImage` (`chmod +x` and run)
- **Windows:** `herolapse-studio-windows-x86_64.exe` (and optional `ffmpeg-windows-x86_64.exe`, downloadable automatically from inside the app)

### From Source (Linux / Windows)
```bash
# Run the full test suite
cargo test

# Launch the desktop app (release build recommended for full speed)
cargo run --release

# Build standalone release binary
cargo build --release
```

### NixOS Development Shell
A ready-to-use `shell.nix` is included with `rustc`, `cargo`, `rustfmt`, `clippy`, `ffmpeg`, and `eframe` graphics libraries:
```bash
nix-shell --run "cargo test"
nix-shell --run "cargo run --release"
```

---

## Architecture & Spec-Driven Development (SDD)

Herolapse Studio v2.1 was engineered under Spec-Driven Development with immutable specifications in [`specs/`](specs/) (`SPEC-001` through `SPEC-014`) and full integration test coverage in [`tests/`](tests/):

- `src/core/` — Pure, headless, multi-threaded domain engines (`indexer`, `hero_select`, `settings`, `time_stamper`, `sequence_builder`, `quick_timelapse`).
- `src/ui/` — `eframe`/`egui` desktop shell, EN/IT `i18n`, studio `theme`, and `resvg` vector `icons`.
- `packaging/linux/` — Cross-distro Linux `.desktop` entry and `AppImage` builder script.
- `.github/workflows/ci.yml` — Automated formatting, Clippy, cross-platform test suite (Linux & Windows), and tag-triggered GitHub Releases (`v*`).

## License

See [LICENSE](LICENSE).
