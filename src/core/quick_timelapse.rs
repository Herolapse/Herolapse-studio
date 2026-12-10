use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::ImageReader;

use crate::core::indexer::{discover_supported_images, open_cache_connection, CACHE_DB_NAME};
use crate::core::settings::default_settings_path;
use crate::error::{AppError, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct TimelapseConfig {
    pub duration_secs: f64,
    pub fps: f64,
    pub anti_flicker_fade: bool,
    pub width: u32,
    pub height: u32,
    pub ffmpeg_bin: String,
}

impl Default for TimelapseConfig {
    fn default() -> Self {
        Self {
            duration_secs: 10.0,
            fps: 30.0,
            anti_flicker_fade: true,
            width: 1920,
            height: 1080,
            ffmpeg_bin: "ffmpeg".to_string(),
        }
    }
}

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

pub fn default_ffmpeg_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    if let Some(config_dir) = default_settings_path().parent() {
        dirs.push(config_dir.join("bin"));
    }
    dirs
}

pub fn default_ffmpeg_install_path() -> PathBuf {
    let bin_name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    default_settings_path()
        .parent()
        .map(|p| p.join("bin").join(bin_name))
        .unwrap_or_else(|| PathBuf::from(bin_name))
}

pub fn resolve_ffmpeg_binary(configured: &str, search_dirs: &[PathBuf]) -> PathBuf {
    if configured != "ffmpeg" {
        return PathBuf::from(configured);
    }
    let candidate_name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    for dir in search_dirs {
        let candidate = dir.join(candidate_name);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("ffmpeg")
}

pub fn is_ffmpeg_available(configured: &str, search_dirs: &[PathBuf]) -> bool {
    let resolved = resolve_ffmpeg_binary(configured, search_dirs);
    Command::new(resolved)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn ffmpeg_release_download_url(version: &str) -> String {
    let clean = version.trim().trim_start_matches('v');
    format!(
        "https://github.com/Herolapse/Herolapse-studio/releases/download/v{clean}/ffmpeg-windows-x86_64.exe"
    )
}

pub fn download_ffmpeg_to(
    url: &str,
    dest_path: &Path,
    cancel_flag: &AtomicBool,
) -> Result<PathBuf> {
    let part_path = PathBuf::from(format!("{}.part", dest_path.display()));

    if cancel_flag.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&part_path);
        return Err(AppError::Cancelled);
    }

    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let response = ureq::get(url).call().map_err(|e| {
        let _ = fs::remove_file(&part_path);
        AppError::ExternalTool(format!("failed to download FFmpeg from '{url}': {e}"))
    })?;

    let mut reader = response.into_reader();
    let mut file = fs::File::create(&part_path)?;
    let mut buf = [0u8; 64 * 1024];

    loop {
        if cancel_flag.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(&part_path);
            return Err(AppError::Cancelled);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                drop(file);
                let _ = fs::remove_file(&part_path);
                return Err(AppError::ExternalTool(format!(
                    "failed while downloading FFmpeg: {e}"
                )));
            }
        };
        if let Err(e) = file.write_all(&buf[..n]) {
            drop(file);
            let _ = fs::remove_file(&part_path);
            return Err(AppError::Io(e));
        }
    }
    file.flush()?;
    drop(file);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&part_path, fs::Permissions::from_mode(0o755))?;
    }

    fs::rename(&part_path, dest_path)?;
    Ok(dest_path.to_path_buf())
}

