---
id: SPEC-006
title: "Quick Timelapse Video Rendering Engine"
status: completed
depends_on:
  - SPEC-002
supersedes: null
refs: []
created_at: 2026-12-10
completed_at: 2026-12-10
test_files:
  - tests/quick_timelapse.rs
---



# SPEC-006: Quick Timelapse Video Rendering Engine

## 1. Context & Motivation (Why)

Photographers need a fast way to generate smooth MP4 timelapse previews directly from an indexed or raw folder of up to 140K+ photos without opening a heavy NLE. By sampling only the exact subset of chronological frames needed for the target duration and FPS, resizing them to 1080p, optionally synthesizing 50% cross-fade anti-flicker frames, and streaming raw RGB24 frames directly into `ffmpeg`'s `stdin`, rendering stays O(1) in RAM, avoids C/C++ OpenCV build dependencies, and produces universally playable H.264 `.mp4` videos.

## 2. Requirements & Behavior (What)

### 2.1 Functional Requirements

- **REQ-1 (Chronological Frame List Resolution)**: Load the ordered list of source photo filenames from `<source_dir>/herolapse_studio_cache.db` (`SELECT filename FROM photos ORDER BY date_taken ASC, filename ASC`) when the cache DB exists and is non-empty; otherwise fall back to lexicographically sorted top-level supported images (`.jpg`, `.jpeg`, `.png`, `.tiff`, `.bmp`, case-insensitive) in `source_dir`.
- **REQ-2 (Frame Sampling Math)**: Provide a pure function `compute_sampling_plan(total_photos, duration_secs, fps, anti_flicker_fade) -> Result<SamplingPlan>`:
  - Target frame count `k = (duration_secs * fps).floor() as usize` (must be `>= 1`).
  - When `anti_flicker_fade == true`: `k_photos = (k / 2) + 1`, `count = min(total_photos, k_photos)`, evenly spaced indices across `0..=(total_photos - 1)` (`[0]` when `count == 1`), and `total_output_frames = 2 * count - 1`.
  - When `anti_flicker_fade == false`: `count = min(total_photos, k)`, evenly spaced indices across `0..=(total_photos - 1)`, and `total_output_frames = count`.
  - Only the sampled photos are decoded from disk (never decoding unsampled photos in a 140K+ directory).
- **REQ-3 (Resize & 50% Anti-Flicker Frame Blending)**:
  - Decode each sampled photo to RGB24 and resize to `(width, height)` (default `1920x1080`) using Lanczos3 resampling.
  - Provide a pure function `blend_frames_50_50(prev: &[u8], curr: &[u8]) -> Result<Vec<u8>>` that computes `((a as u16 + b as u16) / 2) as u8` per byte.
  - When `anti_flicker_fade == true`, emit `blend_frames_50_50(prev, curr)` before each subsequent frame after the first.
- **REQ-4 (Streaming FFmpeg MP4 Encoding)**:
  - Spawn `ffmpeg` (using `config.ffmpeg_bin`, defaulting to `"ffmpeg"`) with arguments:
    `-y -f rawvideo -pixel_format rgb24 -video_size <W>x<H> -framerate <fps> -i pipe:0 -c:v libx264 -pix_fmt yuv420p -movflags +faststart <output_path>`.
  - Stream RGB24 frames sequentially to `ffmpeg` `stdin` while keeping at most 2 full frames (`prev` + `curr`) in memory at a time.
  - Wait for `ffmpeg` exit status; if non-zero or binary missing, return `Err(AppError::ExternalTool(...))`.
- **REQ-5 (Progress Reporting, Cancellation & Partial Output Cleanup)**:
  - Invoke `progress_cb(rendered_frames, total_output_frames)` as frames are written.
  - Check `cancel_flag: &AtomicBool` before each sampled photo; when `true`, close `stdin`, terminate and reap the `ffmpeg` child process, delete partial `output_path` if present, and return `TimelapseReport { total_frames, rendered_frames, cancelled: true }`.

### 2.2 Data Models, Schemas & Contracts

```rust
// src/core/quick_timelapse.rs
#[derive(Debug, Clone, PartialEq)]
pub struct TimelapseConfig {
    pub duration_secs: f64,        // must be > 0.0
    pub fps: f64,                  // must be > 0.0 (e.g., 24.0, 25.0, 30.0, 60.0)
    pub anti_flicker_fade: bool,   // default true
    pub width: u32,                // default 1920 (must be >= 2 and even)
    pub height: u32,               // default 1080 (must be >= 2 and even)
    pub ffmpeg_bin: String,        // default "ffmpeg"
}

impl Default for TimelapseConfig { /* ... */ }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplingPlan {
    pub sampled_indices: Vec<usize>,
    pub total_output_frames: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelapseReport {
    pub total_frames: usize,
    pub rendered_frames: usize,
    pub cancelled: bool,
}

pub fn compute_sampling_plan(
    total_photos: usize,
    duration_secs: f64,
    fps: f64,
    anti_flicker_fade: bool,
) -> crate::error::Result<SamplingPlan>;

pub fn blend_frames_50_50(prev: &[u8], curr: &[u8]) -> crate::error::Result<Vec<u8>>;

pub fn render_timelapse<F>(
    source_dir: impl AsRef<Path>,
    output_path: impl AsRef<Path>,
    config: &TimelapseConfig,
    progress_cb: F,
    cancel_flag: &std::sync::atomic::AtomicBool,
) -> crate::error::Result<TimelapseReport>
where
    F: Fn(usize, usize) + Send + Sync;
```

