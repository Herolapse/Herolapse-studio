---
id: SPEC-010
title: "Fast NAS Mode & SQLite Cache Pruning"
status: completed
depends_on:
  - SPEC-009
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/indexer_fast_nas_prune.rs
---



# SPEC-010: Fast NAS Mode & SQLite Cache Pruning

## 1. Context & Motivation (Why)

On a 1 Gbps NAS holding 140,000+ high-resolution photos (~1.1 TB), reading full 8 MB JPEGs over the network is bounded by network bandwidth (~2.5 hours) even with fast DCT decoding. Most cameras embed a preview JPEG thumbnail inside the first 64 KB EXIF `APP1` header, allowing Herolapse Studio to extract EXIF metadata, sharpness, and preview thumbnail by reading only 64 KB per file (~9 GB total instead of 1.1 TB) when **Fast NAS Mode** is enabled. Additionally, when photos are deleted or moved out of a source directory between scans, stale rows currently remain in `herolapse_studio_cache.db`, causing phantom filter matches and copy errors.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Embedded EXIF Thumbnail Extraction)**: Provide `extract_embedded_exif_thumbnail(header_bytes: &[u8]) -> Option<Vec<u8>>` that parses the JPEG `APP1` (`Exif\0\0`) segment in `header_bytes`, reads `IFD1` tags `JPEGInterchangeFormat` (`0x0201`) and `JPEGInterchangeFormatLength` (`0x0202`) via `kamadak-exif` (`In::THUMBNAIL`), and returns the embedded JPEG thumbnail bytes (validated to start with `0xFF 0xD8` and be within bounds). Return `None` if absent or malformed.
- **REQ-2 (Fast NAS Partial-Read Mode with Automatic Fallback)**:
  - Add `fast_nas_mode: bool` (default `false`) to `PhotoIndexer` configurable via `pub fn set_fast_nas_mode(&mut self, enabled: bool)` and `pub fn with_fast_nas_mode(mut self, enabled: bool) -> Self`.
  - When `fast_nas_mode == true`, Stage 1 I/O intake reads **only the first 65,536 bytes (64 KB)** of each JPEG file (`File::take(65_536)`):
    - If `extract_embedded_exif_thumbnail` returns a valid thumbnail JPEG, extract EXIF from the 64 KB header, decode the embedded thumbnail to compute Laplacian sharpness, and resize/encode it to the `300px`-tall preview thumbnail — **never reading the remainder of the file**.
    - If the file is not a JPEG or has no valid embedded EXIF thumbnail in the first 64 KB, fall back seamlessly to reading the full file and running `SPEC-009` DCT-scaled decoding.
- **REQ-3 (Automatic SQLite Cache Pruning)**:
  - Provide `PhotoIndexer::prune_missing_files(&self) -> Result<usize>` that compares filenames stored in `photos` against top-level supported images currently present in `source_dir`, deletes all rows whose files no longer exist on disk inside a single SQLite transaction, and returns the number of pruned rows.
  - Invoke `prune_missing_files()` automatically at the start of `scan_directory_with_options` so `herolapse_studio_cache.db` stays synchronized with disk.
- **REQ-4 (Hero Select UI Toggle for Fast NAS Mode)**: Add a `"Fast NAS Mode (64 KB header)"` / `"Modalita NAS Veloce (header 64 KB)"` toggle switch in the Hero Select Directories card (default OFF) that enables `fast_nas_mode` for subsequent scans, localized in both English and Italian.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/indexer.rs
pub const FAST_NAS_HEADER_BYTES: usize = 65_536;

pub fn extract_embedded_exif_thumbnail(header_bytes: &[u8]) -> Option<Vec<u8>>;

impl PhotoIndexer {
    pub fn with_fast_nas_mode(self, enabled: bool) -> Self;
    pub fn set_fast_nas_mode(&mut self, enabled: bool);
    pub fn fast_nas_mode(&self) -> bool;
    pub fn prune_missing_files(&self) -> crate::error::Result<usize>;
}
```

### 2.3 Edge Cases & Error Handling

- **Truncated / out-of-bounds IFD1 offset**: If `JPEGInterchangeFormat + JPEGInterchangeFormatLength` exceeds the APP1 segment or `header_bytes.len()`, `extract_embedded_exif_thumbnail` MUST return `None` without panicking, triggering clean fallback to full-file DCT decode.
- **Non-JPEG or no-EXIF files in Fast NAS Mode**: PNG/BMP/TIFF files or JPEGs lacking an embedded thumbnail MUST fall back automatically to full-file decoding and still index completely (zero failures).
- **Empty directory pruning**: If all photos are removed from `source_dir` and a scan runs, `prune_missing_files` MUST delete all stale rows and leave `total_count() == 0`.
- **Backward compatibility**: `ScanOptions` and `ScanReport` public fields MUST remain unchanged so all `SPEC-002` and `SPEC-009` tests continue to pass unmodified.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT enable Fast NAS Mode by default (keep Full DCT Mode as default for best sharpness accuracy and thumbnail crispness on local drives).
- Do NOT alter `ScanOptions` or `ScanReport` struct fields in a breaking way.
- Do NOT alter any existing frozen test files.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1): Given a synthetic JPEG containing an EXIF `APP1` segment with a valid `IFD1` embedded JPEG thumbnail (`160x120`), when `extract_embedded_exif_thumbnail(&bytes)` is called, then it returns `Some(thumb_bytes)` that decodes as a valid `160x120` JPEG; given a JPEG without `IFD1` or a truncated header buffer, it returns `None`.
- **AC-2** (covers REQ-2): Given a synthetic JPEG whose first 64 KB contains valid EXIF (`DateTimeOriginal`, `ISO`, `FNumber`, `ExposureTime`) and an embedded `160x120` `IFD1` thumbnail, followed by **corrupted/garbage bytes after byte 65,536** (proving the full file body is never decoded!), when `PhotoIndexer::new(dir)?.with_fast_nas_mode(true)` scans the directory, then it succeeds with `newly_indexed == 1`, extracts the exact `date_taken` and `ev100`, and stores a valid `300px`-tall JPEG thumbnail.
- **AC-3** (covers REQ-2, Edge Cases): Given a directory containing a JPEG *without* an embedded EXIF thumbnail and a PNG file, when scanned with `fast_nas_mode == true`, then both fall back automatically and index cleanly with non-empty `300px`-tall thumbnails.
- **AC-4** (covers REQ-3): Given a directory with 5 indexed photos, when 2 files are deleted from disk and `scan_directory` (or `prune_missing_files`) runs, then those 2 stale rows are removed from SQLite (`total_count() == 3`, `prune_missing_files()` returns `0` on a subsequent call).
- **AC-5** (covers REQ-4): Given `HerolapseApp::new_headless()`, when rendered in `Language::En` and `Language::It`, the Fast NAS Mode toggle is OFF by default, can be toggled via state/UI, and renders cleanly without panics.

## 5. Verification & Test Strategy

- **Test Levels**: Unit and integration tests in `tests/` using synthetic JPEGs with `IFD1` embedded thumbnails (including a >64 KB file with poisoned tail bytes to prove partial-read behavior), fallback PNG/JPEG fixtures, and deletion/pruning scenarios.
- **Target Test Files**: `tests/indexer_fast_nas_prune.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`) and programmatic EXIF `IFD0` + `IFD1` JPEG generator.
- **Test Runner Command**: `cargo test`
