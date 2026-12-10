---
id: SPEC-007
title: "Desktop GUI Shell, i18n (EN/IT) & Tab Integration"
status: completed
depends_on:
  - SPEC-003
  - SPEC-004
  - SPEC-005
  - SPEC-006
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/ui_headless_tabs.rs
  - tests/ui_i18n_and_icon.rs
---



# SPEC-007: Desktop GUI Shell, i18n (EN/IT) & Tab Integration

## 1. Context & Motivation (Why)

With all five core engines (`SPEC-002` through `SPEC-006`) implemented and tested independently, users need a responsive, cross-platform (Linux & Windows) dark-themed desktop application that wires every workflow to native file pickers, non-blocking background worker threads, live progress bars, cancellation controls, an interactive draggable timestamp placement preview, and live multi-language support (English and Italian).

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Multi-Language i18n Module — EN & IT)**: Provide `src/ui/i18n.rs` defining `Language` (`En`, `It`) and an exhaustive `TextKey` enum with `t(lang: Language, key: TextKey) -> &'static str` (plus parameterized formatting helpers where needed). Every user-visible string across all tabs, headers, buttons, dialogs, and status messages MUST come from `i18n` so missing translations are caught at compile time and adding new languages only requires adding a match arm.
- **REQ-2 (Main Application Shell, Dark Theme & Icon)**: Launch an `eframe` desktop window (`Herolapse Studio`, initial viewport `1100x750`, dark theme `egui::Visuals::dark()`) with the window icon loaded from embedded `assets/herolapse.ico` bytes (`include_bytes!`). Render a top bar with 4 tabs (`Hero Select`, `TimeStamper`, `Sequence Builder`, `Quick Timelapse`) and a live language selector (`English` / `Italiano`). Launching `herolapse-studio` with no CLI flags opens the GUI; `--version` continues to work headlessly (`SPEC-001`).
- **REQ-3 (Tab 1 — Hero Select UI & Paginated Thumbnail Grid)**:
  - Left panel: Source/Destination folder pickers (`rfd`), start/end date (`YYYY-MM-DD`), start/end time (`HH:MM`), 7 weekday checkboxes (default Mon–Fri enabled), detected EV100 range + min/max inputs, blur-exclusion checkbox + sharpness threshold + detected mean/recommended readout, progress bar, and status label.
  - Right panel: 3-column scrollable thumbnail grid (`page_size = 50`), decoding only the current page's thumbnails into `egui::TextureHandle`s and dropping previous page textures on page change so GPU memory stays bounded regardless of 140K+ dataset size; Prev/Next pagination controls (`Page X of Y`), Apply Filters, Copy Filtered Photos, Cancel button during scan/copy, and filtered count label.
  - Selecting a source directory triggers a non-blocking background scan (`PhotoIndexer::scan_directory`) that auto-populates detected date range, EV100 range, and recommended sharpness upon completion.
- **REQ-4 (Tab 2 — TimeStamper UI with Draggable Timestamp Preview)**:
  - Input/Output folder pickers (`rfd`), progress bar, Start/Cancel buttons, and a live sample preview pane showing the first JPEG from `input_dir` with a **draggable timestamp overlay** bound directly to `WatermarkPosition::Normalized { x_pct, y_pct }` (clamped to `[0.0, 1.0]`), plus numeric `X%`/`Y%` display so the user can visually position the watermark per project before launching `stamp_directory` on a background thread.
- **REQ-5 (Tab 3 — Sequence Builder UI)**:
  - Input folder picker, Output folder picker (hidden when `In-Place` is enabled), `In-Place` checkbox, filename prefix input (default `"timelapse"`), progress bar, phase status label, and Start/Cancel buttons wired to `build_sequence` on a background thread.
- **REQ-6 (Tab 4 — Quick Timelapse UI)**:
  - Source folder picker, Output `.mp4` save-file picker (`rfd`), Duration (seconds, default `"10"`), FPS selector (`24`, `25`, `30`, `60`, default `"30"`), Anti-Flicker Fade checkbox (default enabled), progress bar, and Generate/Cancel buttons wired to `render_timelapse` on a background thread.
- **REQ-7 (Non-Blocking Background Task & Event Architecture)**: All long-running operations (scan, copy, watermark, sequence rename, video render) MUST execute off the UI thread, communicating progress/completion/errors via `std::sync::mpsc` channels polled each frame (`poll_events()`), with shared `Arc<AtomicBool>` cancellation flags so the UI never freezes.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/ui/i18n.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    En,
    It,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKey { /* all UI label, button, tab, and status keys */ }

