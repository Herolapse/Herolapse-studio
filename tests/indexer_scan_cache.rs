use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use herolapse_studio::core::indexer::{PhotoIndexer, CACHE_DB_NAME};
use herolapse_studio::error::AppError;
use image::{Rgb, RgbImage};
use rusqlite::Connection;
use tempfile::TempDir;

fn write_tiny_png(path: &std::path::Path) {
    let img = RgbImage::from_pixel(32, 24, Rgb([10, 20, 30]));
    img.save(path).unwrap();
}

// Covers: SPEC-002 AC-1
#[test]
fn ac1_discovery_wal_mode_and_schema() {
    let dir = TempDir::new().unwrap();
    write_tiny_png(&dir.path().join("a.PNG"));
    RgbImage::from_pixel(32, 24, Rgb([1, 2, 3]))
        .save(dir.path().join("b.jpg"))
        .unwrap();
    RgbImage::from_pixel(32, 24, Rgb([4, 5, 6]))
        .save(dir.path().join("c.bmp"))
        .unwrap();
    fs::write(dir.path().join("notes.txt"), "ignore me").unwrap();
    fs::create_dir(dir.path().join("nested")).unwrap();
    write_tiny_png(&dir.path().join("nested/inside.png"));

    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let report = indexer.scan_directory(|_, _| {}, &cancel).unwrap();

    assert_eq!(report.total_files, 3);
    assert_eq!(report.newly_indexed, 3);
    assert_eq!(report.skipped_cached, 0);
    assert!(!report.cancelled);
    assert_eq!(indexer.total_count().unwrap(), 3);

    let conn = Connection::open(dir.path().join(CACHE_DB_NAME)).unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode.to_lowercase(), "wal");
}

// Covers: SPEC-002 AC-2
#[test]
fn ac2_migrates_legacy_db_missing_thumbnail_column() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join(CACHE_DB_NAME);
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute(
            "CREATE TABLE photos (
                filename TEXT PRIMARY KEY,
                date_taken TEXT,
                iso INTEGER,
                aperture REAL,
                shutter REAL,
                ev100 REAL,
                sharpness_score REAL
            )",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO photos VALUES ('old.jpg', '2024-01-01 12:00:00', 100, 4.0, 0.01, 10.64, 42.0)",
            [],
        )
        .unwrap();
    }

    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    assert_eq!(indexer.total_count().unwrap(), 1);

    let conn = Connection::open(&db_path).unwrap();
    let mut stmt = conn.prepare("PRAGMA table_info(photos)").unwrap();
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert!(cols.iter().any(|c| c == "thumbnail"));
}

// Covers: SPEC-002 AC-6
#[test]
fn ac6_multi_batch_and_incremental_caching() {
    let dir = TempDir::new().unwrap();
    let template = {
        let mut buf = Vec::new();
        let img = RgbImage::from_pixel(16, 12, Rgb([50, 100, 150]));
        img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        buf
    };
    for i in 0..250 {
        fs::write(dir.path().join(format!("img_{i:04}.png")), &template).unwrap();
    }

    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let last_done = Arc::new(AtomicUsize::new(0));
    let last_done_cb = Arc::clone(&last_done);
    let r1 = indexer
        .scan_directory(
            move |done, _total| {
                last_done_cb.store(done, Ordering::Relaxed);
            },
            &cancel,
        )
        .unwrap();
    assert_eq!(r1.total_files, 250);
    assert_eq!(r1.newly_indexed, 250);
    assert_eq!(r1.skipped_cached, 0);
    assert!(!r1.cancelled);
    assert_eq!(last_done.load(Ordering::Relaxed), 250);
    assert_eq!(indexer.total_count().unwrap(), 250);

    // Second scan: all skipped
    let r2 = indexer.scan_directory(|_, _| {}, &cancel).unwrap();
    assert_eq!(r2.skipped_cached, 250);
    assert_eq!(r2.newly_indexed, 0);

    // Add 1 new image -> only 1 newly indexed
    fs::write(dir.path().join("img_0250.png"), &template).unwrap();
    let r3 = indexer.scan_directory(|_, _| {}, &cancel).unwrap();
    assert_eq!(r3.total_files, 251);
    assert_eq!(r3.skipped_cached, 250);
    assert_eq!(r3.newly_indexed, 1);
}

// Covers: SPEC-002 AC-7
#[test]
fn ac7_cancellation_stops_scan_early() {
    let dir = TempDir::new().unwrap();
    write_tiny_png(&dir.path().join("one.png"));
    write_tiny_png(&dir.path().join("two.png"));

    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let cancel = AtomicBool::new(true);
    let report = indexer.scan_directory(|_, _| {}, &cancel).unwrap();
    assert!(report.cancelled);
    assert_eq!(report.newly_indexed, 0);
}

// Covers: SPEC-002 AC-8
#[test]
fn ac8_nonexistent_dir_and_corrupted_image_handling() {
    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("does_not_exist");
    let err = PhotoIndexer::new(&missing).err().expect("expected error");
    assert!(matches!(err, AppError::InvalidInput(_)));

    write_tiny_png(&dir.path().join("good.png"));
    fs::write(dir.path().join("bad.jpg"), b"not a valid jpeg").unwrap();

    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let report = indexer.scan_directory(|_, _| {}, &cancel).unwrap();
    assert_eq!(report.total_files, 2);
    assert_eq!(report.newly_indexed, 2);

    let conn = Connection::open(indexer.db_path()).unwrap();
    let (sharp, thumb): (f64, Vec<u8>) = conn
        .query_row(
            "SELECT sharpness_score, thumbnail FROM photos WHERE filename = 'bad.jpg'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(sharp, 0.0);
    assert!(thumb.is_empty());
}
