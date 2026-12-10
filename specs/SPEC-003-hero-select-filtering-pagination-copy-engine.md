---
id: SPEC-003
title: "Hero Select Filtering, Pagination & Copy Engine"
status: completed
depends_on:
  - SPEC-002
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/hero_select_copy.rs
  - tests/hero_select_stats_filter.rs
---



# SPEC-003: Hero Select Filtering, Pagination & Copy Engine

## 1. Context & Motivation (Why)

Once a directory of up to 100K–500K photos is indexed into `herolapse_studio_cache.db` (`SPEC-002`), photographers need to inspect dataset statistics (exposure bounds, date span, recommended sharpness cutoff), interactively filter frames by date, time-of-day, days of the week, EV100 exposure, and sharpness, preview paginated thumbnail pages, and copy all matching originals to a destination folder. All queries must stay index-friendly and avoid loading thumbnail BLOBs when only counts or filenames are needed.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Dataset Statistics)**: Query `herolapse_studio_cache.db` to compute `DatasetStats`:
  - `ev_range`: `(MIN(ev100), MAX(ev100))` over rows where `ev100 IS NOT NULL` (or `None` if no rows have EV100).
  - `date_range`: `(substr(MIN(date_taken), 1, 10), substr(MAX(date_taken), 1, 10))` using `idx_date` (or `None` if table is empty).
  - `sharpness_mean` and `sharpness_recommended`: mean and 15th percentile (rounded to 2 decimal places) of `sharpness_score` over rows with `sharpness_score > 0`, computed using indexed SQL (`AVG` + `ORDER BY sharpness_score ASC LIMIT 1 OFFSET ...`) without loading all rows into memory. Return `(0.0, 0.0)` when no positive scores exist.
- **REQ-2 (Index-Friendly Parameterized Filtering)**: Support filtering by `FilterCriteria`:
  - Date range (`start_date`..=`end_date`) using an index-friendly range predicate `date_taken >= '<start_date> 00:00:00' AND date_taken <= '<end_date> 23:59:59'`.
  - Time-of-day range (`start_time`..=`end_time`, format `HH:MM`) matching `substr(date_taken, 12, 8) BETWEEN '<start_time>:00' AND '<end_time>:59'`.
  - Allowed days of week (`allowed_days`: `0 = Mon` through `6 = Sun`, mapped to SQLite `strftime('%w', date_taken)` where `0 = Sun, 1 = Mon .. 6 = Sat`).
  - Exposure range (`min_ev`..=`max_ev`) matching `ev100 BETWEEN ? AND ?`.
  - Optional blur exclusion: when `exclude_blur == true`, require `sharpness_score > ?` (parameterized).
- **REQ-3 (Count & Paginated Preview Retrieval)**:
  - `count_filtered(&criteria)` returns the exact total number of matching rows via `SELECT COUNT(*)`.
  - `query_page(&criteria, limit, offset)` returns at most `limit` `FilteredPhoto` records (`filename`, `date_taken`, `thumbnail`) ordered by `date_taken ASC, filename ASC`.
- **REQ-4 (BLOB-Free Filename Retrieval for Copy)**: Provide `query_filenames(&criteria)` returning `Vec<String>` ordered by `date_taken ASC, filename ASC`, selecting **only** the `filename` column (never reading `thumbnail` BLOBs from SQLite) so exporting 140K+ matched photos uses minimal memory.
- **REQ-5 (Cancellable Resume-Friendly File Copy)**: Provide `copy_files(filenames, dest_dir, progress_cb, cancel_flag)`:
  - Create `dest_dir` recursively if it does not exist.
  - Skip copying a file if `dest_dir/<filename>` already exists and has the exact same file size in bytes as `source_dir/<filename>` (resume support).
  - Copy remaining files in parallel using a bounded thread pool (up to 4 I/O workers), checking `cancel_flag` before each file.
  - Invoke `progress_cb(completed, total)` periodically and on completion, and return `CopyReport { total, copied, skipped, cancelled }`.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/hero_select.rs