pub fn compute_sampling_plan(
    total_photos: usize,
    duration_secs: f64,
    fps: f64,
    anti_flicker_fade: bool,
) -> Result<SamplingPlan> {
    if total_photos == 0 {
        return Err(AppError::InvalidInput(
            "no source photos available for timelapse".into(),
        ));
    }
    if !duration_secs.is_finite() || !fps.is_finite() || duration_secs <= 0.0 || fps <= 0.0 {
        return Err(AppError::InvalidInput(
            "duration_secs and fps must be positive finite numbers".into(),
        ));
    }

    let k = (duration_secs * fps).floor() as usize;
    if k < 1 {
        return Err(AppError::InvalidInput(
            "duration_secs * fps must produce at least 1 frame".into(),
        ));
    }

    let (count, total_output_frames) = if anti_flicker_fade {
        let k_photos = (k / 2) + 1;
        let c = total_photos.min(k_photos);
        (c, (2 * c).saturating_sub(1))
    } else {
        let c = total_photos.min(k);
        (c, c)
    };

    let sampled_indices = if count <= 1 || total_photos == 1 {
        vec![0]
    } else {
        let denom = (count - 1) as f64;
        let max_idx = (total_photos - 1) as f64;
        (0..count)
            .map(|i| ((i as f64) * max_idx / denom).round() as usize)
            .collect()
    };

    Ok(SamplingPlan {
        sampled_indices,
        total_output_frames,
    })
}

pub fn blend_frames_50_50(prev: &[u8], curr: &[u8]) -> Result<Vec<u8>> {
    if prev.len() != curr.len() {
        return Err(AppError::InvalidInput(format!(
            "frame buffer length mismatch: {} vs {}",
            prev.len(),
            curr.len()
        )));
    }
    Ok(prev
        .iter()
        .zip(curr.iter())
        .map(|(&a, &b)| ((a as u16 + b as u16) / 2) as u8)
        .collect())
}

pub fn render_timelapse<F>(
    source_dir: impl AsRef<Path>,
    output_path: impl AsRef<Path>,
    config: &TimelapseConfig,
    progress_cb: F,
    cancel_flag: &AtomicBool,
) -> Result<TimelapseReport>
where
    F: Fn(usize, usize) + Send + Sync,
{
    validate_config(config)?;

    let source_dir = source_dir.as_ref();
    let output_path = output_path.as_ref();

    if !source_dir.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "source directory does not exist or is not a directory: {}",
            source_dir.display()
        )));
    }

    let ordered_files = resolve_ordered_filenames(source_dir)?;
    render_timelapse_from_list(
        source_dir,
        &ordered_files,
        output_path,
        config,
        progress_cb,
        cancel_flag,
    )
}

pub fn render_timelapse_from_list<F>(
    source_dir: impl AsRef<Path>,
    filenames: &[String],
    output_path: impl AsRef<Path>,
    config: &TimelapseConfig,
    progress_cb: F,
    cancel_flag: &AtomicBool,
) -> Result<TimelapseReport>
where
    F: Fn(usize, usize) + Send + Sync,
{
    validate_config(config)?;

    let source_dir = source_dir.as_ref();
    let output_path = output_path.as_ref();

    if !source_dir.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "source directory does not exist or is not a directory: {}",
            source_dir.display()
        )));
    }

    if filenames.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "no supported photos found in {}",
            source_dir.display()
        )));
    }

    for name in filenames {
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name.contains("..")
            || name.contains('\0')
        {
            return Err(AppError::InvalidInput(format!(
                "invalid filename in filtered list: '{name}'"
            )));
        }
    }

    let ordered_files = filenames;

    let plan = compute_sampling_plan(
        ordered_files.len(),
        config.duration_secs,
        config.fps,
        config.anti_flicker_fade,
    )?;

    if cancel_flag.load(Ordering::Relaxed) {
        return Ok(TimelapseReport {
            total_frames: plan.total_output_frames,
            rendered_frames: 0,
            cancelled: true,
        });
    }

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let size_arg = format!("{}x{}", config.width, config.height);
    let fps_arg = format!("{}", config.fps);
    let resolved_ffmpeg = resolve_ffmpeg_binary(&config.ffmpeg_bin, &default_ffmpeg_search_dirs());
    let mut child = Command::new(&resolved_ffmpeg)
        .args([
            "-y",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-video_size",
            &size_arg,
            "-framerate",
            &fps_arg,
            "-i",
            "pipe:0",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ])
        .arg(output_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            AppError::ExternalTool(format!(
                "failed to launch '{}': {e}. Please ensure ffmpeg is installed and on PATH.",
                resolved_ffmpeg.display()
            ))
        })?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| AppError::ExternalTool("failed to open ffmpeg stdin pipe".into()))?;

    let mut prev_frame: Option<Vec<u8>> = None;
    let mut rendered_frames = 0usize;
    let total_frames = plan.total_output_frames;

    for &idx in &plan.sampled_indices {
        if cancel_flag.load(Ordering::Relaxed) {
            break;
        }
        let path = source_dir.join(&ordered_files[idx]);
        let Ok(curr_frame) = decode_and_resize_rgb(&path, config.width, config.height) else {
            continue;
        };

        if config.anti_flicker_fade {
            if let Some(ref prev) = prev_frame {
                let blended = blend_frames_50_50(prev, &curr_frame)?;
                if stdin.write_all(&blended).is_err() {
                    break;
                }
                rendered_frames += 1;
                progress_cb(rendered_frames, total_frames);
            }
        }

        if stdin.write_all(&curr_frame).is_err() {
            break;
        }
        rendered_frames += 1;
        progress_cb(rendered_frames, total_frames);

        prev_frame = Some(curr_frame);
    }

    drop(stdin);

    if cancel_flag.load(Ordering::Relaxed) {
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_file(output_path);
        return Ok(TimelapseReport {
            total_frames,
            rendered_frames,
            cancelled: true,
        });
    }

    let output = child
        .wait_with_output()
        .map_err(|e| AppError::ExternalTool(format!("failed waiting for ffmpeg: {e}")))?;

    if rendered_frames == 0 {
        let _ = fs::remove_file(output_path);
        return Err(AppError::InvalidInput(
            "no valid frames could be decoded for timelapse".into(),
        ));
    }

    if !output.status.success() {
        let _ = fs::remove_file(output_path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::ExternalTool(format!(
            "ffmpeg exited with {}: {}",
            output.status,
            stderr.trim()
        )));
    }

    Ok(TimelapseReport {
        total_frames,
        rendered_frames,
        cancelled: false,
    })
}

