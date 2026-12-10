use std::collections::HashSet;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

use chrono::{DateTime, Local, NaiveDateTime};
use exif::{In, Reader as ExifReader, Tag, Value};
use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageReader};
use rayon::prelude::*;
use rusqlite::{params, Connection};

use crate::error::{AppError, Result};

pub const CACHE_DB_NAME: &str = "herolapse_studio_cache.db";
pub const SUPPORTED_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "tiff", "bmp"];

const BATCH_SIZE: usize = 200;
const CHANNEL_BOUND: usize = 256;
const THUMB_HEIGHT: u32 = 300;
const THUMB_JPEG_QUALITY: u8 = 75;
const SHARPNESS_MAX_DIM: f64 = 500.0;

#[derive(Debug, Clone, PartialEq)]
pub struct PhotoRecord {
    pub filename: String,
    pub date_taken: String,
    pub iso: Option<i64>,
    pub aperture: Option<f64>,
    pub shutter: Option<f64>,
    pub ev100: Option<f64>,
    pub sharpness_score: f64,
    pub thumbnail: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanReport {
    pub total_files: usize,
    pub newly_indexed: usize,
    pub skipped_cached: usize,
    pub cancelled: bool,
}

pub struct PhotoIndexer {
    source_dir: PathBuf,
    db_path: PathBuf,
}

impl PhotoIndexer {
    pub fn new(source_dir: impl AsRef<Path>) -> Result<Self> {
        let source_dir = source_dir.as_ref().to_path_buf();
        if !source_dir.is_dir() {
            return Err(AppError::InvalidInput(format!(
                "source directory does not exist or is not a directory: {}",
                source_dir.display()
            )));
        }
        let db_path = source_dir.join(CACHE_DB_NAME);
        let indexer = Self {
            source_dir,
            db_path,
        };
        indexer.init_db()?;
        Ok(indexer)
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn source_dir(&self) -> &Path {
        &self.source_dir
    }

    pub fn total_count(&self) -> Result<usize> {
        let conn = open_cache_connection(&self.db_path)?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM photos", [], |r| r.get(0))
            .map_err(|e| AppError::InvalidInput(format!("SQLite count error: {e}")))?;
        Ok(count.max(0) as usize)
    }

    fn init_db(&self) -> Result<()> {
        let conn = open_cache_connection(&self.db_path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS photos (
                filename TEXT PRIMARY KEY,
                date_taken TEXT,
                iso INTEGER,
                aperture REAL,
                shutter REAL,
                ev100 REAL,
                sharpness_score REAL,
                thumbnail BLOB
            );",
        )
        .map_err(|e| AppError::InvalidInput(format!("SQLite schema error: {e}")))?;

        // Migrate legacy tables missing the thumbnail column
        let mut has_thumbnail = false;
        {
            let mut stmt = conn
                .prepare("PRAGMA table_info(photos)")
                .map_err(|e| AppError::InvalidInput(format!("SQLite pragma error: {e}")))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(|e| AppError::InvalidInput(format!("SQLite pragma query error: {e}")))?;
            for col in rows.flatten() {
                if col == "thumbnail" {
                    has_thumbnail = true;
                    break;
                }
            }
        }
        if !has_thumbnail {
            conn.execute("ALTER TABLE photos ADD COLUMN thumbnail BLOB", [])
                .map_err(|e| AppError::InvalidInput(format!("SQLite migration error: {e}")))?;
        }

        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_date ON photos(date_taken);
             CREATE INDEX IF NOT EXISTS idx_ev ON photos(ev100);
             CREATE INDEX IF NOT EXISTS idx_sharpness ON photos(sharpness_score);",
        )
        .map_err(|e| AppError::InvalidInput(format!("SQLite index error: {e}")))?;

        Ok(())
    }