pub fn t(lang: Language, key: TextKey) -> &'static str;
```

```rust
// src/ui/app.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTab {
    #[default]
    HeroSelect,
    TimeStamper,
    SequenceBuilder,
    QuickTimelapse,
}

pub struct HerolapseApp { /* language, active_tab, per-tab state & worker receivers */ }

impl HerolapseApp {
    pub fn new_headless() -> Self; // constructible without a GPU/window for tests
    pub fn render_ui(&mut self, ctx: &egui::Context);
    pub fn poll_worker_events(&mut self);
    pub fn set_language(&mut self, lang: Language);
    pub fn set_active_tab(&mut self, tab: ActiveTab);
}

// Helper for draggable preview coordinate conversion (pure math, testable headlessly)
pub fn drag_delta_to_normalized(
    current_x_pct: f32,
    current_y_pct: f32,
    delta_x_px: f32,
    delta_y_px: f32,
    preview_w: f32,
    preview_h: f32,
) -> (f32, f32);
```

### 2.3 Edge Cases & Error Handling

- **Invalid numeric or date inputs in UI**: Parsing invalid numbers (e.g., non-numeric EV, sharpness, duration, or FPS) or missing required directories/prefix MUST display an inline error/warning banner in the active tab without panicking or spawning a worker thread.
- **Zero-sized preview drag**: `drag_delta_to_normalized` when `preview_w <= 0.0` or `preview_h <= 0.0` MUST return the clamped current coordinates without `NaN` or division by zero; drags beyond edges MUST clamp to `[0.0, 1.0]`.
- **Concurrent operation guard**: While a tab's background worker is running, its primary Start button MUST be replaced by/disabled in favor of the Cancel button to prevent spawning overlapping workers on the same tab.
- **Icon loading**: Embedded `assets/herolapse.ico` MUST decode cleanly into `egui::IconData` (RGBA bytes + dimensions) on both Linux and Windows.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT duplicate domain logic (EXIF parsing, SQL queries, JPEG stamping, sequence renaming, FFmpeg piping) inside `src/ui/`; always delegate to `src/core/`.
- Do NOT require an X11/Wayland/GPU display server to run `cargo test`.
- Do NOT keep all 140K thumbnail textures in GPU memory; hold at most one page (`<= 50`) of `egui::TextureHandle`s at a time.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1): Given every variant of `TextKey`, when `t(Language::En, key)` and `t(Language::It, key)` are called, then every key returns a non-empty string for both languages and core tab/button labels differ appropriately between English and Italian.
- **AC-2** (covers REQ-2, REQ-3, REQ-4, REQ-5, REQ-6): Given `HerolapseApp::new_headless()` and a headless `egui::Context`, when `render_ui(&ctx)` is executed across all 4 `ActiveTab` values in both `Language::En` and `Language::It`, then every frame completes with zero panics and valid layout output.
- **AC-3** (covers REQ-2): Given the embedded `assets/herolapse.ico` loader helper, when called, then it returns valid RGBA `IconData` with `width > 0`, `height > 0`, and `rgba.len() == (width * height * 4) as usize`.
- **AC-4** (covers REQ-4, Edge Cases): Given `drag_delta_to_normalized(0.5, 0.5, 100.0, -50.0, 400.0, 200.0)`, then it returns `(0.75, 0.25)`; given an out-of-bounds drag `(+9999.0, -9999.0)`, it clamps to `(1.0, 0.0)`; given `preview_w == 0.0`, it returns `(0.5, 0.5)` without `NaN`.
- **AC-5** (covers REQ-3, REQ-7): Given a `HerolapseApp` pointing at a temporary directory with synthetic images, when a Hero Select scan and filter are triggered via its state methods and `poll_worker_events()` is polled until completion, then `total_filtered`, detected stats, and pagination state (`page_size == 50`, `current_page == 0`) update accurately without blocking.
- **AC-6** (covers Edge Cases, negative/edge case): Given invalid Quick Timelapse duration (`"abc"`) or empty Sequence Builder prefix (`""`) or missing TimeStamper directories, when start is triggered on the tab state, then no worker is spawned and an error message is populated in the tab's status/error state.

## 5. Verification & Test Strategy

- **Test Levels**: Headless unit and integration tests in `tests/` covering i18n completeness, embedded icon decoding, draggable coordinate clamping math, headless `egui::Context` rendering across all 4 tabs & both languages, validation error states, and end-to-end background worker polling.
- **Target Test Files**: `tests/ui_i18n_and_icon.rs`, `tests/ui_headless_tabs.rs`
- **Mocks / Fixtures Needed**: Headless `egui::Context` (no display server needed) and temporary directories (`tempfile::TempDir`).
- **Test Runner Command**: `cargo test`
