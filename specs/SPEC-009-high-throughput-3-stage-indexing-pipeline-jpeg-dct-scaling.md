---
id: SPEC-009
title: "High-Throughput 3-Stage Indexing Pipeline & JPEG DCT Scaling"
status: completed
depends_on:
  - SPEC-002
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/indexer_pipeline_dct.rs
---



# SPEC-009: High-Throughput 3-Stage Indexing Pipeline & JPEG DCT Scaling

## 1. Context & Motivation (Why)

Real-world testing on 7,866+ camera photos showed initial indexing running at ~10 photos/sec even in `--release` builds, and production datasets routinely exceed 140,000+ photos stored on a NAS (terabytes of data). Profiling reveals the bottleneck is **not** SQLite, but rather: (1) decoding full 12–24MP JPEGs into ~72 MB RGB + 24 MB grayscale buffers just to compute a 500px sharpness score and 300px thumbnail, (2) opening and reading every file twice (once for pixel decode, once for EXIF), and (3) unbounded concurrent disk reads from all CPU cores simultaneously thrashing NAS/HDD I/O. This specification introduces a 3-stage bounded pipeline (I/O intake → CPU decode → SQLite WAL writer) with pure-Rust JPEG DCT downscaled decoding and live throughput/ETA reporting.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Single-Read In-Memory Processing)**: Read each uncached file from disk **at most once** into an in-memory `Vec<u8>`. Extract EXIF metadata (`DateTimeOriginal`, `ISO`, `FNumber`, `ExposureTime`) and decode pixels directly from the same `&[u8]` slice — never opening the file a second time.
- **REQ-2 (Pure-Rust JPEG DCT Downscaled Decoding)**: For JPEG buffers (magic bytes `0xFF 0xD8`), decode using `jpeg-decoder::Decoder::scale(500, 500)` (pure-Rust 1/2, 1/4, 1/8 IDCT scaling) so high-resolution camera JPEGs (e.g., `6000x4000`) decode straight to `~500–750px` without allocating full-sensor pixel buffers. Fall back cleanly to `image::load_from_memory` for non-JPEG formats (`.png`, `.tiff`, `.bmp`) or any JPEG variant where scaled decoding is unsupported.
- **REQ-3 (Small-Buffer Sharpness & Thread-Local Resizer)**:
  - Compute Laplacian variance sharpness directly on the downscaled image (`<= 500px` max dimension), avoiding any full-resolution grayscale allocation.
  - Reuse a `thread_local!` `fast_image_resize::Resizer` per worker thread to generate the `300px`-tall RGB JPEG thumbnail (quality `75`).
- **REQ-4 (3-Stage Bounded Pipeline for NAS & SSD Workloads)**:
  - Define `ScanOptions { io_workers: usize, io_queue_bound: usize, db_batch_size: usize }` with defaults tuned for NAS/HDD + SSD (`io_workers: 4`, `io_queue_bound: 64`, `db_batch_size: 500`).
  - Expose `PhotoIndexer::scan_directory_with_options(options, progress_cb, cancel_flag)` while preserving `PhotoIndexer::scan_directory(...)` delegating to `ScanOptions::default()`.
  - **Stage 1 (I/O Intake Pool)**: Bounded `io_workers` threads read uncached files into `(filename, bytes, mtime_fallback)` and push into a bounded channel (`io_queue_bound`) providing backpressure.
  - **Stage 2 (CPU Decode Pool)**: Parallel worker threads consume in-memory buffers, run single-pass EXIF + DCT-scaled decode + sharpness + thumbnail, and push `PhotoRecord` to a bounded writer channel (`256`).
  - **Stage 3 (SQLite WAL Writer)**: Single dedicated writer thread configured with `PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA cache_size = -64000; PRAGMA temp_store = MEMORY;`, committing batches up to `db_batch_size` rows per `BEGIN IMMEDIATE` transaction.
  - Cancellation (`AtomicBool`) stops all 3 stages promptly and flushes any completed batch.
- **REQ-5 (Live Throughput & ETA Formatting)**: Provide `format_scan_throughput(newly_done: usize, total_remaining: usize, elapsed_secs: f64) -> String` in `src/core/indexer.rs` (e.g., `"142/s · ETA 47s"` or `"142/s · ETA 11m 20s"`) and display it in the Hero Select progress status during scanning.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/indexer.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanOptions {
    pub io_workers: usize,      // default 4 (must be >= 1)
    pub io_queue_bound: usize,  // default 64 (must be >= 1)
    pub db_batch_size: usize,   // default 500 (must be >= 1)
}

