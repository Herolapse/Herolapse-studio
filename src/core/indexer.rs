use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};
use std::thread;

use chrono::{DateTime, Local, NaiveDateTime};
use exif::{In, Reader as ExifReader, Tag, Value};
use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::codecs::jpeg::JpegEncoder;
use rusqlite::{params, Connection};

use crate::error::{AppError, Result};

pub const CACHE_DB_NAME: &str = "herolapse_studio_cache.db";
pub const SUPPORTED_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "tiff", "bmp"];
pub const FAST_NAS_HEADER_BYTES: usize = 65_536;

const DB_CHANNEL_BOUND: usize = 256;
const THUMB_HEIGHT: u32 = 300;
const THUMB_JPEG_QUALITY: u8 = 75;
const SHARPNESS_MAX_DIM: f64 = 500.0;

thread_local! {
    static TL_RESIZER: RefCell<Resizer> = RefCell::new(Resizer::new());
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanOptions {
    pub io_workers: usize,
    pub io_queue_bound: usize,
    pub db_batch_size: usize,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            io_workers: 4,
            io_queue_bound: 64,
            db_batch_size: 500,
        }
    }
}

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

struct RawPhoto {
    filename: String,
    bytes: Option<Vec<u8>>,
    embedded_thumb: Option<Vec<u8>>,
    mtime: String,
}

