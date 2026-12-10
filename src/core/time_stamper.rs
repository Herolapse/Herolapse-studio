use std::fs;
use std::io::{BufReader, Cursor};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use chrono::NaiveDateTime;
use exif::{In, Reader as ExifReader, Tag};
use image::codecs::jpeg::JpegEncoder;
use image::{Rgb, RgbImage};
use rayon::prelude::*;

use crate::error::{AppError, Result};

#[derive(Debug, Clone, PartialEq)]
pub enum WatermarkPosition {
    /// Normalized top-left coordinates in [0.0, 1.0], clamped so text stays in-bounds.
    Normalized { x_pct: f32, y_pct: f32 },
    /// Exact pixel top-left coordinates.
    Absolute { x: i32, y: i32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct WatermarkConfig {
    pub position: WatermarkPosition,
    pub font_size_px: Option<f32>,
    pub color_rgb: [u8; 3],
    pub jpeg_quality: u8,
}

impl Default for WatermarkConfig {
    fn default() -> Self {
        Self {
            position: WatermarkPosition::Normalized {
                x_pct: 0.75,
                y_pct: 0.85,
            },
            font_size_px: None,
            color_rgb: [255, 0, 0],
            jpeg_quality: 95,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StampReport {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub cancelled: bool,
}

pub fn format_exif_timestamp(raw: &str) -> Result<String> {
    let cleaned = raw.trim().trim_matches('"');
    let dt = NaiveDateTime::parse_from_str(cleaned, "%Y:%m:%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(cleaned, "%Y-%m-%d %H:%M:%S"))
        .map_err(|_| AppError::InvalidInput(format!("invalid EXIF timestamp: '{raw}'")))?;
    Ok(dt.format("%Y/%m/%d\n%H:%M:%S").to_string())
}

pub fn resolve_timestamp_origin(
    img_w: u32,
    img_h: u32,
    text_w: u32,
    text_h: u32,
    position: &WatermarkPosition,
) -> (i32, i32) {
    match position {
        WatermarkPosition::Normalized { x_pct, y_pct } => {
            let max_x = img_w.saturating_sub(text_w) as f32;
            let max_y = img_h.saturating_sub(text_h) as f32;
            let raw_x = (*x_pct * img_w as f32).round();
            let raw_y = (*y_pct * img_h as f32).round();
            let clamped_x = raw_x.clamp(0.0, max_x) as i32;
            let clamped_y = raw_y.clamp(0.0, max_y) as i32;
            (clamped_x, clamped_y)
        }
        WatermarkPosition::Absolute { x, y } => (*x, *y),
    }
}

pub fn stamp_single_image(
    input_path: &Path,
    output_path: &Path,
    config: &WatermarkConfig,
) -> Result<bool> {
    validate_config(config)?;

    let raw_bytes = match fs::read(input_path) {
        Ok(b) => b,
        Err(_) => return Ok(false),
    };

    let Some(exif_app1) = extract_exif_app1_segment(&raw_bytes) else {
        return Ok(false);
    };

    let Some(date_raw) = read_date_time_original_from_bytes(&raw_bytes) else {
        return Ok(false);
    };

    let Ok(formatted) = format_exif_timestamp(&date_raw) else {
        return Ok(false);
    };

    let Ok(dyn_img) = image::load_from_memory(&raw_bytes) else {
        return Ok(false);
    };
    let mut rgb = dyn_img.to_rgb8();
    let (img_w, img_h) = rgb.dimensions();

    let font_px = config
        .font_size_px
        .unwrap_or_else(|| (img_h as f32 * 0.045).max(12.0));
    let scale = (font_px / 7.0).round().max(1.0) as u32;

    let lines: Vec<&str> = formatted.lines().collect();
    let (text_w, text_h) = measure_bitmap_lines(&lines, scale);
    let (origin_x, origin_y) =
        resolve_timestamp_origin(img_w, img_h, text_w, text_h, &config.position);

    draw_bitmap_lines(
        &mut rgb,
        &lines,
        origin_x,
        origin_y,
        scale,
        Rgb(config.color_rgb),
    );

    let mut encoded = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut encoded, config.jpeg_quality);
    if encoder
        .encode(&rgb, img_w, img_h, image::ExtendedColorType::Rgb8)
        .is_err()
    {
        return Ok(false);
    }

    let with_exif = inject_exif_app1_segment(&encoded, &exif_app1);
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(output_path, with_exif)?;
    Ok(true)
}

pub fn stamp_directory<F>(
    input_dir: impl AsRef<Path>,
    output_dir: impl AsRef<Path>,
    config: &WatermarkConfig,
    progress_cb: F,
    cancel_flag: &AtomicBool,
) -> Result<StampReport>
where
    F: Fn(usize, usize, &str, bool) + Send + Sync,
{
    validate_config(config)?;

    let input_dir = input_dir.as_ref();
    let output_dir = output_dir.as_ref();

    if !input_dir.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "input directory does not exist or is not a directory: {}",
            input_dir.display()
        )));
    }

    if paths_refer_to_same_dir(input_dir, output_dir) {
        return Err(AppError::InvalidInput(
            "input_dir and output_dir must be different directories".into(),
        ));
    }

    fs::create_dir_all(output_dir)?;

    let mut files: Vec<String> = Vec::new();
    for entry in fs::read_dir(input_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() && is_jpeg_path(&path) {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                files.push(name.to_string());
            }
        }
    }
    files.sort();

