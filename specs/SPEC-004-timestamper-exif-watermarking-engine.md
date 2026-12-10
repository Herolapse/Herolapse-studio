---
id: SPEC-004
title: "TimeStamper EXIF Watermarking Engine"
status: completed
depends_on:
  - SPEC-001
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/time_stamper.rs
---



# SPEC-004: TimeStamper EXIF Watermarking Engine

## 1. Context & Motivation (Why)

Timelapse photographers often need to burn the capture date and time directly onto each frame (e.g., for construction documentation or long-term environmental monitoring) while preserving original camera EXIF metadata for downstream tools. The legacy Python implementation processed JPEGs single-threaded and hardcoded pixel coordinates `(3900, 3200)` that broke on different resolutions and couldn't be adjusted per project. This specification defines a parallel, pure-Rust EXIF watermarking engine with configurable placement coordinates (supporting both normalized `0.0..=1.0` coordinates for draggable UI positioning and absolute pixel coordinates) capable of processing 100K+ JPEGs efficiently while preserving raw EXIF segments.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (JPEG Discovery)**: Discover top-level (non-recursive) `.jpg` and `.jpeg` files (case-insensitive) inside `input_dir`. Ignore other file types and subdirectories.
- **REQ-2 (EXIF `DateTimeOriginal` Extraction & Formatting)**: Extract `DateTimeOriginal` from each JPEG's EXIF data (`YYYY:MM:DD HH:MM:SS`) and format it as two lines: `YYYY/MM/DD\nHH:MM:SS`. If a JPEG has no EXIF segment or no valid `DateTimeOriginal`, fail only that image (`Ok(false)`) without aborting the batch.
- **REQ-3 (Configurable Coordinate & Font Watermark Rendering)**: Render the two-line timestamp onto the decoded RGB image using a pure-Rust bundled font (no OS font lookup required) according to `WatermarkConfig`:
  - **Coordinate modes (`WatermarkPosition`)**:
    - `Normalized { x_pct: f32, y_pct: f32 }` (default: `x_pct = 0.75, y_pct = 0.85`): maps `(x_pct * img_w, y_pct * img_h)` to pixel origin, clamped inside `[0, img_w - text_w]` and `[0, img_h - text_h]` so dragging anywhere in `[0.0, 1.0]` in a scaled UI preview produces consistent, never-clipped placement across any image resolution.
    - `Absolute { x: i32, y: i32 }`: places the timestamp top-left origin at exact pixel coordinates `(x, y)`.
  - Expose `resolve_timestamp_origin(img_w: u32, img_h: u32, text_w: u32, text_h: u32, position: &WatermarkPosition) -> (i32, i32)` so the engine and draggable UI preview (`SPEC-007`) share identical coordinate math.
  - Default color: red `[255, 0, 0]`; default font size: `4.5%` of image height (minimum `12.0px`), overridable via `font_size_px: Option<f32>`.
