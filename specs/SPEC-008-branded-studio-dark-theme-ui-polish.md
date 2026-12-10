---
id: SPEC-008
title: "Branded Studio Dark Theme & UI Polish"
status: completed
depends_on:
  - SPEC-007
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/ui_studio_theme.rs
---



# SPEC-008: Branded Studio Dark Theme & UI Polish

## 1. Context & Motivation (Why)

The initial `SPEC-007` GUI shell uses stock `egui::Visuals::dark()` defaults, resulting in cramped spacing, harsh divider lines, pure black text boxes, and an unbranded look. To align Herolapse Studio with the Herolapse website and deliver a refined, modern desktop experience, this specification introduces a custom studio dark theme (`#167BFF` accent, `Inter` typography, `0.375rem` / `6px` border radius), the ambient radial-gradient background, the embedded `assets/herolapse-logo.svg` brand mark, a borderless taller tab switcher, and a divider-free floating card layout across all four tabs.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Studio Theme Tokens & `egui::Visuals`)**: Provide `src/ui/theme.rs` defining brand design tokens and `apply_studio_theme(ctx: &egui::Context)`:
  - Primary accent: `#167BFF` (`Color32::from_rgb(0x16, 0x7B, 0xFF)`), hover `#0D6AE6`.
  - Success action color: `#10B981`.
  - Uniform corner radius: `6.0px` (`0.375rem`) across cards, tabs, buttons, text inputs, and thumbnail frames.
  - Translucent dark cards (`rgba(24, 26, 32, 0.82)`) with subtle `1px` borders (`rgba(255, 255, 255, 0.07)`) and soft dark input backgrounds (`rgba(15, 17, 22, 0.72)`), never pure black `#000000`.
  - Increased spacing (`item_spacing`, `button_padding`, `window_margin`) for breathable visual hierarchy.
- **REQ-2 (Embedded `Inter` Font)**: Bundle `Inter` Regular (`assets/fonts/Inter-Regular.ttf`) into the binary via `include_bytes!`, register it as the primary `egui::FontFamily::Proportional` font inside `apply_studio_theme`, and expose `pub fn inter_font_bytes() -> &'static [u8]`.
- **REQ-3 (Ambient Website Gradient Background)**: Provide `pub fn generate_ambient_background(width: u32, height: u32) -> Result<egui::ColorImage>` producing the matte charcoal `#1F2024` canvas layered with three soft radial ambient glows (bottom-left deep ocean blue, top-right muted plum/violet, top-left slate-blue). Cache it once as an `egui::TextureHandle` and paint it behind all transparent panels on every frame.
- **REQ-4 (Header SVG Brand Logo & Borderless Taller Tab Switcher)**:
  - Provide `pub fn load_embedded_brand_logo(size_px: u32) -> Result<egui::ColorImage>` that rasterizes embedded `assets/herolapse-logo.svg` cleanly to `size_px x size_px` RGBA using pure-Rust SVG rasterization (`resvg` / `tiny-skia`).
  - Render the top header (`~64px` height, no bottom border/divider) with the rasterized brand logo + `"Herolapse Studio"` on the left, a **container-less, borderless taller tab switcher** (`~40px` button height, `6px` rounding; active tab solid `#167BFF` with white text, inactive tabs transparent with muted gray text) centered, and the compact language selector on the right.
- **REQ-5 (Divider-Free Card Layout Across All 4 Tabs)**:
  - Remove structural vertical and horizontal panel dividers (`SidePanel` / `TopBottomPanel` frames use transparent fill and `Stroke::NONE`).
  - **Hero Select**:
    - Left `320px` inspector organized into 4 floating rounded cards (*Directories*, *Schedule* with 2-column Date/Time + 7 clickable day pill toggles `M..S`, *Exposure EV100* with detected range badge + visual range bar, *Quality Control* with custom toggle switch + recommended badge) plus a bottom floating action card (`Apply Filters` `#167BFF` primary button + slim progress bar).
    - Right workspace: floating top summary bar (`<filtered> / <indexed>` + green `Copy Filtered Photos` button), 3-column rounded thumbnail cards (or centered dashed-border Empty State card with brand logo when empty), and bottom centered pagination bar (`< Previous | Page X / Y | Next >`).
  - **TimeStamper**: Split layout with floating left control cards and a large right preview card containing the draggable red timestamp overlay.
  - **Sequence Builder & Quick Timelapse**: Centered max-width (`580px`) studio form cards floating over the ambient background with custom toggle switches and live sequence filename preview (`<prefix>_000001.jpg`).