pub struct PhotoIndexer {
    source_dir: PathBuf,
    db_path: PathBuf,
    fast_nas_mode: bool,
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
            fast_nas_mode: false,
        };
        indexer.init_db()?;
        Ok(indexer)
    }

    pub fn with_fast_nas_mode(mut self, enabled: bool) -> Self {
        self.fast_nas_mode = enabled;
        self
    }

    pub fn set_fast_nas_mode(&mut self, enabled: bool) {
        self.fast_nas_mode = enabled;
    }

    pub fn fast_nas_mode(&self) -> bool {
        self.fast_nas_mode
    }

    pub fn prune_missing_files(&self) -> Result<usize> {
        let disk_files: HashSet<String> = discover_supported_images(&self.source_dir)?
            .into_iter()
            .collect();
        let mut conn = open_cache_connection(&self.db_path)?;
        let stale: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT filename FROM photos")
                .map_err(|e| AppError::InvalidInput(format!("SQLite prune query error: {e}")))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| AppError::InvalidInput(format!("SQLite prune map error: {e}")))?;
            rows.filter_map(|r| r.ok())
                .filter(|name| !disk_files.contains(name))
                .collect()
        };
        if stale.is_empty() {
            return Ok(0);
        }
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| AppError::InvalidInput(format!("SQLite prune tx error: {e}")))?;
        {
            let mut del = tx
                .prepare_cached("DELETE FROM photos WHERE filename = ?1")
                .map_err(|e| AppError::InvalidInput(format!("SQLite prune del error: {e}")))?;
            for name in &stale {
                del.execute(params![name])
                    .map_err(|e| AppError::InvalidInput(format!("SQLite prune exec error: {e}")))?;
            }
        }
        tx.commit()
            .map_err(|e| AppError::InvalidInput(format!("SQLite prune commit error: {e}")))?;
        Ok(stale.len())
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
                thumbnail BLOB,
                excluded INTEGER NOT NULL DEFAULT 0
            );",
        )
        .map_err(|e| AppError::InvalidInput(format!("SQLite schema error: {e}")))?;

        let mut has_thumbnail = false;
        let mut has_excluded = false;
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
                } else if col == "excluded" {
                    has_excluded = true;
                }
            }
        }
        if !has_thumbnail {
            conn.execute("ALTER TABLE photos ADD COLUMN thumbnail BLOB", [])
                .map_err(|e| AppError::InvalidInput(format!("SQLite migration error: {e}")))?;
        }
        if !has_excluded {
            conn.execute(
                "ALTER TABLE photos ADD COLUMN excluded INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| AppError::InvalidInput(format!("SQLite excluded migration error: {e}")))?;
        }

        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_date ON photos(date_taken);
             CREATE INDEX IF NOT EXISTS idx_ev ON photos(ev100);
             CREATE INDEX IF NOT EXISTS idx_sharpness ON photos(sharpness_score);
             CREATE INDEX IF NOT EXISTS idx_excluded ON photos(excluded);",
        )
        .map_err(|e| AppError::InvalidInput(format!("SQLite index error: {e}")))?;

        Ok(())
    }

    pub fn scan_directory<F>(&self, progress_cb: F, cancel_flag: &AtomicBool) -> Result<ScanReport>
    where
        F: Fn(usize, usize) + Send + Sync,
    {
        self.scan_directory_with_options(&ScanOptions::default(), progress_cb, cancel_flag)
    }

    pub fn scan_directory_with_options<F>(
        &self,
        options: &ScanOptions,
        progress_cb: F,
        cancel_flag: &AtomicBool,
    ) -> Result<ScanReport>
    where
        F: Fn(usize, usize) + Send + Sync,
    {
        if options.io_workers == 0 || options.io_queue_bound == 0 || options.db_batch_size == 0 {
            return Err(AppError::InvalidInput(
                "ScanOptions io_workers, io_queue_bound, and db_batch_size must all be >= 1".into(),
            ));
        }

        let _ = self.prune_missing_files()?;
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

        let db_path = &self.db_path;
        let source_dir = &self.source_dir;
        let batch_size = options.db_batch_size;
        let io_workers = options.io_workers.min(to_scan.len()).max(1);
        let cpu_workers = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(to_scan.len())
            .max(1);

        let (io_tx, io_rx) = mpsc::sync_channel::<RawPhoto>(options.io_queue_bound);
        let io_rx_shared = Mutex::new(io_rx);
        let (db_tx, db_rx) = mpsc::sync_channel::<PhotoRecord>(DB_CHANNEL_BOUND);
        let next_idx = AtomicUsize::new(0);

        let newly_indexed: usize = thread::scope(|scope| -> Result<usize> {
            let progress_ref = &progress_cb;

            // Stage 3: Dedicated SQLite WAL Writer
            let writer_handle = scope.spawn(move || -> Result<usize> {
                let mut conn = open_cache_connection(db_path)?;
                let mut batch: Vec<PhotoRecord> = Vec::with_capacity(batch_size);
                let mut written = 0usize;

                while let Ok(rec) = db_rx.recv() {
                    batch.push(rec);
                    written += 1;

                    if batch.len() >= batch_size {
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

            // Stage 2: CPU Decode / EXIF / Sharpness / Thumbnail Workers
            let mut cpu_handles = Vec::with_capacity(cpu_workers);
            for _ in 0..cpu_workers {
                let tx = db_tx.clone();
                let rx_ref = &io_rx_shared;
                cpu_handles.push(scope.spawn(move || loop {
                    if cancel_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let item = {
                        let guard = rx_ref.lock().unwrap();
                        guard.recv().ok()
                    };
                    let Some(raw) = item else {
                        break;
                    };
                    if cancel_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let record = process_raw_photo(raw);
                    if tx.send(record).is_err() {
                        break;
                    }
                }));
            }
            drop(db_tx);

            // Stage 1: Bounded I/O Intake Workers (64KB partial read in Fast NAS Mode, single full read otherwise)
            let to_scan_ref = &to_scan;
            let next_idx_ref = &next_idx;
            let fast_nas = self.fast_nas_mode;
            let mut io_handles = Vec::with_capacity(io_workers);
            for _ in 0..io_workers {
                let tx = io_tx.clone();
                io_handles.push(scope.spawn(move || loop {
                    if cancel_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let idx = next_idx_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= to_scan_ref.len() {
                        break;
                    }
                    let filename = &to_scan_ref[idx];
                    let path = source_dir.join(filename);
                    let mtime = mtime_formatted(&path);

                    let (bytes, embedded_thumb) = if fast_nas && is_jpeg_extension(&path) {
                        if let Some(header) = read_header_bytes(&path, FAST_NAS_HEADER_BYTES) {
                            if let Some(thumb) = extract_embedded_exif_thumbnail(&header) {
                                (Some(header), Some(thumb))
                            } else {
                                (fs::read(&path).ok(), None)
                            }
                        } else {
                            (None, None)
                        }
                    } else {
                        (fs::read(&path).ok(), None)
                    };

                    if tx
                        .send(RawPhoto {
                            filename: filename.clone(),
                            bytes,
                            embedded_thumb,
                            mtime,
                        })
                        .is_err()
                    {
                        break;
                    }
                }));
            }
            drop(io_tx);

            for h in io_handles {
                let _ = h.join();
            }
            for h in cpu_handles {
                let _ = h.join();
            }

            writer_handle
                .join()
                .map_err(|_| AppError::InvalidInput("SQLite writer thread panicked".into()))?
        })?;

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
         PRAGMA cache_size = -64000;
         PRAGMA temp_store = MEMORY;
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
    if !aperture.is_finite()
        || !shutter.is_finite()
        || aperture <= 0.0
        || shutter <= 0.0
        || iso <= 0
    {
        return None;
    }
    let ev = (aperture * aperture / shutter).log2() - (iso as f64 / 100.0).log2();
    if !ev.is_finite() {
        return None;
    }
    Some((ev * 100.0).round() / 100.0)
}

pub fn format_scan_throughput(newly_done: usize, remaining: usize, elapsed_secs: f64) -> String {
    if newly_done == 0 || !elapsed_secs.is_finite() || elapsed_secs <= 0.0 {
        return String::new();
    }
    let rate = newly_done as f64 / elapsed_secs;
    if !rate.is_finite() || rate <= 0.0 {
        return String::new();
    }
    let rate_rounded = rate.round().max(1.0) as u64;
    if remaining == 0 {
        return format!("{rate_rounded}/s");
    }
    let eta_secs = (remaining as f64 / rate).round() as u64;
    let eta_str = if eta_secs >= 3600 {
        format!("{}h {}m", eta_secs / 3600, (eta_secs % 3600) / 60)
    } else if eta_secs >= 60 {
        format!("{}m {}s", eta_secs / 60, eta_secs % 60)
    } else {
        format!("{eta_secs}s")
    };
    format!("{rate_rounded}/s · ETA {eta_str}")
}

/// Decodes image bytes into an RGB24 buffer, using pure-Rust JPEG DCT 1/2..1/8 downscaling
/// when the input is a JPEG so high-resolution camera files decode straight to ~500-750px.
pub fn decode_downscaled_rgb(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        if let Ok(decoded) = decode_jpeg_dct_scaled(bytes) {
            return Ok(decoded);
        }
    }

    let img = image::load_from_memory(bytes)
        .map_err(|e| AppError::InvalidInput(format!("image decode error: {e}")))?;
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    Ok((w, h, rgb.into_raw()))
}

fn decode_jpeg_dct_scaled(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(bytes));
    let _ = decoder.scale(500, 500);
    let data = decoder
        .decode()
        .map_err(|e| AppError::InvalidInput(format!("jpeg DCT decode error: {e}")))?;
    let info = decoder
        .info()
        .ok_or_else(|| AppError::InvalidInput("missing jpeg info".into()))?;
    let w = info.width as u32;
    let h = info.height as u32;

    let rgb = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => data,
        jpeg_decoder::PixelFormat::L8 => {
            let mut out = Vec::with_capacity(data.len() * 3);
            for &g in &data {
                out.extend_from_slice(&[g, g, g]);
            }
            out
        }
        jpeg_decoder::PixelFormat::L16 => {
            let mut out = Vec::with_capacity((data.len() / 2) * 3);
            for chunk in data.as_chunks::<2>().0 {
                let g = chunk[0];
                out.extend_from_slice(&[g, g, g]);
            }
            out
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            let mut out = Vec::with_capacity((data.len() / 4) * 3);
            for cmyk in data.as_chunks::<4>().0 {
                let c = cmyk[0] as u32;
                let m = cmyk[1] as u32;
                let y = cmyk[2] as u32;
                let k = cmyk[3] as u32;
                out.push(((c * k) / 255) as u8);
                out.push(((m * k) / 255) as u8);
                out.push(((y * k) / 255) as u8);
            }
            out
        }
    };

    Ok((w, h, rgb))
}

pub fn compute_sharpness_and_thumbnail(path: &Path) -> Result<(f64, Vec<u8>)> {
    let bytes = fs::read(path)?;
    compute_sharpness_and_thumbnail_from_bytes(&bytes)
}

fn compute_sharpness_and_thumbnail_from_bytes(bytes: &[u8]) -> Result<(f64, Vec<u8>)> {
    let (w, h, rgb) = decode_downscaled_rgb(bytes)?;
    if w == 0 || h == 0 {
        return Ok((0.0, Vec::new()));
    }
    let sharpness = compute_laplacian_variance_rgb(w, h, &rgb);
    let thumbnail = encode_thumbnail_jpeg_rgb(w, h, rgb)?;
    Ok((sharpness, thumbnail))
}

fn compute_laplacian_variance_rgb(w: u32, h: u32, rgb: &[u8]) -> f64 {
    let scale = (SHARPNESS_MAX_DIM / w as f64).min(SHARPNESS_MAX_DIM / h as f64);
    let dst_w = ((w as f64 * scale) as u32).max(1);
    let dst_h = ((h as f64 * scale) as u32).max(1);

    // Convert to luma on the already-small DCT-decoded buffer
    let mut gray = Vec::with_capacity((w as usize) * (h as usize));
    for px in rgb.as_chunks::<3>().0 {
        // Rec.601 integer luma approximation
        let l = (77u32 * px[0] as u32 + 150u32 * px[1] as u32 + 29u32 * px[2] as u32) >> 8;
        gray.push(l as u8);
    }

    let resized_buf: Vec<u8> = if dst_w == w && dst_h == h {
        gray
    } else if let Ok(src) = FirImage::from_vec_u8(w, h, gray, PixelType::U8) {
        let mut dst = FirImage::new(dst_w, dst_h, PixelType::U8);
        let opts = ResizeOptions::new()
            .resize_alg(ResizeAlg::Convolution(fast_image_resize::FilterType::Box));
        let ok = TL_RESIZER.with(|cell| {
            cell.borrow_mut()
                .resize(&src, &mut dst, Some(&opts))
                .is_ok()
        });
        if ok {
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
            let lap = get_px(x, y - 1) + get_px(x, y + 1) + get_px(x - 1, y) + get_px(x + 1, y)
                - 4.0 * get_px(x, y);
            sum += lap;
            sum_sq += lap * lap;
        }
    }

    let mean = sum / (n as f64);
    let var = (sum_sq / (n as f64)) - (mean * mean);
    var.max(0.0)
}

fn encode_thumbnail_jpeg_rgb(w: u32, h: u32, rgb: Vec<u8>) -> Result<Vec<u8>> {
    let target_h = THUMB_HEIGHT;
    let target_w = (((w as f64) * (target_h as f64 / h as f64)) as u32).max(1);

    let thumb_rgb = if target_w == w && target_h == h {
        rgb
    } else {
        let src = FirImage::from_vec_u8(w, h, rgb, PixelType::U8x3)
            .map_err(|e| AppError::InvalidInput(format!("thumbnail src error: {e}")))?;
        let mut dst = FirImage::new(target_w, target_h, PixelType::U8x3);
        let opts = ResizeOptions::new()
            .resize_alg(ResizeAlg::Convolution(fast_image_resize::FilterType::Box));
        TL_RESIZER
            .with(|cell| cell.borrow_mut().resize(&src, &mut dst, Some(&opts)))
            .map_err(|e| AppError::InvalidInput(format!("thumbnail resize error: {e}")))?;
        dst.into_vec()
    };

    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, THUMB_JPEG_QUALITY);
    encoder
        .encode(
            &thumb_rgb,
            target_w,
            target_h,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| AppError::InvalidInput(format!("thumbnail encode error: {e}")))?;
    Ok(out)
}

