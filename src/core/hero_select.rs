use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use chrono::{NaiveDate, NaiveTime};
use rayon::prelude::*;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter};

use crate::core::indexer::{open_cache_connection, CACHE_DB_NAME};
use crate::error::{AppError, Result};

const COPY_IO_WORKERS: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Histogram {
    pub min: f64,
    pub max: f64,
    pub bins: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DatasetStats {
    pub ev_range: Option<(f64, f64)>,
    pub date_range: Option<(String, String)>,
    pub sharpness_mean: f64,
    pub sharpness_recommended: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FilterCriteria {
    pub start_date: String,
    pub end_date: String,
    pub start_time: String,
    pub end_time: String,
    pub allowed_days: Vec<u8>,
    pub min_ev: f64,
    pub max_ev: f64,
    pub exclude_blur: bool,
    pub sharpness_threshold: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FilteredPhoto {
    pub filename: String,
    pub date_taken: String,
    pub thumbnail: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PhotoMetadata {
    pub filename: String,
    pub date_taken: String,
    pub iso: Option<i64>,
    pub aperture: Option<f64>,
    pub shutter: Option<f64>,
    pub ev100: Option<f64>,
    pub sharpness_score: f64,
    pub excluded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyReport {
    pub total: usize,
    pub copied: usize,
    pub skipped: usize,
    pub cancelled: bool,
}

pub struct HeroSelectEngine {
    source_dir: PathBuf,
    db_path: PathBuf,
}

impl HeroSelectEngine {
    pub fn new(source_dir: impl AsRef<Path>) -> Result<Self> {
        let source_dir = source_dir.as_ref().to_path_buf();
        if !source_dir.is_dir() {
            return Err(AppError::InvalidInput(format!(
                "source directory does not exist or is not a directory: {}",
                source_dir.display()
            )));
        }
        let db_path = source_dir.join(CACHE_DB_NAME);
        let engine = Self {
            source_dir,
            db_path,
        };
        engine.ensure_excluded_column()?;
        Ok(engine)
    }

    fn ensure_excluded_column(&self) -> Result<()> {
        if !self.db_path.is_file() {
            return Ok(());
        }
        let conn = open_cache_connection(&self.db_path)?;
        let table_exists: bool = conn
            .query_row(
                "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name='photos'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);
        if !table_exists {
            return Ok(());
        }
        let mut has_excluded = false;
        {
            let mut stmt = conn
                .prepare("PRAGMA table_info(photos)")
                .map_err(|e| AppError::InvalidInput(format!("SQLite pragma error: {e}")))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(|e| AppError::InvalidInput(format!("SQLite pragma map error: {e}")))?;
            for col in rows.flatten() {
                if col == "excluded" {
                    has_excluded = true;
                    break;
                }
            }
        }
        if !has_excluded {
            conn.execute(
                "ALTER TABLE photos ADD COLUMN excluded INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| AppError::InvalidInput(format!("SQLite migration error: {e}")))?;
        }
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_excluded ON photos(excluded)",
            [],
        );
        Ok(())
    }

    pub fn set_photo_excluded(&self, filename: &str, excluded: bool) -> Result<bool> {
        let conn = open_cache_connection(&self.db_path)?;
        let val: i64 = if excluded { 1 } else { 0 };
        let updated = conn
            .execute(
                "UPDATE photos SET excluded = ?1 WHERE filename = ?2",
                params![val, filename],
            )
            .map_err(|e| AppError::InvalidInput(format!("SQLite exclude error: {e}")))?;
        Ok(updated > 0)
    }

    pub fn is_photo_excluded(&self, filename: &str) -> Result<bool> {
        let conn = open_cache_connection(&self.db_path)?;
        let mut stmt = conn
            .prepare("SELECT COALESCE(excluded, 0) FROM photos WHERE filename = ?1")
            .map_err(|e| AppError::InvalidInput(format!("SQLite is_excluded error: {e}")))?;
        let mut rows = stmt
            .query(params![filename])
            .map_err(|e| AppError::InvalidInput(format!("SQLite is_excluded query error: {e}")))?;
        if let Some(row) = rows
            .next()
            .map_err(|e| AppError::InvalidInput(format!("SQLite row error: {e}")))?
        {
            let v: i64 = row.get(0).unwrap_or(0);
            Ok(v != 0)
        } else {
            Ok(false)
        }
    }

    pub fn excluded_count(&self) -> Result<usize> {
        let conn = open_cache_connection(&self.db_path)?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM photos WHERE COALESCE(excluded, 0) != 0",
                [],
                |r| r.get(0),
            )
            .map_err(|e| AppError::InvalidInput(format!("SQLite excluded_count error: {e}")))?;
        Ok(count.max(0) as usize)
    }

    pub fn reset_all_exclusions(&self) -> Result<usize> {
        let conn = open_cache_connection(&self.db_path)?;
        let updated = conn
            .execute(
                "UPDATE photos SET excluded = 0 WHERE COALESCE(excluded, 0) != 0",
                [],
            )
            .map_err(|e| AppError::InvalidInput(format!("SQLite reset_exclusions error: {e}")))?;
        Ok(updated)
    }

    pub fn get_photo_metadata(&self, filename: &str) -> Result<Option<PhotoMetadata>> {
        let conn = open_cache_connection(&self.db_path)?;
        let mut stmt = conn
            .prepare(
                "SELECT filename, date_taken, iso, aperture, shutter, ev100, sharpness_score, COALESCE(excluded, 0)
                 FROM photos WHERE filename = ?1",
            )
            .map_err(|e| AppError::InvalidInput(format!("SQLite metadata prepare error: {e}")))?;
        let mut rows = stmt
            .query(params![filename])
            .map_err(|e| AppError::InvalidInput(format!("SQLite metadata query error: {e}")))?;
        if let Some(r) = rows
            .next()
            .map_err(|e| AppError::InvalidInput(format!("SQLite metadata row error: {e}")))?
        {
            let excl: i64 = r.get(7).unwrap_or(0);
            Ok(Some(PhotoMetadata {
                filename: r.get(0).unwrap_or_default(),
                date_taken: r.get(1).unwrap_or_default(),
                iso: r.get(2).ok(),
                aperture: r.get(3).ok(),
                shutter: r.get(4).ok(),
                ev100: r.get(5).ok(),
                sharpness_score: r.get(6).unwrap_or(0.0),
                excluded: excl != 0,
            }))
        } else {
            Ok(None)
        }
    }

    pub fn dataset_stats(&self) -> Result<DatasetStats> {
        let conn = open_cache_connection(&self.db_path)?;

        let ev_range: Option<(f64, f64)> = conn
            .query_row(
                "SELECT MIN(ev100), MAX(ev100) FROM photos WHERE ev100 IS NOT NULL",
                [],
                |r| {
                    let min_ev: Option<f64> = r.get(0)?;
                    let max_ev: Option<f64> = r.get(1)?;
                    Ok(min_ev.zip(max_ev))
                },
            )
            .map_err(|e| AppError::InvalidInput(format!("SQLite ev_range error: {e}")))?;

        let date_range: Option<(String, String)> = conn
            .query_row(
                "SELECT substr(MIN(date_taken), 1, 10), substr(MAX(date_taken), 1, 10)
                 FROM photos WHERE date_taken IS NOT NULL",
                [],
                |r| {
                    let min_d: Option<String> = r.get(0)?;
                    let max_d: Option<String> = r.get(1)?;
                    Ok(min_d.zip(max_d))
                },
            )
            .map_err(|e| AppError::InvalidInput(format!("SQLite date_range error: {e}")))?;

        let (pos_count, avg_opt): (i64, Option<f64>) = conn
            .query_row(
                "SELECT COUNT(*), AVG(sharpness_score) FROM photos WHERE sharpness_score > 0",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| AppError::InvalidInput(format!("SQLite sharpness avg error: {e}")))?;

        let (sharpness_mean, sharpness_recommended) = if pos_count <= 0 {
            (0.0, 0.0)
        } else {
            let mean = round2(avg_opt.unwrap_or(0.0));
            let pos = 0.15 * ((pos_count - 1) as f64);
            let lo = pos.floor() as i64;
            let hi = pos.ceil() as i64;
            let frac = pos - (lo as f64);
            let limit = if hi > lo { 2i64 } else { 1i64 };

            let mut stmt = conn
                .prepare(
                    "SELECT sharpness_score FROM photos
                     WHERE sharpness_score > 0
                     ORDER BY sharpness_score ASC
                     LIMIT ?1 OFFSET ?2",
                )
                .map_err(|e| AppError::InvalidInput(format!("SQLite percentile error: {e}")))?;

            let vals: Vec<f64> = stmt
                .query_map(params![limit, lo], |r| r.get::<_, f64>(0))
                .map_err(|e| AppError::InvalidInput(format!("SQLite percentile map error: {e}")))?
                .filter_map(|r| r.ok())
                .collect();

            let p15 = match vals.as_slice() {
                [v_lo, v_hi] => round2(v_lo + frac * (v_hi - v_lo)),
                [v] => round2(*v),
                _ => 0.0,
            };
            (mean, p15)
        };

        Ok(DatasetStats {
            ev_range,
            date_range,
            sharpness_mean,
            sharpness_recommended,
        })
    }

    pub fn ev100_histogram(&self, num_bins: usize) -> Result<Option<Histogram>> {
        self.compute_column_histogram("ev100", "ev100 IS NOT NULL", num_bins)
    }

    pub fn sharpness_histogram(&self, num_bins: usize) -> Result<Option<Histogram>> {
        self.compute_column_histogram("sharpness_score", "sharpness_score > 0", num_bins)
    }

    fn compute_column_histogram(
        &self,
        column: &str,
        where_expr: &str,
        num_bins: usize,
    ) -> Result<Option<Histogram>> {
        if num_bins == 0 {
            return Err(AppError::InvalidInput(
                "histogram num_bins must be >= 1".into(),
            ));
        }

        let conn = open_cache_connection(&self.db_path)?;
        let bounds_sql =
            format!("SELECT COUNT(*), MIN({column}), MAX({column}) FROM photos WHERE {where_expr}");
        let (count, min_opt, max_opt): (i64, Option<f64>, Option<f64>) = conn
            .query_row(&bounds_sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| AppError::InvalidInput(format!("SQLite histogram bounds error: {e}")))?;

        if count <= 0 {
            return Ok(None);
        }
        let (Some(min), Some(max)) = (min_opt, max_opt) else {
            return Ok(None);
        };

        let mut bins = vec![0usize; num_bins];
        let span = max - min;
        if span <= f64::EPSILON {
            bins[0] = count as usize;
            return Ok(Some(Histogram { min, max, bins }));
        }

        let sql = format!(
            "SELECT MIN(?1 - 1, MAX(0, CAST((({column} - ?2) / ?3) * ?1 AS INTEGER))) AS bin, COUNT(*)
             FROM photos
             WHERE {where_expr}
             GROUP BY bin"
        );
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| AppError::InvalidInput(format!("SQLite histogram query error: {e}")))?;
        let rows = stmt
            .query_map(params![num_bins as i64, min, span], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(|e| AppError::InvalidInput(format!("SQLite histogram map error: {e}")))?;

        for row in rows.flatten() {
            let (b, c) = row;
            if b >= 0 && (b as usize) < num_bins && c > 0 {
                bins[b as usize] = c as usize;
            }
        }

        Ok(Some(Histogram { min, max, bins }))
    }

    pub fn count_filtered(&self, criteria: &FilterCriteria) -> Result<usize> {
        validate_criteria(criteria)?;
        if criteria.allowed_days.is_empty() {
            return Ok(0);
        }

        let (where_clause, values) = build_filter_where(criteria);
        let sql = format!("SELECT COUNT(*) FROM photos WHERE {where_clause}");
        let conn = open_cache_connection(&self.db_path)?;
        let count: i64 = conn
            .query_row(&sql, params_from_iter(values.iter()), |r| r.get(0))
            .map_err(|e| AppError::InvalidInput(format!("SQLite count_filtered error: {e}")))?;
        Ok(count.max(0) as usize)
    }

    pub fn query_page(
        &self,
        criteria: &FilterCriteria,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<FilteredPhoto>> {
        validate_criteria(criteria)?;
        if criteria.allowed_days.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let (where_clause, mut values) = build_filter_where(criteria);
        values.push(Value::Integer(limit as i64));
        values.push(Value::Integer(offset as i64));

        let sql = format!(
            "SELECT filename, date_taken, thumbnail FROM photos
             WHERE {where_clause}
             ORDER BY date_taken ASC, filename ASC
             LIMIT ? OFFSET ?"
        );

        let conn = open_cache_connection(&self.db_path)?;
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| AppError::InvalidInput(format!("SQLite query_page error: {e}")))?;

        let rows = stmt
            .query_map(params_from_iter(values.iter()), |r| {
                Ok(FilteredPhoto {
                    filename: r.get(0)?,
                    date_taken: r.get(1)?,
                    thumbnail: r.get::<_, Option<Vec<u8>>>(2)?.unwrap_or_default(),
                })
            })
            .map_err(|e| AppError::InvalidInput(format!("SQLite query_page map error: {e}")))?;

        let mut results = Vec::new();
        for row in rows {
            results.push(row.map_err(|e| {
                AppError::InvalidInput(format!("SQLite query_page row error: {e}"))
            })?);
        }
        Ok(results)
    }

    pub fn query_filenames(&self, criteria: &FilterCriteria) -> Result<Vec<String>> {
        validate_criteria(criteria)?;
        if criteria.allowed_days.is_empty() {
            return Ok(Vec::new());
        }

        let (where_clause, values) = build_filter_where(criteria);
        let sql = format!(
            "SELECT filename FROM photos
             WHERE {where_clause}
             ORDER BY date_taken ASC, filename ASC"
        );

        let conn = open_cache_connection(&self.db_path)?;
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| AppError::InvalidInput(format!("SQLite query_filenames error: {e}")))?;

        let rows = stmt
            .query_map(params_from_iter(values.iter()), |r| r.get::<_, String>(0))
            .map_err(|e| {
                AppError::InvalidInput(format!("SQLite query_filenames map error: {e}"))
            })?;

        let mut results = Vec::new();
        for row in rows {
            results.push(row.map_err(|e| {
                AppError::InvalidInput(format!("SQLite query_filenames row error: {e}"))
            })?);
        }
        Ok(results)
    }

    pub fn copy_files<F>(
        &self,
        filenames: &[String],
        dest_dir: impl AsRef<Path>,
        progress_cb: F,
        cancel_flag: &AtomicBool,
    ) -> Result<CopyReport>
    where
        F: Fn(usize, usize) + Send + Sync,
    {
        let dest_dir = dest_dir.as_ref();
        fs::create_dir_all(dest_dir)?;

        let total = filenames.len();
        if total == 0 {
            progress_cb(0, 0);
            return Ok(CopyReport {
                total: 0,
                copied: 0,
                skipped: 0,
                cancelled: false,
            });
        }

        if cancel_flag.load(Ordering::Relaxed) {
            return Ok(CopyReport {
                total,
                copied: 0,
                skipped: 0,
                cancelled: true,
            });
        }

        let copied = AtomicUsize::new(0);
        let skipped = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        let first_err: Mutex<Option<std::io::Error>> = Mutex::new(None);

        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(COPY_IO_WORKERS)
            .build()
            .map_err(|e| AppError::InvalidInput(format!("thread pool error: {e}")))?;

        pool.install(|| {
            filenames.par_iter().for_each(|filename| {
                if cancel_flag.load(Ordering::Relaxed) {
                    return;
                }
                if first_err.lock().unwrap().is_some() {
                    return;
                }

                let src = self.source_dir.join(filename);
                let dst = dest_dir.join(filename);

                let src_meta = match fs::metadata(&src) {
                    Ok(m) => m,
                    Err(e) => {
                        let mut guard = first_err.lock().unwrap();
                        if guard.is_none() {
                            *guard = Some(e);
                        }
                        return;
                    }
                };

                let already_identical = fs::metadata(&dst)
                    .map(|dm| dm.len() == src_meta.len())
                    .unwrap_or(false);

                if already_identical {
                    skipped.fetch_add(1, Ordering::Relaxed);
                } else {
                    if let Err(e) = fs::copy(&src, &dst) {
                        let mut guard = first_err.lock().unwrap();
                        if guard.is_none() {
                            *guard = Some(e);
                        }
                        return;
                    }
                    copied.fetch_add(1, Ordering::Relaxed);
                }

                let c = done.fetch_add(1, Ordering::Relaxed) + 1;
                if c.is_multiple_of(10) || c == total {
                    progress_cb(c, total);
                }
            });
        });

        if let Some(err) = first_err.into_inner().unwrap() {
            return Err(AppError::Io(err));
        }

        let cancelled = cancel_flag.load(Ordering::Relaxed);
        Ok(CopyReport {
            total,
            copied: copied.load(Ordering::Relaxed),
            skipped: skipped.load(Ordering::Relaxed),
            cancelled,
        })
    }
}

fn validate_criteria(criteria: &FilterCriteria) -> Result<()> {
    NaiveDate::parse_from_str(&criteria.start_date, "%Y-%m-%d").map_err(|_| {
        AppError::InvalidInput(format!("invalid start_date '{}'", criteria.start_date))
    })?;
    NaiveDate::parse_from_str(&criteria.end_date, "%Y-%m-%d")
        .map_err(|_| AppError::InvalidInput(format!("invalid end_date '{}'", criteria.end_date)))?;
    NaiveTime::parse_from_str(&criteria.start_time, "%H:%M").map_err(|_| {
        AppError::InvalidInput(format!("invalid start_time '{}'", criteria.start_time))
    })?;
    NaiveTime::parse_from_str(&criteria.end_time, "%H:%M")
        .map_err(|_| AppError::InvalidInput(format!("invalid end_time '{}'", criteria.end_time)))?;

    for &d in &criteria.allowed_days {
        if d > 6 {
            return Err(AppError::InvalidInput(format!(
                "invalid weekday {d}, expected 0..=6"
            )));
        }
    }

    if !criteria.min_ev.is_finite()
        || !criteria.max_ev.is_finite()
        || !criteria.sharpness_threshold.is_finite()
    {
        return Err(AppError::InvalidInput(
            "EV and sharpness thresholds must be finite numbers".into(),
        ));
    }
    Ok(())
}

fn build_filter_where(criteria: &FilterCriteria) -> (String, Vec<Value>) {
    let mut values: Vec<Value> = Vec::new();
    values.push(Value::Text(format!("{} 00:00:00", criteria.start_date)));
    values.push(Value::Text(format!("{} 23:59:59", criteria.end_date)));
    values.push(Value::Real(criteria.min_ev));
    values.push(Value::Real(criteria.max_ev));
    values.push(Value::Text(format!("{}:00", criteria.start_time)));
    values.push(Value::Text(format!("{}:59", criteria.end_time)));

    let placeholders: Vec<&str> = criteria.allowed_days.iter().map(|_| "?").collect();
    for &d in &criteria.allowed_days {
        let sql_day = if d == 6 { 0i64 } else { (d + 1) as i64 };
        values.push(Value::Integer(sql_day));
    }

    let mut clause = format!(
        "COALESCE(excluded, 0) = 0 \
         AND date_taken >= ? AND date_taken <= ? \
         AND ev100 BETWEEN ? AND ? \
         AND substr(date_taken, 12, 8) BETWEEN ? AND ? \
         AND CAST(strftime('%w', date_taken) AS INTEGER) IN ({})",
        placeholders.join(",")
    );

    if criteria.exclude_blur {
        clause.push_str(" AND sharpness_score > ?");
        values.push(Value::Real(criteria.sharpness_threshold));
    }

    (clause, values)
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