    pub fn scan_directory<F>(
        &self,
        progress_cb: F,
        cancel_flag: &AtomicBool,
    ) -> Result<ScanReport>
    where
        F: Fn(usize, usize) + Send + Sync,
    {
        let all_files = discover_supported_images(&self.source_dir)?;
        let total_files = all_files.len();

        let cached_files: HashSet<String> = {
            let conn = open_cache_connection(&self.db_path)?;
            let mut stmt = conn
                .prepare(
                    "SELECT filename FROM photos WHERE thumbnail IS NOT NULL AND length(thumbnail) > 0",
                )
                .map_err(|e| AppError::InvalidInput(format!("SQLite query error: {e}")))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| AppError::InvalidInput(format!("SQLite query map error: {e}")))?;
            rows.filter_map(|r| r.ok()).collect()
        };

        let to_scan: Vec<String> = all_files
            .into_iter()
            .filter(|f| !cached_files.contains(f))
            .collect();

        let skipped_cached = total_files - to_scan.len();

        if to_scan.is_empty() {
            progress_cb(total_files, total_files);
            return Ok(ScanReport {
                total_files,
                newly_indexed: 0,
                skipped_cached,
                cancelled: false,
            });
        }

        if cancel_flag.load(Ordering::Relaxed) {
            return Ok(ScanReport {
                total_files,
                newly_indexed: 0,
                skipped_cached,
                cancelled: true,
            });
        }

        let db_path = self.db_path.clone();
        let source_dir = self.source_dir.clone();
        let (tx, rx) = mpsc::sync_channel::<PhotoRecord>(CHANNEL_BOUND);

        // Single dedicated SQLite writer thread + parallel rayon producers via thread::scope
        let mut newly_indexed = 0usize;
        let writer_result: Result<usize> = thread::scope(|scope| {
            let progress_ref = &progress_cb;
            let writer_handle = scope.spawn(move || -> Result<usize> {
                let mut conn = open_cache_connection(&db_path)?;
                let mut batch: Vec<PhotoRecord> = Vec::with_capacity(BATCH_SIZE);
                let mut written = 0usize;

                while let Ok(rec) = rx.recv() {
                    batch.push(rec);
                    written += 1;

                    if batch.len() >= BATCH_SIZE {
                        flush_batch(&mut conn, &batch)?;
                        batch.clear();
                    }

                    if written.is_multiple_of(10) {
                        progress_ref(skipped_cached + written, total_files);
                    }
                }

                if !batch.is_empty() {
                    flush_batch(&mut conn, &batch)?;
                }

                progress_ref(skipped_cached + written, total_files);
                Ok(written)
            });

            to_scan.par_iter().for_each_with(tx, |sender, filename| {
                if cancel_flag.load(Ordering::Relaxed) {
                    return;
                }
                let record = extract_photo_record(&source_dir, filename);
                let _ = sender.send(record);
            });

            writer_handle
                .join()
                .map_err(|_| AppError::InvalidInput("SQLite writer thread panicked".into()))?
        });

        newly_indexed += writer_result?;
        let cancelled = cancel_flag.load(Ordering::Relaxed);

        Ok(ScanReport {
            total_files,
            newly_indexed,
            skipped_cached,
            cancelled,
        })
    }
}

pub fn open_cache_connection(db_path: &Path) -> Result<Connection> {
    let conn = Connection::open(db_path)
        .map_err(|e| AppError::InvalidInput(format!("SQLite open error: {e}")))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;",
    )
    .map_err(|e| AppError::InvalidInput(format!("SQLite pragma error: {e}")))?;
    Ok(conn)
}

pub fn is_supported_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            SUPPORTED_EXTENSIONS.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

pub fn discover_supported_images(dir: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() && is_supported_image_path(&path) {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                files.push(name.to_string());
            }
        }
    }
    files.sort();
    Ok(files)
}

pub fn compute_ev100(aperture: f64, shutter: f64, iso: i64) -> Option<f64> {
    if !aperture.is_finite() || !shutter.is_finite() || aperture <= 0.0 || shutter <= 0.0 || iso <= 0
    {
        return None;
    }
    let ev = (aperture * aperture / shutter).log2() - (iso as f64 / 100.0).log2();
    if !ev.is_finite() {
        return None;
    }
    Some((ev * 100.0).round() / 100.0)
}