fn process_raw_photo(raw: RawPhoto) -> PhotoRecord {
    let Some(bytes) = raw.bytes else {
        return PhotoRecord {
            filename: raw.filename,
            date_taken: raw.mtime,
            iso: None,
            aperture: None,
            shutter: None,
            ev100: None,
            sharpness_score: 0.0,
            thumbnail: Vec::new(),
        };
    };

    let (date_taken, iso, aperture, shutter) = extract_exif_fields_from_bytes(&bytes, &raw.mtime);
    let ev100 = match (aperture, shutter, iso) {
        (Some(ap), Some(sh), Some(i)) => compute_ev100(ap, sh, i),
        _ => None,
    };

    let (sharpness_score, thumbnail) = if let Some(ref embedded) = raw.embedded_thumb {
        compute_sharpness_and_thumbnail_from_bytes(embedded).unwrap_or((0.0, Vec::new()))
    } else {
        compute_sharpness_and_thumbnail_from_bytes(&bytes).unwrap_or((0.0, Vec::new()))
    };

    PhotoRecord {
        filename: raw.filename,
        date_taken,
        iso,
        aperture,
        shutter,
        ev100,
        sharpness_score,
        thumbnail,
    }
}

fn extract_exif_fields_from_bytes(
    bytes: &[u8],
    mtime_fallback: &str,
) -> (String, Option<i64>, Option<f64>, Option<f64>) {
    let mut date_taken: Option<String> = None;
    let mut iso: Option<i64> = None;
    let mut aperture: Option<f64> = None;
    let mut shutter: Option<f64> = None;

    let mut reader = BufReader::new(Cursor::new(bytes));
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

    let final_date = date_taken.unwrap_or_else(|| mtime_fallback.to_string());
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

fn is_jpeg_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
        .unwrap_or(false)
}

