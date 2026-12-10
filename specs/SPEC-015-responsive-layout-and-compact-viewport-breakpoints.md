---
id: SPEC-015
title: "Responsive Layout and Compact Viewport Breakpoints"
status: completed
depends_on:
  - SPEC-007
  - SPEC-008
  - SPEC-013
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/ui_responsive_layout.rs
---




# SPEC-015: Responsive Layout and Compact Viewport Breakpoints

## 1. Context & Motivation (Why)

On standard desktop widths (`>= 1050px`), Herolapse Studio's 3-zone top navigation bar, fixed left filter sidebar, single-row summary bar, and 3+ column thumbnail grid fit cleanly. On narrow or half-screen/tiling viewports (e.g., `600px–960px` wide), however, fixed layouts collide: the centered tab bar overlaps the brand title and language selector, the Hero Select summary bar collides with action buttons, the 360px sidebar crushes the gallery/preview pane, and forcing a 3-column thumbnail grid clips cards horizontally. Introducing explicit, deterministic responsive breakpoints makes the desktop UI adapt smoothly like a modern responsive web app.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Deterministic Responsive Layout Helpers)**:
  - Expose pure layout helpers in `src/ui/app.rs` (or `src/ui/theme.rs` re-exported from `ui::app`):
    - `pub const COMPACT_HEADER_BREAKPOINT: f32 = 1050.0;`
    - `pub const COMPACT_SIDEBAR_BREAKPOINT: f32 = 880.0;`
    - `pub const COMPACT_SUMMARY_BREAKPOINT: f32 = 520.0;`
    - `pub fn is_compact_header(viewport_width: f32) -> bool`: returns `true` when `viewport_width < COMPACT_HEADER_BREAKPOINT`.
    - `pub fn is_compact_sidebar(viewport_width: f32) -> bool`: returns `true` when `viewport_width < COMPACT_SIDEBAR_BREAKPOINT`.
    - `pub fn compute_gallery_columns(usable_width: f32) -> usize`: computes responsive thumbnail grid columns in `1..=5` (`1` when `< 420px`, `2` when `420px..720px`, `3..=5` at `floor(usable_width / 300.0)` clamped to `3..=5` when `>= 720px`), guaranteeing cards never clip on narrow viewports.
- **REQ-2 (Responsive 2-Row Top Header)**:
  - When `is_compact_header(screen_width)` is `false`, render the existing single-row 3-zone header (Brand left, Tabs centered, Language right).
  - When `is_compact_header(screen_width)` is `true`, render a 2-row header:
    - Row 1: Brand logo + title on the left, Language selector on the right.
    - Row 2: Centered horizontal tab switcher (wrapping or compact padding if ultra-narrow) so no header element ever overlaps.
- **REQ-3 (Collapsible Filter Drawer on Narrow Viewports)**:
  - In **Hero Select** and **TimeStamper**, when `is_compact_sidebar(screen_width)` is `false`, render the existing left `SidePanel` + right `CentralPanel`.
  - When `is_compact_sidebar(screen_width)` is `true`, do NOT render a fixed left `SidePanel`; instead render everything in the `CentralPanel` with a top collapsible drawer toggle button (e.g., `"Filters ▾"` / `"Filters ▴"`, localized in EN/IT via `TextKey::ToggleFilters`). When expanded, the filter/config cards render in a bounded scrollable region above the gallery or watermark preview; when collapsed, the gallery/preview uses 100% of the viewport width.
- **REQ-4 (Responsive Summary Bar & Dynamic Thumbnail Grid)**:
  - In **Hero Select**, when the gallery container width `< COMPACT_SUMMARY_BREAKPOINT`, stack the filtered photo count (and exclusion reset controls) on Row 1 and the `Send to...` + `Copy Filtered Photos` action buttons on Row 2 so they never overlap.
  - Use `compute_gallery_columns(usable_w)` for the thumbnail grid instead of forcing a minimum of 3 columns.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/ui/app.rs
pub const COMPACT_HEADER_BREAKPOINT: f32 = 1050.0;
pub const COMPACT_SIDEBAR_BREAKPOINT: f32 = 880.0;
pub const COMPACT_SUMMARY_BREAKPOINT: f32 = 520.0;

pub fn is_compact_header(viewport_width: f32) -> bool;
pub fn is_compact_sidebar(viewport_width: f32) -> bool;
pub fn compute_gallery_columns(usable_width: f32) -> usize;

impl HerolapseApp {
    pub fn set_compact_filters_open(&mut self, open: bool);
    pub fn is_compact_filters_open(&self) -> bool;
}
```

### 2.3 Edge Cases & Error Handling

- **Non-finite or non-positive widths**: `compute_gallery_columns(w)` MUST safely return `1` for `w <= 0.0`, `NaN`, or `INFINITY` (or clamp cleanly to `5` for `+inf`). `is_compact_header` / `is_compact_sidebar` MUST treat non-finite widths safely without panicking.
- **Ultra-narrow viewports (`480×640`)**: All 4 tabs (`HeroSelect`, `TimeStamper`, `SequenceBuilder`, `QuickTimelapse`) in both `Language::En` and `Language::It` MUST render headlessly with zero panics both when the compact filter drawer is collapsed and when expanded.
- **Desktop parity (`>= 1050px`)**: Wide desktop layouts MUST remain visually identical to v2.1.0.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT redesign the visual theme tokens, colors, or fonts (`SPEC-008` remains authoritative).
- Do NOT enforce a hard minimum OS window size that blocks tiling window managers from resizing the window down.
- Do NOT alter any existing frozen test files.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1, Edge Cases): `is_compact_header` and `is_compact_sidebar` return `true` below their breakpoints (`1050.0`, `880.0`) and `false` at or above them; `compute_gallery_columns` returns `1` for `0.0`, `NaN`, `-50.0`, and `360.0`; `2` for `500.0`; `3` for `950.0`; and `5` for `2000.0`.
- **AC-2** (covers REQ-2, REQ-3, REQ-4): Rendering `HerolapseApp` headlessly across all 4 tabs at narrow (`540×700`), medium (`900×720`), and wide (`1440×900`) viewports in both `Language::En` and `Language::It` succeeds with non-empty `egui` paint shapes and zero panics, both with `set_compact_filters_open(false)` and `set_compact_filters_open(true)`.
- **AC-3** (covers REQ-3): `TextKey::ToggleFilters` is non-empty and distinct between `Language::En` and `Language::It` (verified via existing `ALL_TEXT_KEYS` coverage).

## 5. Verification & Test Strategy

- **Test Levels**: Unit tests for breakpoint/column calculation helpers + headless multi-viewport `egui::Context` rendering tests across narrow, medium, and wide viewports.
- **Target Test Files**: `tests/ui_responsive_layout.rs`
- **Mocks / Fixtures Needed**: Headless `HerolapseApp::new_headless()` and `egui::RawInput` with explicit `screen_rect` sizes.
- **Test Runner Command**: `cargo test`
