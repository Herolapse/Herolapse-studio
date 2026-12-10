---
id: SPEC-005
title: "Sequence Builder Chronological Renamer Engine"
status: completed
depends_on:
  - SPEC-001
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/sequence_builder.rs
---



# SPEC-005: Sequence Builder Chronological Renamer Engine

## 1. Context & Motivation (Why)

Non-linear video editors such as Adobe Premiere Pro require image sequences to be named with continuous, zero-padded numeric indices (e.g., `timelapse_000001.jpg`, `timelapse_000002.jpg`) in strict chronological order. The legacy Python tool scanned EXIF dates single-threaded and left temporary `TMP_RENAME_` files behind if cancelled mid-operation. This specification defines a fast, parallel EXIF-header-only chronological sorting and sequence renaming engine designed for 100K+ photo directories, supporting both copy-to-output and collision-safe, rollback-aware in-place renaming.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Supported Image Discovery & Fast Parallel Date Extraction)**: Discover top-level (non-recursive) files in `input_dir` matching `.jpg`, `.jpeg`, `.png`, `.tiff`, `.bmp` (case-insensitive). Extract each file's capture timestamp in parallel (`rayon`) by reading **only** EXIF headers (`DateTimeOriginal`, without decoding pixel data), falling back to the file's `mtime` when EXIF `DateTimeOriginal` is absent or unparseable.
- **REQ-2 (Deterministic Chronological Sorting & Dynamic Padding)**: Sort discovered images by `(capture_timestamp ASC, original_filename ASC)`. Compute `padding = total_files.to_string().len()`. Target filenames are 1-indexed (`1..=total_files`) formatted as `<prefix>_<index:0padding>.<lowercase_ext>` (e.g., `hero_001.jpg` for 100 files, `hero_000001.jpg` for 140,000 files).
- **REQ-3 (Copy-to-Output Mode)**: In `SequenceMode::CopyTo(output_dir)`, create `output_dir` recursively if missing and copy each sorted image to `<output_dir>/<target_filename>` using a bounded parallel I/O pool (up to 4 workers), leaving originals in `input_dir` untouched.
- **REQ-4 (Collision-Safe Two-Phase In-Place Mode with Phase-1 Rollback)**: In `SequenceMode::InPlace`, rename files directly inside `input_dir` in two phases:
  - Phase 1: Rename every source file to a collision-free temporary name `TMP_RENAME_<padded_idx>_<orig_filename>`.
  - Phase 2: Rename every temporary file to its final `<prefix>_<padded_idx>.<lowercase_ext>` name.
  - If `cancel_flag` triggers during Phase 1 (before Phase 2 begins), roll back all Phase-1 temporary renames back to their original filenames so `input_dir` remains clean.
- **REQ-5 (Progress Reporting & Cancellation)**: Accept a thread-safe `progress_cb(phase, completed, total)` and `cancel_flag: &AtomicBool`, returning `SequenceReport { total, processed, cancelled }`.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/sequence_builder.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SequenceMode {
    CopyTo(PathBuf),
    InPlace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SequencePhase {
    ScanningDates,
    Copying,
    TempRenaming,
    Finalizing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequenceReport {
    pub total: usize,
    pub processed: usize,
    pub cancelled: bool,
}

pub fn build_sequence<F>(
    input_dir: impl AsRef<Path>,
    mode: SequenceMode,
    prefix: &str,
    progress_cb: F,
    cancel_flag: &std::sync::atomic::AtomicBool,
) -> crate::error::Result<SequenceReport>
where
    F: Fn(SequencePhase, usize, usize) + Send + Sync;
```

### 2.3 Edge Cases & Error Handling

- **Invalid prefix**: If `prefix.trim()` is empty or contains `/`, `\`, or `\0`, return `Err(AppError::InvalidInput(...))`.
- **Invalid directories**: If `input_dir` does not exist or is not a directory, return `Err(AppError::InvalidInput(...))`. If `SequenceMode::CopyTo(output_dir)` resolves to the same directory as `input_dir`, return `Err(AppError::InvalidInput(...))` (callers must use `SequenceMode::InPlace`).
- **Empty directory**: When `input_dir` has 0 supported images, return `Ok(SequenceReport { total: 0, processed: 0, cancelled: false })`.
- **Same-second timestamps**: Files with identical EXIF timestamps MUST be ordered deterministically by `original_filename ASC`.
- **Name collisions in `InPlace` mode**: Re-running `InPlace` with the same `prefix` when file order changes (e.g., `seq_1.jpg` must become `seq_2.jpg` and `seq_2.jpg` must become `seq_1.jpg`) MUST succeed without overwriting or losing any file.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT decode image pixel buffers when extracting EXIF timestamps.
- Do NOT require `herolapse_studio_cache.db` to exist in `input_dir`.
- Do NOT modify image contents or EXIF metadata during copy or rename.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1, REQ-2, REQ-3): Given an `input_dir` containing 10 images whose filenames are out of chronological order relative to their EXIF `DateTimeOriginal` (including 2 images without EXIF using `mtime` fallback and 1 unsupported `.txt` file), when `build_sequence` runs in `CopyTo(output_dir)` with prefix `"hero"`, then `total == 10`, `processed == 10`, `cancelled == false`, `output_dir` contains `hero_01.<ext>` through `hero_10.<ext>` in strict chronological order (2-digit padding), and all original files in `input_dir` remain untouched.
- **AC-2** (covers REQ-2): Given 2 images with identical EXIF `DateTimeOriginal` named `b.jpg` and `a.jpg`, when `build_sequence` runs, then `a.jpg` is assigned index `1` and `b.jpg` is assigned index `2`.
- **AC-3** (covers REQ-4): Given an `input_dir` with `seq_1.jpg` (newer EXIF date) and `seq_2.jpg` (older EXIF date), when `build_sequence` runs in `SequenceMode::InPlace` with prefix `"seq"`, then `seq_1.jpg` and `seq_2.jpg` swap positions cleanly with zero data loss and no leftover `TMP_RENAME_*` files.
- **AC-4** (covers REQ-4, REQ-5, negative/edge case): Given `cancel_flag` pre-set to `true`, when `build_sequence` runs, then it returns `cancelled == true` and leaves `input_dir` and `output_dir` unmodified (no `TMP_RENAME_*` files left behind).
- **AC-5** (covers Edge Cases, negative/edge case): Given an empty prefix `""`, a prefix containing `/` (`"bad/prefix"`), a non-existent `input_dir`, or `CopyTo(input_dir)` targeting the same directory, when `build_sequence` is called, then it returns `Err(AppError::InvalidInput(_))`.

## 5. Verification & Test Strategy

- **Test Levels**: Integration tests in `tests/` using temporary directories (`tempfile`) and synthetic JPEGs/PNGs with controlled EXIF `DateTimeOriginal` values and file mtimes.
- **Target Test Files**: `tests/sequence_builder.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`) and synthetic EXIF JPEG helpers.
- **Test Runner Command**: `cargo test`
