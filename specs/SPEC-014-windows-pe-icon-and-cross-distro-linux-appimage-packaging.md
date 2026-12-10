---
id: SPEC-014
title: "Windows PE Icon, On-Demand FFmpeg Release Download & Linux AppImage Packaging"
status: completed
depends_on:
  - SPEC-001
  - SPEC-006
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/packaging_release.rs
---



# SPEC-014: Windows PE Icon, On-Demand FFmpeg Release Download & Linux AppImage Packaging

## 1. Context & Motivation (Why)

Bundling `ffmpeg.exe` directly into the main Windows binary bloats every download even for users who only use Hero Select or already have FFmpeg. Splitting the Windows release into two separate artifacts (`herolapse-studio-windows-x86_64.exe` with its embedded PE icon + `ffmpeg-windows-x86_64.exe`) keeps the app lightweight while letting Herolapse Studio detect missing FFmpeg at runtime and offer a one-click confirmation modal to download the matching release asset automatically. On Linux, replacing the raw ELF with a self-contained `AppImage` ensures cross-distro compatibility.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Windows PE Icon & Version Resource)**:
  - Add `[target.'cfg(windows)'.build-dependencies]` with `winres = "0.1"` in `Cargo.toml`.
  - Provide a root `build.rs` that emits `cargo:rerun-if-changed=assets/herolapse.ico` and, under `#[cfg(windows)]`, configures `winres::WindowsResource` with `set_icon("assets/herolapse.ico")` and `ProductName` / `FileDescription` set to `"Herolapse Studio"`. On non-Windows targets, `build.rs` compiles cleanly as a no-op with zero warnings.
- **REQ-2 (FFmpeg Resolution, Detection & On-Demand Release Download)**:
  - In `src/core/quick_timelapse.rs`, provide:
    - `pub fn resolve_ffmpeg_binary(configured: &str, search_dirs: &[PathBuf]) -> PathBuf`:
      - If `configured != "ffmpeg"`, return `PathBuf::from(configured)` unchanged.
      - Otherwise check each directory in `search_dirs` (e.g., executable directory and `<config_dir>/herolapse-studio/bin/`) for `ffmpeg.exe` (Windows) or `ffmpeg` (Unix); return the first existing file, or fall back to `"ffmpeg"` (system `PATH`).
    - `pub fn is_ffmpeg_available(configured: &str, search_dirs: &[PathBuf]) -> bool`: returns `true` iff `<resolved> -version` executes with exit status `0`.
    - `pub fn ffmpeg_release_download_url(version: &str) -> String`: returns `"https://github.com/Herolapse/Herolapse-studio/releases/download/v{version}/ffmpeg-windows-x86_64.exe"` (stripping any leading `'v'` from `version`).
    - `pub fn download_ffmpeg_to(url: &str, dest_path: &Path, cancel_flag: &AtomicBool) -> Result<PathBuf>`: downloads the binary over HTTP(S) (`ureq`), streams to a temporary `.part` file checking `cancel_flag`, sets executable permissions on Unix, and atomically renames to `dest_path`.
- **REQ-3 (Quick Timelapse UI Confirmation Modal for Missing FFmpeg)**:
  - When the user clicks **Generate Timelapse Video** and `is_ffmpeg_available(...)` returns `false`, open a confirmation modal dialog asking whether to download FFmpeg automatically from the matching GitHub Release (`[Download FFmpeg]` / `[Cancel]`, localized in EN/IT).
  - Confirming triggers a non-blocking background download to `<config_dir>/herolapse-studio/bin/ffmpeg.exe` (or `ffmpeg`) and reports progress/completion in the Quick Timelapse tab.
- **REQ-4 (Linux AppImage Packaging & Split Windows Release Artifacts in CI)**:
  - Provide `packaging/linux/herolapse-studio.desktop` and executable `packaging/linux/build-appimage.sh` (`<binary_path> <output_appimage> [ffmpeg_bin_path]`) producing `herolapse-studio-x86_64.AppImage` via `appimagetool` (`APPIMAGE_EXTRACT_AND_RUN=1`).
  - Update `.github/workflows/ci.yml`:
    - **Linux release:** produces ONLY `herolapse-studio-x86_64.AppImage` (removing the raw Linux ELF release asset).
    - **Windows release:** uploads TWO separate release artifacts: `herolapse-studio-windows-x86_64.exe` and `ffmpeg-windows-x86_64.exe`.
    - **GitHub Release job:** attaches `herolapse-studio-x86_64.AppImage`, `herolapse-studio-windows-x86_64.exe`, and `ffmpeg-windows-x86_64.exe`.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/quick_timelapse.rs