    let total = files.len();
    if total == 0 {
        return Ok(StampReport {
            total: 0,
            succeeded: 0,
            failed: 0,
            cancelled: false,
        });
    }

    if cancel_flag.load(Ordering::Relaxed) {
        return Ok(StampReport {
            total,
            succeeded: 0,
            failed: 0,
            cancelled: true,
        });
    }

    let succeeded = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);

    files.par_iter().for_each(|filename| {
        if cancel_flag.load(Ordering::Relaxed) {
            return;
        }
        let in_path = input_dir.join(filename);
        let out_path = output_dir.join(filename);
        let ok = stamp_single_image(&in_path, &out_path, config).unwrap_or(false);
        if ok {
            succeeded.fetch_add(1, Ordering::Relaxed);
        } else {
            failed.fetch_add(1, Ordering::Relaxed);
        }
        let completed = done.fetch_add(1, Ordering::Relaxed) + 1;
        progress_cb(completed, total, filename, ok);
    });

    Ok(StampReport {
        total,
        succeeded: succeeded.load(Ordering::Relaxed),
        failed: failed.load(Ordering::Relaxed),
        cancelled: cancel_flag.load(Ordering::Relaxed),
    })
}

fn validate_config(config: &WatermarkConfig) -> Result<()> {
    if config.jpeg_quality == 0 || config.jpeg_quality > 100 {
        return Err(AppError::InvalidInput(format!(
            "jpeg_quality must be in 1..=100, got {}",
            config.jpeg_quality
        )));
    }
    if let Some(size) = config.font_size_px {
        if !size.is_finite() || size <= 0.0 {
            return Err(AppError::InvalidInput(format!(
                "font_size_px must be positive and finite, got {size}"
            )));
        }
    }
    if let WatermarkPosition::Normalized { x_pct, y_pct } = config.position {
        if !x_pct.is_finite()
            || !y_pct.is_finite()
            || !(0.0..=1.0).contains(&x_pct)
            || !(0.0..=1.0).contains(&y_pct)
        {
            return Err(AppError::InvalidInput(format!(
                "normalized coordinates must be in [0.0, 1.0], got ({x_pct}, {y_pct})"
            )));
        }
    }
    Ok(())
}

fn is_jpeg_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
        .unwrap_or(false)
}

