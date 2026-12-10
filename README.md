# Herolapse Studio

**Herolapse Studio v2.0** is a fast, cross-platform **Rust** desktop application designed for long-term timelapse photographers and videographers. Built from the ground up for **100,000+ photo workloads** (including multi-terabyte NAS datasets), it streamlines photo filtering, EXIF timestamp watermarking, Premiere Pro sequence renaming, and quick MP4 preview rendering.

*(The legacy Python/CustomTkinter version is preserved in git history under tag `v1-python-legacy`.)*

---

## Key Features

### 1. Hero Select (High-Throughput Timelapse Filter)
Scan massive photo directories once into a local WAL-mode SQLite cache (`herolapse_studio_cache.db`) and filter interactively in milliseconds:
- **3-Stage Bounded Pipeline:** Dedicated I/O intake workers (NAS/HDD-friendly), parallel CPU decoding with pure-Rust **JPEG DCT downscaling**, and batched SQLite WAL writes — with live `photos/s` throughput and ETA.
- **Time & Schedule Filtering:** Filter by date range, time-of-day window, and specific days of the week.
- **Exposure Control (EV100):** Auto-detects the dataset's EV100 range from EXIF (`ISO`, `FNumber`, `ExposureTime`) to exclude under/overexposed frames.
- **Quality Control (Sharpness):** Computes Laplacian variance scores and automatically recommends a 15th-percentile cutoff to exclude blurry, foggy, or rain-obscured shots.
- **Responsive Paginated Gallery & Parallel Copy:** Full-width responsive thumbnail grid (50 photos/page, bounded GPU memory) and resume-friendly parallel file copying.

### 2. TimeStamper (Interactive EXIF Watermark Tool)
Burn EXIF `DateTimeOriginal` timestamps directly onto JPEG frames while preserving original EXIF metadata verbatim:
- **Interactive Draggable Placement:** Drag the timestamp overlay directly on a live sample photo preview using normalized coordinates that scale cleanly to any resolution.
- **Crisp Typography:** Renders anti-aliased **Inter** TrueType glyphs in parallel across all CPU cores.

### 3. Sequence Builder (Premiere Pro Renamer)
Prepare chronological, zero-padded image sequences (`timelapse_000001.jpg`, `timelapse_000002.jpg`, ...) for Adobe Premiere Pro and other NLEs:
- **Fast Parallel EXIF-Header Sorting:** Reads EXIF capture timestamps without decoding pixel buffers (with `mtime` fallback).
- **Copy or Collision-Safe In-Place Mode:** Supports copying to a new folder or two-phase in-place renaming with automatic Phase-1 rollback on cancel.

### 4. Quick Timelapse (Streaming MP4 Preview Renderer)
Generate smooth `1920×1080` H.264 `.mp4` previews directly from indexed or raw folders:
- **Index-First Sampling:** Only decodes the exact subset of frames required for the target duration and FPS.
- **Anti-Flicker Cross-Fade:** Optional 50% opacity frame blending between consecutive frames.
- **O(1) Memory Streaming:** Pipes Lanczos-resized RGB24 frames directly into `ffmpeg` (`libx264` / `yuv420p` / `+faststart`).

### 5. Multi-Language & Branded Studio UI
- Live **English / Italiano** language switcher in the header.
- Custom dark studio theme (`#167BFF` accent, bundled `Inter` font, ambient gradient canvas, crisp SVG icons).

---

## Prerequisites

- **Runtime (Quick Timelapse only):** [`ffmpeg`](https://ffmpeg.org/) installed and available on `PATH`.
- **Building from source:** Rust stable toolchain (`rustc` + `cargo`). On Linux, standard X11/Wayland/OpenGL dev libraries (`libxkbcommon`, `libwayland`, `libgtk-3`, `libxcb`).

---

## Running & Building

### Prebuilt Binaries
Download the latest Linux (`herolapse-studio-linux-x86_64`) or Windows (`herolapse-studio-windows-x86_64.exe`) binary from the **[GitHub Releases](../../releases)** page.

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

Herolapse Studio v2.0 was engineered under Spec-Driven Development with immutable specifications in [`specs/`](specs/) (`SPEC-001` through `SPEC-009`) and full integration test coverage in [`tests/`](tests/):

- `src/core/` — Pure, headless, multi-threaded domain engines (`indexer`, `hero_select`, `time_stamper`, `sequence_builder`, `quick_timelapse`).
- `src/ui/` — `eframe`/`egui` desktop shell, EN/IT `i18n`, studio `theme`, and `resvg` vector `icons`.
- `.github/workflows/ci.yml` — Automated formatting, Clippy, cross-platform test suite (Linux & Windows), and tag-triggered GitHub Releases (`v*`).

## License

See [LICENSE](LICENSE).