impl Default for ScanOptions { /* ... */ }

impl PhotoIndexer {
    pub fn scan_directory_with_options<F>(
        &self,
        options: &ScanOptions,
        progress_cb: F,
        cancel_flag: &std::sync::atomic::AtomicBool,
    ) -> crate::error::Result<ScanReport>
    where
        F: Fn(usize, usize) + Send + Sync;
}

pub fn decode_downscaled_rgb(bytes: &[u8]) -> crate::error::Result<(u32, u32, Vec<u8>)>;
pub fn format_scan_throughput(newly_done: usize, remaining: usize, elapsed_secs: f64) -> String;
```

### 2.3 Edge Cases & Error Handling

- **Invalid `ScanOptions`**: If `io_workers == 0`, `io_queue_bound == 0`, or `db_batch_size == 0`, `scan_directory_with_options` MUST return `Err(AppError::InvalidInput(...))`.
- **Corrupted or unreadable file in Stage 1/2**: If reading or decoding a file fails, it MUST NOT panic or stall the pipeline; it records `sharpness_score = 0.0` and empty `thumbnail` (`vec![]`), matching `SPEC-002`.
- **Small JPEGs (`< 500px`)**: `decode_downscaled_rgb` on a small JPEG (e.g., `120x90`) MUST decode cleanly without upscaling or failing.
- **Zero elapsed time or zero progress**: `format_scan_throughput` with `elapsed_secs <= 0.0` or `newly_done == 0` MUST return an empty string (no `NaN` or division by zero).

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT introduce C/C++ build dependencies (`libjpeg-turbo`, `opencv`); keep decoding 100% pure Rust so Linux & Windows GitHub Actions builds remain zero-friction.
- Do NOT break any existing `SPEC-002` public signatures or SQLite schema columns.
- Do NOT alter existing frozen test files.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-2): Given a large `3200x2400` JPEG buffer, when `decode_downscaled_rgb(&bytes)` runs, then it succeeds and returns dimensions substantially smaller than `3200x2400` (width `<= 1600` and height `<= 1200` via DCT scaling) while preserving the `4:3` aspect ratio; given a `120x90` small JPEG and a `320x240` PNG, both decode cleanly to valid RGB buffers (`len == w * h * 3`).
- **AC-2** (covers REQ-1, REQ-3, REQ-4): Given a directory with 60 synthetic JPEGs (including EXIF metadata) and custom `ScanOptions { io_workers: 2, io_queue_bound: 8, db_batch_size: 25 }`, when `scan_directory_with_options` runs, then all 60 photos are indexed with valid EXIF, `ev100`, sharpness, and `300px`-tall JPEG thumbnails (`newly_indexed == 60, cancelled == false`).
- **AC-3** (covers REQ-4, negative/edge case): Given `ScanOptions` with `io_workers == 0`, `io_queue_bound == 0`, or `db_batch_size == 0`, when `scan_directory_with_options` is called, then it returns `Err(AppError::InvalidInput(_))`.
- **AC-4** (covers REQ-4, negative/edge case): Given `cancel_flag` pre-set to `true`, when `scan_directory_with_options` runs on a populated directory, then it returns `Ok(ScanReport { cancelled: true, newly_indexed: 0, .. })` promptly without hanging.
- **AC-5** (covers REQ-5, Edge Cases): Given `format_scan_throughput(200, 1000, 2.0)`, then it returns a string containing `"100/s"` and `"10s"`; given `format_scan_throughput(100, 6000, 1.0)`, it formats minutes (`"1m"`); given `elapsed_secs = 0.0` or `newly_done = 0`, it returns `""` without `NaN`.

## 5. Verification & Test Strategy

- **Test Levels**: Unit and integration tests in `tests/` testing DCT downscaled decoding on large `3200x2400` synthetic JPEGs, small JPEGs, PNG fallback, 3-stage pipeline with custom `ScanOptions`, validation/cancellation edge cases, and throughput/ETA formatting.
- **Target Test Files**: `tests/indexer_pipeline_dct.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`) and programmatic JPEG/PNG generators.
- **Test Runner Command**: `cargo test`