#[derive(Debug, Clone, PartialEq)]
pub struct DatasetStats {
    pub ev_range: Option<(f64, f64)>,
    pub date_range: Option<(String, String)>, // ("YYYY-MM-DD", "YYYY-MM-DD")
    pub sharpness_mean: f64,
    pub sharpness_recommended: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FilterCriteria {
    pub start_date: String,         // "YYYY-MM-DD"
    pub end_date: String,           // "YYYY-MM-DD"
    pub start_time: String,         // "HH:MM"
    pub end_time: String,           // "HH:MM"
    pub allowed_days: Vec<u8>,      // 0=Mon .. 6=Sun
    pub min_ev: f64,
    pub max_ev: f64,
    pub exclude_blur: bool,
    pub sharpness_threshold: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FilteredPhoto {
    pub filename: String,
    pub date_taken: String,         // "YYYY-MM-DD HH:MM:SS"
    pub thumbnail: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyReport {
    pub total: usize,
    pub copied: usize,
    pub skipped: usize,
    pub cancelled: bool,
}

pub struct HeroSelectEngine { /* source_dir: PathBuf, db_path: PathBuf */ }

impl HeroSelectEngine {
    pub fn new(source_dir: impl AsRef<Path>) -> crate::error::Result<Self>;
    pub fn dataset_stats(&self) -> crate::error::Result<DatasetStats>;
    pub fn count_filtered(&self, criteria: &FilterCriteria) -> crate::error::Result<usize>;
    pub fn query_page(
        &self,
        criteria: &FilterCriteria,
        limit: usize,
        offset: usize,
    ) -> crate::error::Result<Vec<FilteredPhoto>>;
    pub fn query_filenames(&self, criteria: &FilterCriteria) -> crate::error::Result<Vec<String>>;
    pub fn copy_files<F>(
        &self,
        filenames: &[String],
        dest_dir: impl AsRef<Path>,
        progress_cb: F,
        cancel_flag: &std::sync::atomic::AtomicBool,
    ) -> crate::error::Result<CopyReport>
    where
        F: Fn(usize, usize) + Send + Sync;
}
```

### 2.3 Edge Cases & Error Handling

- **Empty `allowed_days`**: If `criteria.allowed_days` is empty, `count_filtered` MUST return `Ok(0)` and `query_page`/`query_filenames` MUST return `Ok(vec![])` without issuing an invalid SQL `IN ()` clause.
- **Invalid date/time format or day value**: If `start_date`/`end_date` is not a valid `YYYY-MM-DD`, `start_time`/`end_time` is not a valid `HH:MM` (`00:00`..=`23:59`), or any entry in `allowed_days` is `> 6`, return `Err(AppError::InvalidInput(...))`.
- **Empty database**: `dataset_stats()` on an empty `photos` table MUST return `ev_range: None`, `date_range: None`, `sharpness_mean: 0.0`, `sharpness_recommended: 0.0`.
- **Cancellation during copy**: When `cancel_flag` is set to `true`, stop copying further files and return `CopyReport` with `cancelled: true` and accurate `copied`/`skipped` counts.
- **Missing source file during copy**: If a filename in `filenames` does not exist in `source_dir`, return `Err(AppError::Io(_))`.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT modify `PhotoIndexer` (`SPEC-002`) scanning logic or SQLite table schema.
- Do NOT render GUI widgets or thumbnails (`SPEC-007`).
- Do NOT load `thumbnail` BLOBs inside `count_filtered`, `dataset_stats`, or `query_filenames`.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1): Given a populated cache with known `ev100`, `date_taken`, and `sharpness_score` values across 20 photos, when `dataset_stats()` is called, then `ev_range`, `date_range`, `sharpness_mean`, and `sharpness_recommended` (15th percentile) match expected values within `0.01`, and an empty DB returns `None`/`0.0`.
- **AC-2** (covers REQ-2, REQ-3): Given indexed photos spanning multiple dates, hours, weekdays, EV100 values, and sharpness scores, when `count_filtered` and `query_page` are called with combined criteria, then only photos matching ALL criteria (date, time, weekday, EV100, and sharpness when `exclude_blur == true`) are returned in chronological order (`date_taken ASC`).
- **AC-3** (covers REQ-3): Given 12 matching photos, when `query_page` is called with `limit = 5, offset = 0`, `offset = 5`, and `offset = 10`, then it returns 5, 5, and 2 distinct photos respectively in strict chronological order, and `count_filtered` returns `12`.
- **AC-4** (covers REQ-4): Given matching photos, when `query_filenames` is called, then it returns the exact same ordered list of filenames as iterating all pages of `query_page`.
- **AC-5** (covers REQ-5): Given 5 source files and an empty destination directory, when `copy_files` runs, then all 5 files are copied (`copied == 5, skipped == 0, cancelled == false`); when run a second time with the same destination, all 5 are skipped (`copied == 0, skipped == 5`).
- **AC-6** (covers REQ-5, negative/edge case): Given `cancel_flag` pre-set to `true`, when `copy_files` is called, then `cancelled == true` and `copied == 0`.
- **AC-7** (covers Edge Cases, negative/edge case): Given `allowed_days = vec![]`, `count_filtered` returns `Ok(0)` and `query_page` returns `Ok(vec![])`; given malformed `start_time = "25:99"` or `start_date = "not-a-date"` or `allowed_days = vec![7]`, `count_filtered` returns `Err(AppError::InvalidInput(_))`.

## 5. Verification & Test Strategy

- **Test Levels**: Integration tests in `tests/` seeding SQLite cache databases (via `PhotoIndexer` + direct SQL fixtures for deterministic metadata) and temporary directories (`tempfile`).
- **Target Test Files**: `tests/hero_select_stats_filter.rs`, `tests/hero_select_copy.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`) and seeded `herolapse_studio_cache.db` test fixtures.
- **Test Runner Command**: `cargo test`
