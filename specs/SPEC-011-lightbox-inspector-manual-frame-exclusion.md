---
id: SPEC-011
title: "Lightbox Inspector & Manual Frame Exclusion"
status: completed
depends_on:
  - SPEC-003
  - SPEC-008
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/hero_select_lightbox_exclude.rs
---



# SPEC-011: Lightbox Inspector & Manual Frame Exclusion

## 1. Context & Motivation (Why)

Global exposure and sharpness thresholds remove 95%+ of bad frames, but long-term timelapses inevitably contain individual ruined photos (a bird crossing the lens, a parked truck, a single raindrop) that pass numeric filters. Currently photographers have no way to inspect a photo at large resolution or exclude individual outliers without manually hunting for files in their file manager. This specification adds a persistent `excluded` flag in `herolapse_studio_cache.db` and an interactive Lightbox Inspector modal in Hero Select with full EXIF HUD, keyboard navigation, and one-click frame exclusion.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (SQLite `excluded` Column Migration)**: Idempotently add column `excluded INTEGER NOT NULL DEFAULT 0` (and index `idx_excluded` on `photos(excluded)`) when initializing `PhotoIndexer` or `HeroSelectEngine` on both new and pre-existing `herolapse_studio_cache.db` files, preserving all existing rows with `excluded = 0`.
- **REQ-2 (Exclusion & Metadata Engine API)**: Extend `HeroSelectEngine` with:
  - `set_photo_excluded(&self, filename: &str, excluded: bool) -> Result<bool>`: updates `excluded` (`1` or `0`) for `filename`, returning `Ok(true)` if a row was updated or `Ok(false)` if `filename` does not exist.
  - `is_photo_excluded(&self, filename: &str) -> Result<bool>`: returns whether `filename` is currently excluded (`false` if missing).
  - `excluded_count(&self) -> Result<usize>`: returns total count of rows where `excluded = 1`.
  - `reset_all_exclusions(&self) -> Result<usize>`: sets `excluded = 0` for all excluded rows and returns the count restored.
  - `get_photo_metadata(&self, filename: &str) -> Result<Option<PhotoMetadata>>`: returns full EXIF & quality metrics (`filename`, `date_taken`, `iso`, `aperture`, `shutter`, `ev100`, `sharpness_score`, `excluded`) for the Lightbox HUD.
- **REQ-3 (Automatic Exclusion in Hero Select Queries)**: `count_filtered`, `query_page`, and `query_filenames` MUST automatically exclude rows where `COALESCE(excluded, 0) != 0` without changing the `FilterCriteria` struct fields.
- **REQ-4 (Interactive Lightbox Modal in Hero Select UI)**:
  - Clicking any thumbnail card opens a centered dark backdrop Lightbox overlay displaying a high-resolution preview (decoded up to `1600x1080`, single cached texture dropped on close) of the selected photo.
  - Display an EXIF HUD strip showing filename, `date_taken`, `ISO`, aperture (`f/...`), shutter, `EV100`, and `sharpness_score`.
  - Support `< Prev` / `Next >` buttons and `ArrowLeft` / `ArrowRight` keyboard shortcuts to step through the current page, `Escape` / Close button to dismiss, and an `"Exclude Frame"` button (and `Delete` / `X` shortcut) that persists `excluded = 1` in SQLite and updates the filtered gallery.
  - When `excluded_count > 0`, show a subtle excluded counter and `"Reset Exclusions"` action in the Hero Select summary bar (localized in EN/IT).

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/hero_select.rs
#[derive(Debug, Clone, PartialEq)]
pub struct PhotoMetadata {
    pub filename: String,
    pub date_taken: String,
    pub iso: Option<i64>,
    pub aperture: Option<f64>,
    pub shutter: Option<f64>,
    pub ev100: Option<f64>,
    pub sharpness_score: f64,
    pub excluded: bool,
}

