use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use chrono::NaiveDateTime;
use exif::{In, Reader as ExifReader, Tag};
use rayon::prelude::*;

use crate::core::indexer::{discover_supported_images, mtime_formatted};
use crate::error::{AppError, Result};

const COPY_IO_WORKERS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SequenceMode {
    CopyTo(PathBuf),
    InPlace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SequencePhase {
    ScanningDates,
    Copying,
    TempRenaming,
    Finalizing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequenceReport {
    pub total: usize,
    pub processed: usize,
    pub cancelled: bool,
}

pub fn build_sequence<F>(
    input_dir: impl AsRef<Path>,
    mode: SequenceMode,
    prefix: &str,
    progress_cb: F,
    cancel_flag: &AtomicBool,
) -> Result<SequenceReport>
where
    F: Fn(SequencePhase, usize, usize) + Send + Sync,
{
    let input_dir = input_dir.as_ref();
    if !input_dir.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "input directory does not exist or is not a directory: {}",
            input_dir.display()
        )));
    }

    let prefix = prefix.trim();
    if prefix.is_empty() || prefix.contains('/') || prefix.contains('\\') || prefix.contains('\0') {
        return Err(AppError::InvalidInput(format!(
            "invalid sequence prefix: '{prefix}'"
        )));
    }

    if let SequenceMode::CopyTo(ref out_dir) = mode {
        if paths_refer_to_same_dir(input_dir, out_dir) {
            return Err(AppError::InvalidInput(
                "output_dir must differ from input_dir in CopyTo mode; use InPlace mode instead"
                    .into(),
            ));
        }
    }

    let files = discover_supported_images(input_dir)?;
    let total = files.len();
    if total == 0 {
        return Ok(SequenceReport {
            total: 0,
            processed: 0,
            cancelled: false,
        });
    }

    if cancel_flag.load(Ordering::Relaxed) {
        return Ok(SequenceReport {
            total,
            processed: 0,
            cancelled: true,
        });
    }

    // Phase 1: Parallel EXIF-header-only timestamp extraction
    let scanned = AtomicUsize::new(0);
    let mut entries: Vec<(String, String)> = files
        .par_iter()
        .filter_map(|filename| {
            if cancel_flag.load(Ordering::Relaxed) {
                return None;
            }
            let path = input_dir.join(filename);
            let ts = extract_capture_timestamp(&path);
            let done = scanned.fetch_add(1, Ordering::Relaxed) + 1;
            if done.is_multiple_of(10) || done == total {
                progress_cb(SequencePhase::ScanningDates, done, total);
            }
            Some((filename.clone(), ts))
        })
        .collect();

    if cancel_flag.load(Ordering::Relaxed) {
        return Ok(SequenceReport {
            total,
            processed: 0,
            cancelled: true,
        });
    }

    // Deterministic sort by (capture_timestamp ASC, original_filename ASC)
    entries.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

    let ordered_names: Vec<String> = entries.into_iter().map(|(name, _)| name).collect();
    build_sequence_from_list(
        input_dir,
        &ordered_names,
        mode,
        prefix,
        progress_cb,
        cancel_flag,
    )
}