- **REQ-6 (Backward Compatibility with `SPEC-007`)**: Preserve all public types, methods, i18n keys, and headless test behaviors established in `SPEC-007`.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/ui/theme.rs
pub const ACCENT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(0x16, 0x7B, 0xFF);
pub const ACCENT_HOVER: egui::Color32 = egui::Color32::from_rgb(0x0D, 0x6A, 0xE6);
pub const SUCCESS_PRIMARY: egui::Color32 = egui::Color32::from_rgb(0x10, 0xB9, 0x81);
pub const CORNER_RADIUS: f32 = 6.0;

pub fn inter_font_bytes() -> &'static [u8];
pub fn apply_studio_theme(ctx: &egui::Context);
pub fn generate_ambient_background(width: u32, height: u32) -> crate::error::Result<egui::ColorImage>;
pub fn load_embedded_brand_logo(size_px: u32) -> crate::error::Result<egui::ColorImage>;
```

### 2.3 Edge Cases & Error Handling

- **Zero dimensions**: `generate_ambient_background(0, 100)` / `generate_ambient_background(100, 0)` and `load_embedded_brand_logo(0)` MUST return `Err(AppError::InvalidInput(...))` without panicking.
- **Headless rendering**: `apply_studio_theme`, ambient background texture creation, SVG logo texture creation, and all 4 redesigned tabs MUST render cleanly inside a headless `egui::Context` with zero panics and no GPU/display server requirement.
- **Small window sizes**: Cards and scrollable areas MUST gracefully scroll rather than panic or produce negative layout rects when the viewport is narrow.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT modify any core domain engines (`SPEC-002` through `SPEC-006`) or database schemas.
- Do NOT introduce webviews, CSS engines, or runtime network font fetching (Inter must be bundled offline inside the binary).
- Do NOT alter existing frozen test files from `SPEC-001` through `SPEC-007`.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1): Given `theme::ACCENT_PRIMARY` and `theme::CORNER_RADIUS`, then `ACCENT_PRIMARY == Color32::from_rgb(0x16, 0x7B, 0xFF)` and `CORNER_RADIUS == 6.0`; when `apply_studio_theme(&ctx)` is called on an `egui::Context`, then `ctx.style().visuals.dark_mode == true` and `ctx.style().visuals.selection.bg_fill == ACCENT_PRIMARY`.
- **AC-2** (covers REQ-2): Given `inter_font_bytes()`, then it returns a non-empty valid TrueType/OpenType font buffer (starting with TTF/OTF magic bytes) and `apply_studio_theme(&ctx)` succeeds without panicking.
- **AC-3** (covers REQ-3): Given `generate_ambient_background(160, 90)`, then it returns `Ok(img)` with `img.size == [160, 90]` and distinct ambient corner tints (bottom-left pixel has higher blue channel than center; top-right pixel has higher red+blue plum tint than center); given `width == 0` or `height == 0`, it returns `Err(AppError::InvalidInput(_))`.
- **AC-4** (covers REQ-4): Given `load_embedded_brand_logo(64)`, then it returns `Ok(img)` with `img.size == [64, 64]` containing non-transparent white logo pixels (`alpha > 0`); given `size_px == 0`, it returns `Err(AppError::InvalidInput(_))`.
- **AC-5** (covers REQ-4, REQ-5, REQ-6): Given `HerolapseApp::new_headless()` and a headless `egui::Context` with `apply_studio_theme(&ctx)`, when `render_ui(&ctx)` runs across all 4 `ActiveTab` values in both `Language::En` and `Language::It` (including a compact `640x480` viewport), then every frame renders cleanly with non-empty shapes and zero panics.

## 5. Verification & Test Strategy

- **Test Levels**: Headless unit and integration tests in `tests/` verifying theme tokens, `egui::Visuals` application, embedded Inter font integrity, ambient gradient pixel characteristics, embedded SVG logo rasterization, invalid-dimension error handling, and full headless rendering across all 4 redesigned tabs.
- **Target Test Files**: `tests/ui_studio_theme.rs`
- **Mocks / Fixtures Needed**: Headless `egui::Context` (no display server required).
- **Test Runner Command**: `cargo test`