pub fn compute_sharpness_and_thumbnail(path: &Path) -> Result<(f64, Vec<u8>)> {
    let img = ImageReader::open(path)?
        .with_guessed_format()?
        .decode()
        .map_err(|e| AppError::InvalidInput(format!("image decode error: {e}")))?;

    let sharpness = compute_laplacian_variance(&img);
    let thumbnail = encode_thumbnail_jpeg(&img)?;
    Ok((sharpness, thumbnail))
}

fn compute_laplacian_variance(img: &DynamicImage) -> f64 {
    let gray = img.to_luma8();
    let (w, h) = gray.dimensions();
    if w == 0 || h == 0 {
        return 0.0;
    }

    let scale = (SHARPNESS_MAX_DIM / w as f64).min(SHARPNESS_MAX_DIM / h as f64);
    let dst_w = ((w as f64 * scale) as u32).max(1);
    let dst_h = ((h as f64 * scale) as u32).max(1);

    let resized_buf: Vec<u8> = if dst_w == w && dst_h == h {
        gray.into_raw()
    } else if let Ok(src) = FirImage::from_vec_u8(w, h, gray.into_raw(), PixelType::U8) {
        let mut dst = FirImage::new(dst_w, dst_h, PixelType::U8);
        let mut resizer = Resizer::new();
        let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(
            fast_image_resize::FilterType::Box,
        ));
        if resizer.resize(&src, &mut dst, Some(&opts)).is_ok() {
            dst.into_vec()
        } else {
            return 0.0;
        }
    } else {
        return 0.0;
    };

    let iw = dst_w as isize;
    let ih = dst_h as isize;
    let n = (dst_w as usize) * (dst_h as usize);
    if n == 0 {
        return 0.0;
    }

    let get_px = |x: isize, y: isize| -> f64 {
        let cx = x.clamp(0, iw - 1) as usize;
        let cy = y.clamp(0, ih - 1) as usize;
        resized_buf[cy * (dst_w as usize) + cx] as f64
    };

    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;

    for y in 0..ih {
        for x in 0..iw {
            let lap = get_px(x, y - 1)
                + get_px(x, y + 1)
                + get_px(x - 1, y)
                + get_px(x + 1, y)
                - 4.0 * get_px(x, y);
            sum += lap;
            sum_sq += lap * lap;
        }
    }

    let mean = sum / (n as f64);
    let var = (sum_sq / (n as f64)) - (mean * mean);
    var.max(0.0)
}

fn encode_thumbnail_jpeg(img: &DynamicImage) -> Result<Vec<u8>> {
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w == 0 || h == 0 {
        return Ok(Vec::new());
    }

    let target_h = THUMB_HEIGHT;
    let target_w = ((w as f64) * (target_h as f64 / h as f64)) as u32;
    let target_w = target_w.max(1);

    let thumb_rgb = if target_w == w && target_h == h {
        rgb.into_raw()
    } else {
        let src = FirImage::from_vec_u8(w, h, rgb.into_raw(), PixelType::U8x3)
            .map_err(|e| AppError::InvalidInput(format!("thumbnail src error: {e}")))?;
        let mut dst = FirImage::new(target_w, target_h, PixelType::U8x3);
        let mut resizer = Resizer::new();
        let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(
            fast_image_resize::FilterType::Box,
        ));
        resizer
            .resize(&src, &mut dst, Some(&opts))
            .map_err(|e| AppError::InvalidInput(format!("thumbnail resize error: {e}")))?;
        dst.into_vec()
    };

    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, THUMB_JPEG_QUALITY);
    encoder
        .encode(&thumb_rgb, target_w, target_h, image::ExtendedColorType::Rgb8)
        .map_err(|e| AppError::InvalidInput(format!("thumbnail encode error: {e}")))?;
    Ok(out)
}

