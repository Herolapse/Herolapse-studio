---
id: SPEC-012
title: "EV100 and Sharpness Histograms, Persistent Settings and Filter Presets"
status: completed
depends_on:
  - SPEC-003
  - SPEC-008
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/histograms_and_settings.rs
---



# SPEC-012: EV100 and Sharpness Histograms, Persistent Settings and Filter Presets

## 1. Context & Motivation (Why)

Choosing EV100 and sharpness cutoffs purely from min/max numbers on a 140,000-photo dataset is guesswork — photographers need to see the distribution shape (e.g., bimodal day/night exposure clusters or a low-sharpness fog tail) to place thresholds accurately. Additionally, every time Herolapse Studio is reopened, the user currently loses their preferred language (`EN`/`IT`), last directories, and reusable filter configurations. This specification adds O(1)-memory SQL-bucketed histograms rendered inside the Hero Select inspector cards, plus JSON-backed persistent settings and named filter presets.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (SQL-Bucketed Histograms)**: Extend `HeroSelectEngine` with:
  - `ev100_histogram(&self, num_bins: usize) -> Result<Option<Histogram>>` over rows where `ev100 IS NOT NULL`.
  - `sharpness_histogram(&self, num_bins: usize) -> Result<Option<Histogram>>` over rows where `sharpness_score > 0`.
  - Compute bin counts directly via SQL aggregation (`GROUP BY` bin index) so peak memory stays `O(num_bins)` regardless of 140K+ dataset size.
  - Return `Ok(None)` when the table has no matching rows.
  - When `min == max` (all values identical), place all counts into bin `0` without dividing by zero.
- **REQ-2 (Histogram Visualization in Hero Select UI)**:
  - Render compact bar histograms (`~44px` tall) inside the **Exposure (EV100)** card and **Quality Control** card once a scan completes.
  - Highlight bars falling inside the active `[min_ev, max_ev]` range (and above `sharpness_threshold` when blur exclusion is enabled) in `#167BFF`, and out-of-range bars in muted gray so threshold adjustments give instant visual feedback.
- **REQ-3 (Persistent JSON Settings & Named Filter Presets)**:
  - Create `src/core/settings.rs` defining `AppSettings` and `FilterPreset` serialized with `serde` / `serde_json`.
  - Provide `AppSettings::load_from_path(path: &Path) -> Result<AppSettings>` (returning `AppSettings::default()` if the file does not exist) and `AppSettings::save_to_path(&self, path: &Path) -> Result<()>` (creating parent directories automatically).
  - Provide `upsert_preset(&mut self, preset: FilterPreset) -> Result<()>` (replaces existing preset with the same trimmed name or appends new) and `delete_preset(&mut self, name: &str) -> bool`.
  - Provide `default_settings_path() -> PathBuf` resolving to OS-appropriate config directory (`~/.config/herolapse-studio/settings.json` on Linux, `%APPDATA%\herolapse-studio\settings.json` on Windows).
- **REQ-4 (UI Integration for Settings & Presets)**:
  - Load `AppSettings` on GUI startup (in `HerolapseApp::new`), restoring saved `language` (`EN`/`IT`) and `presets`, and save automatically when language or presets change.
  - Add a compact **Filter Presets** row in the Hero Select inspector allowing the user to select a saved preset (applying its time, weekday, EV, and sharpness fields), save the current filter under a name, or delete the selected preset (localized in EN/IT).

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/hero_select.rs
#[derive(Debug, Clone, PartialEq)]
pub struct Histogram {
    pub min: f64,
    pub max: f64,
    pub bins: Vec<usize>,
}