pub fn resolve_ffmpeg_binary(configured: &str, search_dirs: &[PathBuf]) -> PathBuf;
pub fn is_ffmpeg_available(configured: &str, search_dirs: &[PathBuf]) -> bool;
pub fn ffmpeg_release_download_url(version: &str) -> String;
pub fn download_ffmpeg_to(
    url: &str,
    dest_path: &Path,
    cancel_flag: &std::sync::atomic::AtomicBool,
) -> crate::error::Result<PathBuf>;
```

### 2.3 Edge Cases & Error Handling

- **Explicit `ffmpeg_bin` override**: `resolve_ffmpeg_binary("/custom/ffmpeg", &[dir_with_ffmpeg])` MUST return `"/custom/ffmpeg"`.
- **Download failure or cancellation**: If `download_ffmpeg_to` fails (e.g., invalid URL / HTTP error) or `cancel_flag` is set to `true`, any partial `.part` file MUST be deleted and `Err(AppError::ExternalTool(_))` / `Err(AppError::Cancelled)` returned cleanly.
- **Missing binary argument in AppImage script**: `packaging/linux/build-appimage.sh` with a non-existent `<binary_path>` MUST exit non-zero and write to `stderr`.
- **Backward compatibility**: All existing `SPEC-001` CI assertions (`tests/env_setup.rs`) and `SPEC-006` tests (`tests/quick_timelapse.rs`) MUST continue to pass unmodified.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT commit prebuilt `ffmpeg` binaries into git.
- Do NOT require FUSE on GitHub Actions Linux runners (`APPIMAGE_EXTRACT_AND_RUN=1` must be used).
- Do NOT make live external GitHub network requests inside `cargo test` (use local loopback/error tests for `download_ffmpeg_to`).
- Do NOT alter any existing frozen test files.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-1): Given `Cargo.toml` and `build.rs`, then `Cargo.toml` declares `winres` under `[target.'cfg(windows)'.build-dependencies]`, `build.rs` references `assets/herolapse.ico` and `WindowsResource`, and Linux builds emit zero warnings.
- **AC-2** (covers REQ-2, Edge Cases): Given a `TempDir` containing a fake `ffmpeg` (or `ffmpeg.exe` on Windows), `resolve_ffmpeg_binary("ffmpeg", &[dir])` returns that bundled path; given an explicit override `"/custom/ffmpeg"`, it returns `"/custom/ffmpeg"`; given an empty `TempDir`, it falls back to `"ffmpeg"`. `ffmpeg_release_download_url("2.0.0")` and `ffmpeg_release_download_url("v2.0.0")` both return `"https://github.com/Herolapse/Herolapse-studio/releases/download/v2.0.0/ffmpeg-windows-x86_64.exe"`. `is_ffmpeg_available("nonexistent-ffmpeg-xyz", &[])` returns `false`.
- **AC-3** (covers REQ-2, negative/edge case): Given `cancel_flag` set to `true`, `download_ffmpeg_to("http://127.0.0.1:1/ffmpeg.exe", &dest, &cancel)` returns `Err(AppError::Cancelled)` and leaves no file or `.part` file on disk.
- **AC-4** (covers REQ-3, REQ-4): Given `packaging/linux/herolapse-studio.desktop` and `packaging/linux/build-appimage.sh`, the desktop file has valid FreeDesktop keys, the script passes `bash -n` and exits non-zero on a missing binary path; `.github/workflows/ci.yml` builds `herolapse-studio-x86_64.AppImage` (without raw ELF), uploads `herolapse-studio-windows-x86_64.exe` and `ffmpeg-windows-x86_64.exe` separately, and attaches all 3 to the GitHub Release.

## 5. Verification & Test Strategy

- **Test Levels**: Unit and integration tests in `tests/` testing FFmpeg discovery, release URL formatting, cancellation cleanup on download, `build.rs` + `Cargo.toml` wiring, `.desktop` + `build-appimage.sh` validation, and `.github/workflows/ci.yml` release artifacts.
- **Target Test Files**: `tests/packaging_release.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`) and `bash`.
- **Test Runner Command**: `cargo test`