fn validate_config(config: &TimelapseConfig) -> Result<()> {
    if !config.duration_secs.is_finite()
        || !config.fps.is_finite()
        || config.duration_secs <= 0.0
        || config.fps <= 0.0
    {
        return Err(AppError::InvalidInput(
            "duration_secs and fps must be positive finite numbers".into(),
        ));
    }
    if config.width < 2
        || config.height < 2
        || !config.width.is_multiple_of(2)
        || !config.height.is_multiple_of(2)
    {
        return Err(AppError::InvalidInput(format!(
            "video dimensions must be even integers >= 2, got {}x{}",
            config.width, config.height
        )));
    }
    Ok(())
}

fn resolve_ordered_filenames(source_dir: &Path) -> Result<Vec<String>> {
    let db_path = source_dir.join(CACHE_DB_NAME);
    if db_path.is_file() {
        if let Ok(conn) = open_cache_connection(&db_path) {
            if let Ok(mut stmt) =
                conn.prepare("SELECT filename FROM photos ORDER BY date_taken ASC, filename ASC")
            {
                if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                    let db_files: Vec<String> = rows.filter_map(|r| r.ok()).collect();
                    if !db_files.is_empty() {
                        return Ok(db_files);
                    }
                }
            }
        }
    }
    discover_supported_images(source_dir)
}

fn decode_and_resize_rgb(path: &Path, target_w: u32, target_h: u32) -> Result<Vec<u8>> {
    let img = ImageReader::open(path)?
        .with_guessed_format()?
        .decode()
        .map_err(|e| AppError::InvalidInput(format!("decode error: {e}")))?;
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w == target_w && h == target_h {
        return Ok(rgb.into_raw());
    }

    let src = FirImage::from_vec_u8(w, h, rgb.into_raw(), PixelType::U8x3)
        .map_err(|e| AppError::InvalidInput(format!("resize src error: {e}")))?;
    let mut dst = FirImage::new(target_w, target_h, PixelType::U8x3);
    let mut resizer = Resizer::new();
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(
        fast_image_resize::FilterType::Lanczos3,
    ));
    resizer
        .resize(&src, &mut dst, Some(&opts))
        .map_err(|e| AppError::InvalidInput(format!("resize error: {e}")))?;
    Ok(dst.into_vec())
}