pub fn build_sequence_from_list<F>(
    input_dir: impl AsRef<Path>,
    filenames: &[String],
    mode: SequenceMode,
    prefix: &str,
    progress_cb: F,
    cancel_flag: &AtomicBool,
) -> Result<SequenceReport>
where
    F: Fn(SequencePhase, usize, usize) + Send + Sync,
{
    let input_dir = input_dir.as_ref();
    if !input_dir.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "input directory does not exist or is not a directory: {}",
            input_dir.display()
        )));
    }

    let prefix = prefix.trim();
    if prefix.is_empty() || prefix.contains('/') || prefix.contains('\\') || prefix.contains('\0') {
        return Err(AppError::InvalidInput(format!(
            "invalid sequence prefix: '{prefix}'"
        )));
    }

    if let SequenceMode::CopyTo(ref out_dir) = mode {
        if paths_refer_to_same_dir(input_dir, out_dir) {
            return Err(AppError::InvalidInput(
                "output_dir must differ from input_dir in CopyTo mode; use InPlace mode instead"
                    .into(),
            ));
        }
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

    let total = filenames.len();
    if total == 0 {
        return Ok(SequenceReport {
            total: 0,
            processed: 0,
            cancelled: false,
        });
    }

    if cancel_flag.load(Ordering::Relaxed) {
        return Ok(SequenceReport {
            total,
            processed: 0,
            cancelled: true,
        });
    }

    let padding = total.to_string().len();

    match mode {
        SequenceMode::CopyTo(output_dir) => {
            fs::create_dir_all(&output_dir)?;

            let copied = AtomicUsize::new(0);
            let first_err: Mutex<Option<std::io::Error>> = Mutex::new(None);

            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(COPY_IO_WORKERS)
                .build()
                .map_err(|e| AppError::InvalidInput(format!("thread pool error: {e}")))?;

            pool.install(|| {
                filenames
                    .par_iter()
                    .enumerate()
                    .for_each(|(idx, filename)| {
                        if cancel_flag.load(Ordering::Relaxed) {
                            return;
                        }
                        if first_err.lock().unwrap().is_some() {
                            return;
                        }
                        let src = input_dir.join(filename);
                        let ext = lowercase_ext(&src);
                        let target_name = format!("{prefix}_{:0padding$}.{ext}", idx + 1);
                        let dst = output_dir.join(target_name);
                        if let Err(e) = fs::copy(&src, &dst) {
                            let mut guard = first_err.lock().unwrap();
                            if guard.is_none() {
                                *guard = Some(e);
                            }
                            return;
                        }
                        let done = copied.fetch_add(1, Ordering::Relaxed) + 1;
                        if done.is_multiple_of(10) || done == total {
                            progress_cb(SequencePhase::Copying, done, total);
                        }
                    });
            });

            if let Some(err) = first_err.into_inner().unwrap() {
                return Err(AppError::Io(err));
            }

            Ok(SequenceReport {
                total,
                processed: copied.load(Ordering::Relaxed),
                cancelled: cancel_flag.load(Ordering::Relaxed),
            })
        }
        SequenceMode::InPlace => {
            let mut temp_renamed: Vec<(PathBuf, PathBuf, String)> = Vec::with_capacity(total);

            for (idx, filename) in filenames.iter().enumerate() {
                if cancel_flag.load(Ordering::Relaxed) {
                    for (orig_path, tmp_path, _) in temp_renamed.into_iter().rev() {
                        let _ = fs::rename(&tmp_path, &orig_path);
                    }
                    return Ok(SequenceReport {
                        total,
                        processed: 0,
                        cancelled: true,
                    });
                }
                let orig_path = input_dir.join(filename);
                let ext = lowercase_ext(&orig_path);
                let tmp_name = format!("TMP_RENAME_{:0padding$}_{filename}", idx + 1);
                let tmp_path = input_dir.join(tmp_name);
                fs::rename(&orig_path, &tmp_path)?;
                temp_renamed.push((orig_path, tmp_path, ext));

                let done = idx + 1;
                if done.is_multiple_of(10) || done == total {
                    progress_cb(SequencePhase::TempRenaming, done, total);
                }
            }

            let mut finalized = 0usize;
            for (idx, (_, tmp_path, ext)) in temp_renamed.iter().enumerate() {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Ok(SequenceReport {
                        total,
                        processed: finalized,
                        cancelled: true,
                    });
                }
                let final_name = format!("{prefix}_{:0padding$}.{ext}", idx + 1);
                let final_path = input_dir.join(final_name);
                fs::rename(tmp_path, &final_path)?;
                finalized += 1;

                if finalized.is_multiple_of(10) || finalized == total {
                    progress_cb(SequencePhase::Finalizing, finalized, total);
                }
            }

            Ok(SequenceReport {
                total,
                processed: finalized,
                cancelled: false,
            })
        }
    }
}

fn extract_capture_timestamp(path: &Path) -> String {
    if let Ok(file) = File::open(path) {
        let mut reader = BufReader::new(file);
        if let Ok(exif) = ExifReader::new().read_from_container(&mut reader) {
            if let Some(field) = exif.get_field(Tag::DateTimeOriginal, In::PRIMARY) {
                let raw = field.display_value().to_string();
                let cleaned = raw.trim().trim_matches('"');
                if let Ok(dt) = NaiveDateTime::parse_from_str(cleaned, "%Y-%m-%d %H:%M:%S")
                    .or_else(|_| NaiveDateTime::parse_from_str(cleaned, "%Y:%m:%d %H:%M:%S"))
                {
                    return dt.format("%Y-%m-%d %H:%M:%S").to_string();
                }
            }
        }
    }
    mtime_formatted(path)
}

fn lowercase_ext(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_else(|| "jpg".to_string())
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