impl HeroSelectEngine {
    pub fn set_photo_excluded(&self, filename: &str, excluded: bool) -> crate::error::Result<bool>;
    pub fn is_photo_excluded(&self, filename: &str) -> crate::error::Result<bool>;
    pub fn excluded_count(&self) -> crate::error::Result<usize>;
    pub fn reset_all_exclusions(&self) -> crate::error::Result<usize>;
    pub fn get_photo_metadata(&self, filename: &str) -> crate::error::Result<Option<PhotoMetadata>>;
}
```

```rust
// src/ui/app.rs (headless-testable Lightbox state hooks)
impl HerolapseApp {
    pub fn open_lightbox_at(&mut self, index: usize);
    pub fn close_lightbox(&mut self);
    pub fn lightbox_next(&mut self);
    pub fn lightbox_prev(&mut self);
    pub fn lightbox_active_filename(&self) -> Option<&str>;
    pub fn toggle_lightbox_exclude(&mut self);
}
```

### 2.3 Edge Cases & Error Handling

- **Pre-existing DB without `excluded` column**: Opening an older `herolapse_studio_cache.db` (created before `SPEC-011`) MUST automatically migrate and add `excluded` without losing rows or failing queries.
- **Unknown filename**: `set_photo_excluded("missing.jpg", true)` MUST return `Ok(false)` and `get_photo_metadata("missing.jpg")` MUST return `Ok(None)`.
- **Out-of-bounds lightbox index**: Calling `open_lightbox_at(999)` when the current page has fewer photos MUST be a safe no-op without panicking; `lightbox_prev()` at index `0` and `lightbox_next()` at the last photo MUST clamp cleanly.
- **Backward compatibility**: `FilterCriteria` fields MUST remain unchanged so all `SPEC-003` tests compile and pass unmodified.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT delete any original image files from disk when excluding a frame (exclusion is strictly a non-destructive SQLite flag).
- Do NOT keep multiple full-res Lightbox textures cached in GPU memory simultaneously.
- Do NOT alter any existing frozen test files.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1): Given a pre-existing `herolapse_studio_cache.db` created without an `excluded` column containing 2 rows, when `HeroSelectEngine::new` opens it, then the `excluded` column is added automatically and both rows default to `excluded == false`.
- **AC-2** (covers REQ-2, REQ-3): Given 5 indexed photos matching `FilterCriteria`, when `set_photo_excluded("p_02.jpg", true)` is called, then `is_photo_excluded("p_02.jpg") == Ok(true)`, `excluded_count() == Ok(1)`, `count_filtered` drops from `5` to `4`, and `query_filenames` / `query_page` omit `"p_02.jpg"`; when `reset_all_exclusions()` is called, it returns `Ok(1)` and `count_filtered` returns `5`.
- **AC-3** (covers REQ-2, negative/edge case): Given a populated DB, `set_photo_excluded("nonexistent.jpg", true)` returns `Ok(false)` and `get_photo_metadata("nonexistent.jpg")` returns `Ok(None)`; `get_photo_metadata("p_01.jpg")` returns `Some(PhotoMetadata)` with accurate EXIF/EV100/sharpness fields.
- **AC-4** (covers REQ-4, Edge Cases): Given a `HerolapseApp` with 3 filtered photos on the current page, when `open_lightbox_at(0)`, `lightbox_next()`, `lightbox_prev()`, `toggle_lightbox_exclude()`, and headless `render_ui(&ctx)` execute, then navigation clamps cleanly, rendering succeeds without panics, and excluding updates `hero_total_filtered()` from `3` to `2`; calling `open_lightbox_at(99)` is a safe no-op.

## 5. Verification & Test Strategy

- **Test Levels**: Integration tests in `tests/` testing SQLite `excluded` migration, exclusion CRUD + filter omission, metadata retrieval, and headless Lightbox navigation/exclusion/rendering.
- **Target Test Files**: `tests/hero_select_lightbox_exclude.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`), synthetic JPEGs/SQLite fixtures, and headless `egui::Context`.
- **Test Runner Command**: `cargo test`
