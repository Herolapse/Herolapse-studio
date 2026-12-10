---
id: SPEC-013
title: "Direct Filtered Pipeline (Chained Workflow)"
status: completed
depends_on:
  - SPEC-003
  - SPEC-004
  - SPEC-005
  - SPEC-006
  - SPEC-011
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/direct_filtered_pipeline.rs
---



# SPEC-013: Direct Filtered Pipeline (Chained Workflow)

## 1. Context & Motivation (Why)

On 140K-photo NAS datasets, filtering down to 10,000–30,000 hero frames and copying them to an intermediate folder just to stamp timestamps, build a Premiere sequence, or render a Quick Timelapse wastes hundreds of gigabytes of storage and tens of minutes of I/O. This specification enables passing Hero Select's active filtered filename list directly into TimeStamper, Sequence Builder, and Quick Timelapse without an intermediate copy step.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Filtered-List TimeStamper Entry Point)**: Add `stamp_file_list(input_dir, filenames: &[String], output_dir, config, progress_cb, cancel_flag) -> Result<StampReport>` to `src/core/time_stamper.rs` that processes ONLY the specified `filenames` inside `input_dir` in parallel, with the same validation, EXIF preservation, and cancellation semantics as `stamp_directory`.
- **REQ-2 (Filtered-List Sequence Builder Entry Point)**: Add `build_sequence_from_list(input_dir, filenames: &[String], mode, prefix, progress_cb, cancel_flag) -> Result<SequenceReport>` to `src/core/sequence_builder.rs` that exports/renames ONLY the specified `filenames` in their given chronological order (zero redundant EXIF re-reads), supporting both `CopyTo` and rollback-safe `InPlace` modes.
- **REQ-3 (Filtered-List Quick Timelapse Entry Point)**: Add `render_timelapse_from_list(source_dir, filenames: &[String], output_path, config, progress_cb, cancel_flag) -> Result<TimelapseReport>` to `src/core/quick_timelapse.rs` that samples and renders ONLY from the provided ordered `filenames` list (skipping DB/directory discovery).
- **REQ-4 (Chained Workflow UI Integration)**:
  - In Hero Select, provide `"Send to..."` actions (`TimeStamper`, `Sequence Builder`, `Quick Timelapse`) enabled whenever `total_filtered > 0` that query the active filtered filenames (`query_filenames` — BLOB-free, honoring `SPEC-011` manual exclusions), load `(source_dir, filtered_filenames)` into the target tab, and switch to that tab.
  - In TimeStamper, Sequence Builder, and Quick Timelapse, when a filtered selection is active, display a `#167BFF` pill banner (e.g., `"Using 1,420 filtered photos from Hero Select"`) with a `"Clear"` button to revert to full-directory mode (localized in EN/IT).
  - Expose headless-testable helpers on `HerolapseApp`: `send_hero_to_time_stamper()`, `send_hero_to_sequence_builder()`, `send_hero_to_quick_timelapse()`, and `active_filtered_handoff_count(tab: ActiveTab) -> Option<usize>`.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/time_stamper.rs
pub fn stamp_file_list<F>(
    input_dir: impl AsRef<Path>,
    filenames: &[String],
    output_dir: impl AsRef<Path>,
    config: &WatermarkConfig,
    progress_cb: F,
    cancel_flag: &std::sync::atomic::AtomicBool,
) -> crate::error::Result<StampReport>
where
    F: Fn(usize, usize, &str, bool) + Send + Sync;

// src/core/sequence_builder.rs
pub fn build_sequence_from_list<F>(
    input_dir: impl AsRef<Path>,
    filenames: &[String],
    mode: SequenceMode,
    prefix: &str,
    progress_cb: F,
    cancel_flag: &std::sync::atomic::AtomicBool,
) -> crate::error::Result<SequenceReport>
where
    F: Fn(SequencePhase, usize, usize) + Send + Sync;

// src/core/quick_timelapse.rs
pub fn render_timelapse_from_list<F>(
    source_dir: impl AsRef<Path>,
    filenames: &[String],
    output_path: impl AsRef<Path>,
    config: &TimelapseConfig,
    progress_cb: F,
    cancel_flag: &std::sync::atomic::AtomicBool,
) -> crate::error::Result<TimelapseReport>
where
    F: Fn(usize, usize) + Send + Sync;
```

### 2.3 Edge Cases & Error Handling

- **Empty `filenames` slice**:
  - `stamp_file_list` and `build_sequence_from_list` with `filenames.is_empty()` MUST return `Ok` with `total == 0, cancelled == false`.
  - `render_timelapse_from_list` with `filenames.is_empty()` MUST return `Err(AppError::InvalidInput(_))`.
- **Path traversal in `filenames`**: Any filename containing `/` or `\` or `..` MUST be rejected with `Err(AppError::InvalidInput(_))` so file lists cannot escape `input_dir`/`source_dir`.
- **Same directory guard**: `stamp_file_list` and `build_sequence_from_list(..., CopyTo)` MUST still reject `output_dir == input_dir` with `Err(AppError::InvalidInput(_))`.
- **Manual selection change**: Picking a new folder manually in TimeStamper, Sequence Builder, or Quick Timelapse MUST clear any previously handed-off filtered list.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT break existing directory-based functions (`stamp_directory`, `build_sequence`, `render_timelapse`).
- Do NOT copy files into temporary directories behind the scenes; operate directly on the source directory + filename slice.
- Do NOT alter any existing frozen test files.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1): Given an `input_dir` with 5 EXIF JPEGs, when `stamp_file_list` is called with only 2 filenames, then `report.total == 2`, `report.succeeded == 2`, and ONLY those 2 stamped JPEGs exist in `output_dir`.
- **AC-2** (covers REQ-2): Given an `input_dir` with 5 images, when `build_sequence_from_list` is called in `CopyTo` mode with 3 specific filenames `["c.jpg", "a.jpg", "e.jpg"]` and prefix `"sel"`, then ONLY `sel_1.jpg`, `sel_2.jpg`, and `sel_3.jpg` are created in `output_dir` matching that exact order.
- **AC-3** (covers REQ-3): Given a `source_dir` with 5 images, when `render_timelapse_from_list` is called with 2 filenames (`width = 160, height = 120, duration = 0.2, fps = 10.0, anti_flicker_fade = false`), then it produces a valid non-empty `.mp4` with `rendered_frames == 2`; given an empty slice `&[]`, it returns `Err(AppError::InvalidInput(_))`.
- **AC-4** (covers Edge Cases, negative/edge case): Given a filename containing path traversal (`"../escape.jpg"`), all three `*_from_list` / `stamp_file_list` functions return `Err(AppError::InvalidInput(_))`.
- **AC-5** (covers REQ-4): Given a `HerolapseApp` with 3 filtered photos (1 manually excluded via `SPEC-011`, leaving 2 active), when `send_hero_to_quick_timelapse()` is called, then `active_filtered_handoff_count(ActiveTab::QuickTimelapse) == Some(2)` and headless `render_ui(&ctx)` succeeds across all tabs in EN and IT.

## 5. Verification & Test Strategy

- **Test Levels**: Integration tests in `tests/` verifying all three filtered-list engine functions, path-traversal rejection, and headless UI handoff from Hero Select.
- **Target Test Files**: `tests/direct_filtered_pipeline.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`), synthetic JPEGs/PNGs, `ffmpeg` on `PATH`, and headless `egui::Context`.
- **Test Runner Command**: `cargo test`