- **REQ-4 (JPEG Encoding with EXIF Preservation)**: Save the watermarked image as JPEG at configured quality (default `95`) while preserving the original raw EXIF `APP1` segment (`0xFFE1` starting with `Exif\0\0`) verbatim in the output JPEG so downstream EXIF readers see identical metadata.
- **REQ-5 (Parallel Cancellable Batch Processing)**: Process all discovered JPEGs in parallel using `rayon`:
  - Create `output_dir` recursively if it does not exist.
  - Check `cancel_flag: &AtomicBool` before starting each image; when `true`, stop processing remaining files and return `StampReport` with `cancelled: true`.
  - Invoke `progress_cb(completed, total, filename, success)` after each processed image (thread-safe).

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/time_stamper.rs
#[derive(Debug, Clone, PartialEq)]
pub enum WatermarkPosition {
    /// Normalized top-left coordinates in [0.0, 1.0], clamped so text stays in-bounds.
    Normalized { x_pct: f32, y_pct: f32 },
    /// Exact pixel top-left coordinates.
    Absolute { x: i32, y: i32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct WatermarkConfig {
    pub position: WatermarkPosition, // default Normalized { x_pct: 0.75, y_pct: 0.85 }
    pub font_size_px: Option<f32>,   // None => 4.5% of image height (min 12.0)
    pub color_rgb: [u8; 3],          // default [255, 0, 0]
    pub jpeg_quality: u8,            // default 95 (1..=100)
}

impl Default for WatermarkConfig { /* ... */ }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StampReport {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub cancelled: bool,
}

pub fn format_exif_timestamp(raw: &str) -> crate::error::Result<String>;

pub fn resolve_timestamp_origin(
    img_w: u32,
    img_h: u32,
    text_w: u32,
    text_h: u32,
    position: &WatermarkPosition,
) -> (i32, i32);

pub fn stamp_single_image(
    input_path: &Path,
    output_path: &Path,
    config: &WatermarkConfig,
) -> crate::error::Result<bool>;

pub fn stamp_directory<F>(
    input_dir: impl AsRef<Path>,
    output_dir: impl AsRef<Path>,
    config: &WatermarkConfig,
    progress_cb: F,
    cancel_flag: &std::sync::atomic::AtomicBool,
) -> crate::error::Result<StampReport>
where
    F: Fn(usize, usize, &str, bool) + Send + Sync;
```

### 2.3 Edge Cases & Error Handling

- **Invalid directories or config**: If `input_dir` does not exist or is not a directory, if `config.jpeg_quality == 0 || config.jpeg_quality > 100`, or if `Normalized { x_pct, y_pct }` contains `NaN`, `< 0.0`, or `> 1.0`, return `Err(AppError::InvalidInput(...))`.
- **Missing or malformed EXIF**: `stamp_single_image` on a JPEG without EXIF or without `DateTimeOriginal` MUST NOT panic or write a corrupted output file; it returns `Ok(false)` and `stamp_directory` increments `report.failed`.
- **Corrupted JPEG**: Unreadable/corrupted JPEG bytes return `Ok(false)` inside `stamp_single_image` (incrementing `failed` in batch mode) so one bad file in a 140K dataset never aborts the batch.
- **Empty `input_dir`**: Returns `Ok(StampReport { total: 0, succeeded: 0, failed: 0, cancelled: false })`.
- **Same `input_dir` and `output_dir`**: Must be rejected with `Err(AppError::InvalidInput(...))` to prevent accidental in-place overwrite of raw originals.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT modify `PhotoIndexer` (`SPEC-002`) or `HeroSelectEngine` (`SPEC-003`).
- Do NOT implement the interactive drag-and-drop UI widget in this spec (that belongs to `SPEC-007`, which will bind directly to `WatermarkPosition::Normalized`).
- Do NOT depend on system-installed fonts or external CLI tools (`imagemagick`, `exiftool`).
- Do NOT process non-JPEG formats (`.png`, `.bmp`, `.tiff`) in TimeStamper.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-2): Given EXIF `DateTimeOriginal = "2025:06:15 14:30:05"`, when `format_exif_timestamp` is called, then it returns `Ok("2025/06/15\n14:30:05")`; given `"invalid-date"`, it returns `Err(AppError::InvalidInput(_))`.
- **AC-2** (covers REQ-3, REQ-4): Given a solid-black `800x600` JPEG containing EXIF `DateTimeOriginal = "2025:06:15 14:30:05"`, when `stamp_single_image` runs with `Normalized { x_pct: 0.05, y_pct: 0.05 }` (top-left) vs default `Normalized { x_pct: 0.75, y_pct: 0.85 }` (bottom-right), then both return `Ok(true)`, red-dominant pixels (`r > 180 && g < 80 && b < 80`) appear in the top-left quadrant for the first and in the bottom-right quadrant for the second, AND re-reading EXIF from both output JPEGs still yields `DateTimeOriginal == "2025:06:15 14:30:05"`.
- **AC-3** (covers REQ-3): Given `resolve_timestamp_origin(800, 600, 200, 80, &Normalized { x_pct: 1.0, y_pct: 1.0 })`, then it clamps cleanly to `(600, 520)` so the text box stays inside image bounds; given `Absolute { x: 42, y: 99 }`, it returns `(42, 99)`.
- **AC-4** (covers REQ-1, REQ-5): Given an `input_dir` with 4 valid EXIF JPEGs, 1 JPEG without EXIF, and 1 `.png` file, when `stamp_directory` runs, then `total == 5`, `succeeded == 4`, `failed == 1`, `cancelled == false`, and the 4 stamped JPEGs exist in `output_dir`.
- **AC-5** (covers REQ-5, negative/edge case): Given `cancel_flag` pre-set to `true`, when `stamp_directory` runs on a directory with JPEGs, then `cancelled == true` and `succeeded == 0`.
- **AC-6** (covers Edge Cases, negative/edge case): Given `input_dir == output_dir`, a non-existent `input_dir`, `jpeg_quality == 0`, or `Normalized { x_pct: 1.5, y_pct: 0.5 }`, when `stamp_directory` is called, then it returns `Err(AppError::InvalidInput(_))`.

## 5. Verification & Test Strategy

- **Test Levels**: Unit and integration tests in `tests/` using synthetic JPEGs with and without EXIF APP1 segments in temporary directories (`tempfile`).
- **Target Test Files**: `tests/time_stamper.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`) and programmatic JPEG + EXIF generator helpers.
- **Test Runner Command**: `cargo test`
