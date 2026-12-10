---
id: SPEC-002
title: "Photo Indexing, EXIF Extraction & SQLite Cache"
status: completed
depends_on:
  - SPEC-001
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/indexer_exif_ev.rs
  - tests/indexer_scan_cache.rs
  - tests/indexer_sharpness_thumb.rs
---



# SPEC-002: Photo Indexing, EXIF Extraction & SQLite Cache

## 1. Context & Motivation (Why)

Real-world long-term timelapse projects routinely contain **100,000 to 500,000+ high-resolution photos** (e.g., 140K+ frames from 2 years of 5-minute interval captures). Re-reading EXIF metadata, recomputing sharpness metrics, and regenerating preview thumbnails on every filter change would make the application unusable, and naive in-memory buffering of 140K+ tasks/thumbnails would exhaust RAM. This specification defines a high-throughput, bounded-memory indexing and caching engine (`herolapse_studio_cache.db`) that extracts EXIF exposure data, computes EV100 and Laplacian sharpness scores, generates JPEG thumbnails, and streams them into a WAL-mode SQLite cache with incremental, parallel, cancellable scanning.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Supported Image Discovery)**: Discover image files in the top level (non-recursive) of a `source_dir` matching extensions `.jpg`, `.jpeg`, `.png`, `.tiff`, and `.bmp` (case-insensitive). Ignore subdirectories and unsupported file types.
- **REQ-2 (SQLite Cache Schema, WAL Mode & Migration)**: Initialize `<source_dir>/herolapse_studio_cache.db` (using bundled SQLite via `rusqlite`) with `PRAGMA journal_mode = WAL;` and `PRAGMA synchronous = NORMAL;` for high-throughput concurrent workloads. Create table `photos(filename TEXT PRIMARY KEY, date_taken TEXT, iso INTEGER, aperture REAL, shutter REAL, ev100 REAL, sharpness_score REAL, thumbnail BLOB)` and indexes `idx_date`, `idx_ev`, and `idx_sharpness`. If an existing `photos` table lacks the `thumbnail` column, execute `ALTER TABLE photos ADD COLUMN thumbnail BLOB`.
- **REQ-3 (EXIF Extraction & Date Fallback)**: Extract `DateTimeOriginal`, `ISOSpeedRatings` (`PhotographicSensitivity`), `FNumber`, and `ExposureTime` from image EXIF metadata:
  - Parse `DateTimeOriginal` (`YYYY:MM:DD HH:MM:SS`) and store normalized as `YYYY-MM-DD HH:MM:SS`.
  - If EXIF `DateTimeOriginal` is absent or unparseable, fall back to the file's modification timestamp (`mtime`) formatted as `YYYY-MM-DD HH:MM:SS`.
- **REQ-4 (EV100 Calculation)**: When `aperture > 0.0`, `shutter > 0.0`, and `iso > 0`, compute `ev100 = log2(aperture^2 / shutter) - log2(iso / 100.0)` rounded to 2 decimal places (`(ev * 100.0).round() / 100.0`). Otherwise store `None`.
- **REQ-5 (Sharpness Score — Laplacian Variance)**: Compute a sharpness score by converting the image to 8-bit grayscale, downscaling while preserving aspect ratio using `scale = min(500.0 / w, 500.0 / h)` (clamped to minimum dimensions `1x1`), applying the 3x3 discrete Laplacian kernel `[[0, 1, 0], [1, -4, 1], [0, 1, 0]]` in `f64` with border replication, and returning the population variance of the resulting pixel values.
- **REQ-6 (Thumbnail Generation)**: Resize the color image to a fixed height of `300px` with proportional width `max(1, (w_orig as f64 * (300.0 / h_orig as f64)) as u32)` and encode as RGB JPEG at quality `75` into a `Vec<u8>`.
- **REQ-7 (Bounded-Memory Streaming Parallel Scan with Progress & Cancellation)**:
  - Query `photos` for filenames that already have `thumbnail IS NOT NULL AND length(thumbnail) > 0` and skip re-processing them.
  - Process uncached files in parallel using a worker pool (`rayon`) connected to a single dedicated SQLite writer via a **bounded channel** (capacity ≤ 512) so peak in-flight memory stays `O(batch_size + worker_count)` rather than `O(total_files)` even at 140K+ photos.
  - The writer commits rows in batches of up to 200 rows per explicit SQLite transaction (`BEGIN IMMEDIATE` / `COMMIT`) using a prepared `INSERT OR REPLACE` statement.
  - Invoke `progress_cb(completed_total, total_files)` periodically (at least every 10 newly indexed files and on completion).
  - Check `cancel_flag: &AtomicBool` before processing each file; when `true`, stop processing remaining files, flush any already-processed batch to SQLite, and return `ScanReport` with `cancelled: true`.