fn paths_refer_to_same_dir(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn read_date_time_original_from_bytes(jpeg_bytes: &[u8]) -> Option<String> {
    let mut reader = BufReader::new(Cursor::new(jpeg_bytes));
    let exif = ExifReader::new().read_from_container(&mut reader).ok()?;
    let field = exif.get_field(Tag::DateTimeOriginal, In::PRIMARY)?;
    Some(field.display_value().to_string())
}

fn extract_exif_app1_segment(jpeg_bytes: &[u8]) -> Option<Vec<u8>> {
    if jpeg_bytes.len() < 4 || jpeg_bytes[0] != 0xFF || jpeg_bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < jpeg_bytes.len() {
        if jpeg_bytes[i] != 0xFF {
            break;
        }
        while i < jpeg_bytes.len() && jpeg_bytes[i] == 0xFF {
            i += 1;
        }
        if i >= jpeg_bytes.len() {
            break;
        }
        let marker = jpeg_bytes[i];
        i += 1;
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
            continue;
        }
        if i + 2 > jpeg_bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([jpeg_bytes[i], jpeg_bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > jpeg_bytes.len() {
            break;
        }
        let payload = &jpeg_bytes[i + 2..i + seg_len];
        if marker == 0xE1 && payload.starts_with(b"Exif\0\0") {
            let mut seg = Vec::with_capacity(2 + seg_len);
            seg.push(0xFF);
            seg.push(0xE1);
            seg.extend_from_slice(&jpeg_bytes[i..i + seg_len]);
            return Some(seg);
        }
        i += seg_len;
    }
    None
}

fn inject_exif_app1_segment(encoded_jpeg: &[u8], exif_app1: &[u8]) -> Vec<u8> {
    if encoded_jpeg.len() < 2 || encoded_jpeg[0] != 0xFF || encoded_jpeg[1] != 0xD8 {
        return encoded_jpeg.to_vec();
    }
    let mut out = Vec::with_capacity(encoded_jpeg.len() + exif_app1.len());
    out.extend_from_slice(&encoded_jpeg[0..2]);
    out.extend_from_slice(exif_app1);
    out.extend_from_slice(&encoded_jpeg[2..]);
    out
}

/// 5x7 crisp bitmap glyphs for timestamp characters (`0-9`, `/`, `:`, `-`, space).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        _ => [0; 7],
    }
}

fn measure_bitmap_lines(lines: &[&str], scale: u32) -> (u32, u32) {
    let char_advance = 6 * scale;
    let line_height = 7 * scale;
    let line_gap = 2 * scale;

    let max_chars = lines.iter().map(|l| l.chars().count() as u32).max().unwrap_or(0);
    let width = if max_chars == 0 {
        0
    } else {
        max_chars * char_advance - scale
    };
    let height = if lines.is_empty() {
        0
    } else {
        (lines.len() as u32) * line_height + (lines.len() as u32 - 1) * line_gap
    };
    (width, height)
}

fn draw_bitmap_lines(
    img: &mut RgbImage,
    lines: &[&str],
    origin_x: i32,
    origin_y: i32,
    scale: u32,
    color: Rgb<u8>,
) {
    let (img_w, img_h) = img.dimensions();
    let char_advance = (6 * scale) as i32;
    let line_step = (9 * scale) as i32;

    for (line_idx, line) in lines.iter().enumerate() {
        let base_y = origin_y + (line_idx as i32) * line_step;
        for (char_idx, ch) in line.chars().enumerate() {
            let base_x = origin_x + (char_idx as i32) * char_advance;
            let glyph = glyph_5x7(ch);
            for (row, &bits) in glyph.iter().enumerate() {
                for col in 0..5u32 {
                    if (bits & (1 << (4 - col))) != 0 {
                        for sy in 0..scale {
                            for sx in 0..scale {
                                let px = base_x + (col * scale + sx) as i32;
                                let py = base_y + (row as u32 * scale + sy) as i32;
                                if px >= 0 && py >= 0 && (px as u32) < img_w && (py as u32) < img_h
                                {
                                    img.put_pixel(px as u32, py as u32, color);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
