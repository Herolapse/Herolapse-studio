use std::fs;
use std::io::Cursor;
use std::sync::atomic::AtomicBool;

use herolapse_studio::core::indexer::{compute_ev100, PhotoIndexer};
use image::{ImageFormat, Rgb, RgbImage};
use rusqlite::Connection;
use tempfile::TempDir;

fn build_jpeg_with_exif(
    width: u32,
    height: u32,
    date_original: &str,
    iso: u16,
    fnum_num: u32,
    fnum_den: u32,
    exp_num: u32,
    exp_den: u32,
) -> Vec<u8> {
    let img = RgbImage::from_pixel(width, height, Rgb([100, 120, 140]));
    let mut raw_jpeg = Vec::new();
    img.write_to(&mut Cursor::new(&mut raw_jpeg), ImageFormat::Jpeg)
        .expect("encode base jpeg");
    assert_eq!(&raw_jpeg[0..2], &[0xFF, 0xD8]);

    // Build minimal Big-Endian TIFF/EXIF payload
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"MM");
    tiff.extend_from_slice(&42u16.to_be_bytes());
    tiff.extend_from_slice(&8u32.to_be_bytes()); // IFD0 offset

    // IFD0: 1 entry (ExifIFDPointer = 0x8769)
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&0x8769u16.to_be_bytes());
    tiff.extend_from_slice(&4u16.to_be_bytes()); // LONG
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&26u32.to_be_bytes()); // ExifIFD offset
    tiff.extend_from_slice(&0u32.to_be_bytes()); // next IFD

    // ExifIFD at offset 26: 4 entries
    let data_start: u32 = 26 + 2 + 4 * 12 + 4; // 80
    tiff.extend_from_slice(&4u16.to_be_bytes());

    // 1. ExposureTime (0x829A) RATIONAL
    tiff.extend_from_slice(&0x829Au16.to_be_bytes());
    tiff.extend_from_slice(&5u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&data_start.to_be_bytes());

    // 2. FNumber (0x829D) RATIONAL
    tiff.extend_from_slice(&0x829Du16.to_be_bytes());
    tiff.extend_from_slice(&5u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&(data_start + 8).to_be_bytes());

    // 3. ISOSpeedRatings (0x8827) SHORT inline
    tiff.extend_from_slice(&0x8827u16.to_be_bytes());
    tiff.extend_from_slice(&3u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&iso.to_be_bytes());
    tiff.extend_from_slice(&0u16.to_be_bytes());

    // 4. DateTimeOriginal (0x9003) ASCII (20 bytes incl. NUL)
    let mut dt_bytes = date_original.as_bytes().to_vec();
    dt_bytes.push(0);
    tiff.extend_from_slice(&0x9003u16.to_be_bytes());
    tiff.extend_from_slice(&2u16.to_be_bytes());
    tiff.extend_from_slice(&(dt_bytes.len() as u32).to_be_bytes());
    tiff.extend_from_slice(&(data_start + 16).to_be_bytes());

    // Next IFD = 0
    tiff.extend_from_slice(&0u32.to_be_bytes());

    assert_eq!(tiff.len() as u32, data_start);
    tiff.extend_from_slice(&exp_num.to_be_bytes());
    tiff.extend_from_slice(&exp_den.to_be_bytes());
    tiff.extend_from_slice(&fnum_num.to_be_bytes());
    tiff.extend_from_slice(&fnum_den.to_be_bytes());
    tiff.extend_from_slice(&dt_bytes);

    let mut app1_payload = b"Exif\0\0".to_vec();
    app1_payload.extend_from_slice(&tiff);
    let app1_len = (app1_payload.len() + 2) as u16;

    let mut out = Vec::with_capacity(raw_jpeg.len() + app1_payload.len() + 4);
    out.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE1]);
    out.extend_from_slice(&app1_len.to_be_bytes());
    out.extend_from_slice(&app1_payload);
    out.extend_from_slice(&raw_jpeg[2..]);
    out
}

// Covers: SPEC-002 AC-3
#[test]
fn ac3_exif_extraction_and_ev100_calculation() {
    let dir = TempDir::new().unwrap();
    let jpg_bytes = build_jpeg_with_exif(120, 90, "2025:06:15 14:30:00", 100, 80, 10, 1, 250);
    fs::write(dir.path().join("shot.jpg"), jpg_bytes).unwrap();

    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let report = indexer.scan_directory(|_, _| {}, &cancel).unwrap();
    assert_eq!(report.total_files, 1);
    assert_eq!(report.newly_indexed, 1);

    let conn = Connection::open(indexer.db_path()).unwrap();
    let (date_taken, iso, aperture, shutter, ev100): (
        String,
        Option<i64>,
        Option<f64>,
        Option<f64>,
        Option<f64>,
    ) = conn
        .query_row(
            "SELECT date_taken, iso, aperture, shutter, ev100 FROM photos WHERE filename = 'shot.jpg'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .unwrap();

    assert_eq!(date_taken, "2025-06-15 14:30:00");
    assert_eq!(iso, Some(100));
    assert!((aperture.unwrap() - 8.0).abs() < 1e-6);
    assert!((shutter.unwrap() - 0.004).abs() < 1e-6);
    assert_eq!(ev100, Some(13.97));
}

// Covers: SPEC-002 AC-4
#[test]
fn ac4_missing_exif_falls_back_to_mtime_and_invalid_ev_returns_none() {
    assert_eq!(compute_ev100(0.0, 0.004, 100), None);
    assert_eq!(compute_ev100(-2.8, 0.004, 100), None);
    assert_eq!(compute_ev100(2.8, 0.0, 100), None);
    assert_eq!(compute_ev100(2.8, -0.01, 100), None);
    assert_eq!(compute_ev100(2.8, 0.01, 0), None);
    assert_eq!(compute_ev100(2.8, 0.01, -100), None);

    let dir = TempDir::new().unwrap();
    let img = RgbImage::from_pixel(100, 100, Rgb([50, 50, 50]));
    img.save(dir.path().join("no_exif.png")).unwrap();

    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    indexer.scan_directory(|_, _| {}, &cancel).unwrap();

    let conn = Connection::open(indexer.db_path()).unwrap();
    let (date_taken, ev100): (String, Option<f64>) = conn
        .query_row(
            "SELECT date_taken, ev100 FROM photos WHERE filename = 'no_exif.png'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();

    assert_eq!(
        date_taken.len(),
        19,
        "expected YYYY-MM-DD HH:MM:SS, got {date_taken}"
    );
    assert_eq!(&date_taken[4..5], "-");
    assert_eq!(&date_taken[7..8], "-");
    assert_eq!(&date_taken[10..11], " ");
    assert_eq!(&date_taken[13..14], ":");
    assert_eq!(ev100, None);
}