fn extract_photo_record(source_dir: &Path, filename: &str) -> PhotoRecord {
    let filepath = source_dir.join(filename);
    let (sharpness_score, thumbnail) =
        compute_sharpness_and_thumbnail(&filepath).unwrap_or((0.0, Vec::new()));

    let (date_taken, iso, aperture, shutter) = extract_exif_fields(&filepath);
    let ev100 = match (aperture, shutter, iso) {
        (Some(ap), Some(sh), Some(i)) => compute_ev100(ap, sh, i),
        _ => None,
    };

    PhotoRecord {
        filename: filename.to_string(),
        date_taken,
        iso,
        aperture,
        shutter,
        ev100,
        sharpness_score,
        thumbnail,
    }
}

fn extract_exif_fields(filepath: &Path) -> (String, Option<i64>, Option<f64>, Option<f64>) {
    let mut date_taken: Option<String> = None;
    let mut iso: Option<i64> = None;
    let mut aperture: Option<f64> = None;
    let mut shutter: Option<f64> = None;

    if let Ok(file) = File::open(filepath) {
        let mut reader = BufReader::new(file);
        if let Ok(exif) = ExifReader::new().read_from_container(&mut reader) {
            if let Some(field) = exif.get_field(Tag::DateTimeOriginal, In::PRIMARY) {
                let raw = field.display_value().to_string();
                let cleaned = raw.trim().trim_matches('"');
                if let Ok(dt) = NaiveDateTime::parse_from_str(cleaned, "%Y-%m-%d %H:%M:%S")
                    .or_else(|_| NaiveDateTime::parse_from_str(cleaned, "%Y:%m:%d %H:%M:%S"))
                {
                    date_taken = Some(dt.format("%Y-%m-%d %H:%M:%S").to_string());
                }
            }

            if let Some(field) = exif.get_field(Tag::PhotographicSensitivity, In::PRIMARY) {
                if let Some(v) = field.value.get_uint(0) {
                    iso = Some(v as i64);
                }
            }

            if let Some(field) = exif.get_field(Tag::FNumber, In::PRIMARY) {
                aperture = exif_value_to_f64(&field.value);
            }

            if let Some(field) = exif.get_field(Tag::ExposureTime, In::PRIMARY) {
                shutter = exif_value_to_f64(&field.value);
            }
        }
    }

    let final_date = date_taken.unwrap_or_else(|| mtime_formatted(filepath));
    (final_date, iso, aperture, shutter)
}

fn exif_value_to_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Rational(v) if !v.is_empty() => {
            let r = v[0];
            if r.denom != 0 {
                Some(r.num as f64 / r.denom as f64)
            } else {
                None
            }
        }
        Value::SRational(v) if !v.is_empty() => {
            let r = v[0];
            if r.denom != 0 {
                Some(r.num as f64 / r.denom as f64)
            } else {
                None
            }
        }
        Value::Float(v) if !v.is_empty() => Some(v[0] as f64),
        Value::Double(v) if !v.is_empty() => Some(v[0]),
        _ => None,
    }
}

pub fn mtime_formatted(filepath: &Path) -> String {
    if let Ok(meta) = fs::metadata(filepath) {
        if let Ok(modified) = meta.modified() {
            let dt: DateTime<Local> = modified.into();
            return dt.format("%Y-%m-%d %H:%M:%S").to_string();
        }
    }
    "1970-01-01 00:00:00".to_string()
}

fn flush_batch(conn: &mut Connection, batch: &[PhotoRecord]) -> Result<()> {
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| AppError::InvalidInput(format!("SQLite tx error: {e}")))?;
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR REPLACE INTO photos
                 (filename, date_taken, iso, aperture, shutter, ev100, sharpness_score, thumbnail)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .map_err(|e| AppError::InvalidInput(format!("SQLite prepare error: {e}")))?;

        for rec in batch {
            stmt.execute(params![
                rec.filename,
                rec.date_taken,
                rec.iso,
                rec.aperture,
                rec.shutter,
                rec.ev100,
                rec.sharpness_score,
                rec.thumbnail,
            ])
            .map_err(|e| AppError::InvalidInput(format!("SQLite insert error: {e}")))?;
        }
    }
    tx.commit()
        .map_err(|e| AppError::InvalidInput(format!("SQLite commit error: {e}")))?;
    Ok(())
}