fn read_header_bytes(path: &Path, max_bytes: usize) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(max_bytes.min(65_536));
    file.take(max_bytes as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Extracts an embedded JPEG thumbnail from the EXIF APP1 IFD1 block inside `header_bytes`.
pub fn extract_embedded_exif_thumbnail(header_bytes: &[u8]) -> Option<Vec<u8>> {
    if header_bytes.len() < 16 || header_bytes[0] != 0xFF || header_bytes[1] != 0xD8 {
        return None;
    }

    // Locate the APP1 Exif\0\0 segment and its TIFF slice
    let tiff_slice = find_exif_tiff_slice(header_bytes)?;

    let mut reader = BufReader::new(Cursor::new(header_bytes));
    let exif = ExifReader::new().read_from_container(&mut reader).ok()?;

    let offset = exif
        .get_field(Tag::JPEGInterchangeFormat, In::THUMBNAIL)?
        .value
        .get_uint(0)? as usize;
    let length = exif
        .get_field(Tag::JPEGInterchangeFormatLength, In::THUMBNAIL)?
        .value
        .get_uint(0)? as usize;

    if length < 4 {
        return None;
    }
    let end = offset.checked_add(length)?;
    if end > tiff_slice.len() {
        return None;
    }
    let thumb = &tiff_slice[offset..end];
    if thumb[0] != 0xFF || thumb[1] != 0xD8 {
        return None;
    }
    Some(thumb.to_vec())
}

fn find_exif_tiff_slice(bytes: &[u8]) -> Option<&[u8]> {
    let mut i = 2usize;
    while i + 1 < bytes.len() {
        if bytes[i] != 0xFF {
            break;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
            continue;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > bytes.len() {
            break;
        }
        let payload = &bytes[i + 2..i + seg_len];
        if marker == 0xE1 && payload.len() > 6 && payload.starts_with(b"Exif\0\0") {
            return Some(&payload[6..]);
        }
        i += seg_len;
    }
    None
}