impl HeroSelectEngine {
    pub fn ev100_histogram(&self, num_bins: usize) -> crate::error::Result<Option<Histogram>>;
    pub fn sharpness_histogram(&self, num_bins: usize) -> crate::error::Result<Option<Histogram>>;
}
```

```rust
// src/core/settings.rs
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FilterPreset {
    pub name: String,
    pub start_time: String,
    pub end_time: String,
    pub allowed_days: Vec<u8>,
    pub min_ev: f64,
    pub max_ev: f64,
    pub exclude_blur: bool,
    pub sharpness_threshold: f64,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct AppSettings {
    pub language: String, // "en" or "it"
    pub last_source_dir: Option<String>,
    pub last_dest_dir: Option<String>,
    pub fast_nas_mode: bool,
    pub presets: Vec<FilterPreset>,
}

impl AppSettings {
    pub fn load_from_path(path: &Path) -> crate::error::Result<Self>;
    pub fn save_to_path(&self, path: &Path) -> crate::error::Result<()>;
    pub fn upsert_preset(&mut self, preset: FilterPreset) -> crate::error::Result<()>;
    pub fn delete_preset(&mut self, name: &str) -> bool;
}

pub fn default_settings_path() -> PathBuf;
```

### 2.3 Edge Cases & Error Handling

- **Zero histogram bins**: Calling `ev100_histogram(0)` or `sharpness_histogram(0)` MUST return `Err(AppError::InvalidInput(_))`.
- **Single-value dataset (`min == max`)**: Must NOT divide by zero or produce `NaN`; returns `bins.len() == num_bins` with total count in `bins[0]`.
- **Empty preset name**: `upsert_preset` with an empty/whitespace-only `name` MUST return `Err(AppError::InvalidInput(_))`.
- **Corrupted settings JSON**: `load_from_path` on invalid JSON MUST return `Err(AppError::InvalidInput(_))` (and GUI startup falls back gracefully to `AppSettings::default()` without panicking).

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT load all 140K rows into a Rust `Vec<f64>` to compute histograms; aggregate inside SQLite.
- Do NOT write to the user's real home config directory during `cargo test` (tests must use `TempDir`).
- Do NOT alter any existing frozen test files.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1): Given a populated cache with 20 photos spanning EV100 `2.0..=12.0` and sharpness `10.0..=200.0`, when `ev100_histogram(10)` and `sharpness_histogram(10)` are called, then each returns `Some(Histogram)` with `bins.len() == 10`, `bins.iter().sum::<usize>() == 20`, and exact `min`/`max` bounds; given an empty DB, both return `Ok(None)`.
- **AC-2** (covers REQ-1, Edge Cases): Given a DB where all 5 photos have identical `ev100 == 10.0`, `ev100_histogram(8)` returns `Some(Histogram)` with `bins[0] == 5` and sum `5`; given `num_bins == 0`, both histogram methods return `Err(AppError::InvalidInput(_))`.
- **AC-3** (covers REQ-3): Given a fresh `TempDir` path where `settings.json` does not exist, `AppSettings::load_from_path` returns `AppSettings::default()`; after setting `language = "it"`, `fast_nas_mode = true`, and calling `upsert_preset` twice (one insert, one update with same name), `save_to_path` + `load_from_path` round-trips identically, and `delete_preset` removes the preset and returns `true`.
- **AC-4** (covers REQ-3, negative/edge case): Given an empty preset name `"   "`, `upsert_preset` returns `Err(AppError::InvalidInput(_))`; given a file with invalid JSON `"{bad"`, `load_from_path` returns `Err(AppError::InvalidInput(_))`.
- **AC-5** (covers REQ-2, REQ-4): Given `HerolapseApp::new_headless()`, when histograms and presets are populated and `render_ui(&ctx)` executes in both `Language::En` and `Language::It`, it renders cleanly with non-empty shapes and zero panics.

## 5. Verification & Test Strategy

- **Test Levels**: Integration tests in `tests/` covering SQL histogram binning, single-value & zero-bin edge cases, settings JSON round-trip & preset CRUD, and headless UI rendering with histograms & presets.
- **Target Test Files**: `tests/histograms_and_settings.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`), seeded SQLite cache DB, and headless `egui::Context`.
- **Test Runner Command**: `cargo test`