### 2.3 Edge Cases & Error Handling

- **Invalid config parameters**: If `duration_secs <= 0.0`, `fps <= 0.0`, `duration_secs * fps < 1.0`, `width < 2`, `height < 2`, `width % 2 != 0`, or `height % 2 != 0` (or `NaN`/`inf`), return `Err(AppError::InvalidInput(...))`.
- **Empty `source_dir` or missing directory**: If `source_dir` does not exist or contains 0 photos, return `Err(AppError::InvalidInput(...))`.
- **Mismatched frame buffer lengths**: `blend_frames_50_50` with `prev.len() != curr.len()` MUST return `Err(AppError::InvalidInput(...))`.
- **Missing `ffmpeg` binary**: If `config.ffmpeg_bin` cannot be spawned, return `Err(AppError::ExternalTool(...))` with a clear message instructing the user to install `ffmpeg`.
- **Unreadable sampled photo**: Skip unreadable/corrupted images during rendering without panicking; if 0 valid frames were written, clean up `output_path` and return `Err(AppError::InvalidInput(...))`.
- **Cancellation**: Partial `.mp4` file MUST be removed on cancellation.

## 3. Non-Goals & Boundaries (What NOT to do)

- Do NOT link against `opencv` or `ffmpeg-next` C/C++ libraries.
- Do NOT load all sampled frames into a `Vec` in memory before piping to `ffmpeg`.
- Do NOT implement audio tracks or custom codec UI selectors in this spec.

## 4. Acceptance Criteria

- **AC-1** (covers REQ-2): Given `total_photos = 100`, `duration_secs = 1.0`, `fps = 10.0`:
  - With `anti_flicker_fade = false`, `compute_sampling_plan` returns `sampled_indices.len() == 10`, first index `0`, last index `99`, and `total_output_frames == 10`.
  - With `anti_flicker_fade = true`, `compute_sampling_plan` returns `sampled_indices.len() == 6` (`10/2 + 1`), first index `0`, last index `99`, and `total_output_frames == 11` (`2*6 - 1`).
- **AC-2** (covers REQ-3): Given two RGB buffers `[0, 100, 200]` and `[100, 200, 50]`, `blend_frames_50_50` returns `Ok(vec![50, 150, 125])`; given mismatched lengths, it returns `Err(AppError::InvalidInput(_))`.
- **AC-3** (covers REQ-1, REQ-3, REQ-4, REQ-5): Given a directory with 5 synthetic images (using `width = 160, height = 120`, `duration_secs = 0.5`, `fps = 10.0`, `anti_flicker_fade = true`), when `render_timelapse` runs with real `ffmpeg`, then `cancelled == false`, `rendered_frames == 5` (3 sampled photos + 2 fade frames), and the output `.mp4` file exists and is non-empty (`> 0` bytes).
- **AC-4** (covers REQ-1): Given a directory whose `herolapse_studio_cache.db` orders `z_first.png` earlier than `a_second.png` by `date_taken`, when `render_timelapse` resolves frames, it follows the DB `date_taken` order rather than alphabetical filename order.
- **AC-5** (covers REQ-5, negative/edge case): Given `cancel_flag` pre-set to `true`, when `render_timelapse` runs, then it returns `Ok(TimelapseReport { cancelled: true, .. })` and `output_path` does NOT exist on disk.
- **AC-6** (covers Edge Cases, negative/edge case): Given `duration_secs = 0.0`, `width = 101` (odd), an empty directory, or `ffmpeg_bin = "nonexistent-ffmpeg-binary-xyz"`, when `render_timelapse` is called, then it returns `Err(AppError::InvalidInput(_))` (or `Err(AppError::ExternalTool(_))` for the missing binary).

## 5. Verification & Test Strategy

- **Test Levels**: Unit tests for sampling & blending math; integration tests invoking real `ffmpeg` on small synthetic `160x120` frames in temporary directories (`tempfile`).
- **Target Test Files**: `tests/quick_timelapse.rs`
- **Mocks / Fixtures Needed**: Temporary directories (`tempfile::TempDir`), synthetic PNG/JPEG frames, and `ffmpeg` binary on `PATH` (provided by `shell.nix` and GitHub Actions).
- **Test Runner Command**: `cargo test`