- **REQ-8 (High-Throughput Decoding & Resizing)**: Decode each image at most once per file to produce both the sharpness score and the 300px thumbnail (never reading/decoding the image twice), using fast resizing (`fast_image_resize` or equivalent) and JPEG DCT downscaling when input dimensions exceed `1000px` on both axes while preserving the exact `<= 500px` sharpness and `300px`-tall thumbnail contracts.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/indexer.rs
pub const CACHE_DB_NAME: &str = "herolapse_studio_cache.db";
pub const SUPPORTED_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "tiff", "bmp"];

#[derive(Debug, Clone, PartialEq)]
pub struct PhotoRecord {
    pub filename: String,
    pub date_taken: String,          // "YYYY-MM-DD HH:MM:SS"
    pub iso: Option<i64>,
    pub aperture: Option<f64>,
    pub shutter: Option<f64>,
    pub ev100: Option<f64>,
    pub sharpness_score: f64,
    pub thumbnail: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanReport {
    pub total_files: usize,
    pub newly_indexed: usize,
    pub skipped_cached: usize,
    pub cancelled: bool,
}

pub struct PhotoIndexer { /* source_dir: PathBuf, db_path: PathBuf */ }

impl PhotoIndexer {
    pub fn new(source_dir: impl AsRef<Path>) -> crate::error::Result<Self>;
    pub fn db_path(&self) -> &Path;
    pub fn source_dir(&self) -> &Path;
    pub fn total_count(&self) -> crate::error::Result<usize>;
    pub fn scan_directory<F>(
        &self,
        progress_cb: F,
        cancel_flag: &std::sync::atomic::AtomicBool,
    ) -> crate::error::Result<ScanReport>
    where
        F: Fn(usize, usize) + Send + Sync;
}

pub fn compute_ev100(aperture: f64, shutter: f64, iso: i64) -> Option<f64>;
pub fn compute_sharpness_and_thumbnail(path: &Path) -> crate::error::Result<(f64, Vec<u8>)>;
```

### 2.3 Edge Cases & Error Handling

- **Non-existent `source_dir`**: `PhotoIndexer::new` MUST return `Err(AppError::InvalidInput(...))` if `source_dir` does not exist or is not a directory.
- **Corrupted or unreadable image file**: During `scan_directory`, a corrupted image MUST NOT abort the entire scan; it is recorded with `sharpness_score = 0.0`, empty `thumbnail` (`vec![]`), and `mtime`-based `date_taken` (so subsequent scans can retry it since `length(thumbnail) == 0`).
- **Invalid EXIF exposure values**: If `aperture <= 0.0`, `shutter <= 0.0`, or `iso <= 0`, `compute_ev100` MUST return `None` rather than `NaN` or `±inf`.
- **Empty directory**: Scanning a directory with 0 supported images MUST succeed, invoke `progress_cb(0, 0)`, and return `ScanReport { total_files: 0, newly_indexed: 0, skipped_cached: 0, cancelled: false }`.
- **Uniform/flat image**: `compute_sharpness_and_thumbnail` on a solid-color image MUST return `sharpness_score == 0.0` and a valid non-empty JPEG thumbnail of height `300px`.
- **Large batch boundary**: Scanning > 200 images (e.g., 250 synthetic images) MUST commit multiple transactions cleanly with all rows persisted and accurate progress callbacks.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT implement SQL filtering queries, dataset statistics, pagination, or file copying in this spec (those belong to `SPEC-003`).
- Do NOT recurse into subdirectories of `source_dir`.
- Do NOT buffer all `PhotoRecord` thumbnails in a single `Vec` in memory during scanning.
- Do NOT link against system SQLite or OpenCV; use pure Rust image processing and bundled SQLite (`rusqlite` with `bundled`).

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1, REQ-2): Given a directory containing `.jpg`, `.PNG`, `.bmp` files, a `.txt` file, and a subdirectory with images, when `PhotoIndexer::new` and `scan_directory` run, then `herolapse_studio_cache.db` is created in `WAL` journal mode (`PRAGMA journal_mode` == `"wal"`) with the `photos` table and indexes, and only the 3 top-level supported images are indexed (`total_files == 3`).
- **AC-2** (covers REQ-2): Given a pre-existing `herolapse_studio_cache.db` whose `photos` table was created without the `thumbnail` column, when `PhotoIndexer::new` initializes, then the `thumbnail` column is added via migration without losing existing rows.
- **AC-3** (covers REQ-3, REQ-4): Given a JPEG with EXIF `DateTimeOriginal = "2025:06:15 14:30:00"`, `ISO = 100`, `FNumber = 8.0`, `ExposureTime = 1/250`, when indexed, then `date_taken == "2025-06-15 14:30:00"`, `iso == Some(100)`, `aperture == Some(8.0)`, `shutter` is within `1e-6` of `0.004`, and `ev100 == Some(13.97)`.
- **AC-4** (covers REQ-3, REQ-4, negative/edge case): Given a PNG image without EXIF metadata and `compute_ev100(0.0, 0.004, 100)` / `compute_ev100(2.8, 0.0, 100)` / `compute_ev100(2.8, 0.01, 0)`, when processed, then `date_taken` falls back to a valid `YYYY-MM-DD HH:MM:SS` string from file `mtime` and `compute_ev100` returns `None` for all invalid exposure inputs.
- **AC-5** (covers REQ-5, REQ-6, REQ-8): Given a solid-color image (`800x600`), a high-contrast checkerboard image (`800x600`), and a large JPEG (`2400x1600`), when `compute_sharpness_and_thumbnail` runs on each, then the solid image has `sharpness_score == 0.0`, the checkerboard has `sharpness_score > 100.0`, and the thumbnails decode as valid JPEGs of sizes `400x300` and `450x300` respectively.
- **AC-6** (covers REQ-7): Given a directory with 250 images (spanning multiple 200-row batches), when `scan_directory` runs, then all 250 rows are persisted (`newly_indexed == 250`); when run a second time with no new files, `skipped_cached == 250` and `newly_indexed == 0`; when 1 new image is added and scanned again, `newly_indexed == 1`.
- **AC-7** (covers REQ-7, negative/edge case): Given a `cancel_flag` pre-set to `true` before calling `scan_directory` on a directory with uncached images, when `scan_directory` runs, then it returns `ScanReport` with `cancelled == true` and `newly_indexed == 0`.
- **AC-8** (covers Edge Cases, negative/edge case): Given a non-existent directory path, when `PhotoIndexer::new` is called, then it returns `Err(AppError::InvalidInput(_))`; and given a directory containing a corrupted `.jpg` (invalid bytes) alongside a valid `.png`, `scan_directory` succeeds, indexes both without panicking, and stores `sharpness_score == 0.0` and empty `thumbnail` for the corrupted file.

## 5. Verification & Test Strategy

- **Test Levels**: Unit and integration tests in `tests/` using temporary directories (`tempfile`) and programmatically generated synthetic PNG/JPEG images (including minimal valid EXIF APP1 segments for EXIF tests).
- **Target Test Files**: `tests/indexer_exif_ev.rs`, `tests/indexer_sharpness_thumb.rs`, `tests/indexer_scan_cache.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`) and in-test synthetic image generators (no external binary files committed to git).
- **Test Runner Command**: `cargo test`
