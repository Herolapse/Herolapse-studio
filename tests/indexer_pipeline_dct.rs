use std::fs;
use std::io::Cursor;
use std::sync::atomic::AtomicBool;

use herolapse_studio::core::indexer::{
    decode_downscaled_rgb, format_scan_throughput, PhotoIndexer, ScanOptions,
};
use herolapse_studio::error::AppError;
use image::{ImageFormat, Rgb, RgbImage};
use rusqlite::Connection;
use tempfile::TempDir;

fn encode_jpeg(w: u32, h: u32, color: [u8; 3]) -> Vec<u8> {
    let img = RgbImage::from_pixel(w, h, Rgb(color));
    let mut buf = Vec::new();
    img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Jpeg)
        .expect("encode jpeg");
    buf
}

fn encode_jpeg_with_exif(w: u32, h: u32, date_original: &str) -> Vec<u8> {
    let raw_jpeg = encode_jpeg(w, h, [80, 120, 160]);
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"MM");
    tiff.extend_from_slice(&42u16.to_be_bytes());
    tiff.extend_from_slice(&8u32.to_be_bytes());

    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&0x8769u16.to_be_bytes());
    tiff.extend_from_slice(&4u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&26u32.to_be_bytes());
    tiff.extend_from_slice(&0u32.to_be_bytes());

    let data_start: u32 = 80;
    tiff.extend_from_slice(&4u16.to_be_bytes());

    // ExposureTime 1/250
    tiff.extend_from_slice(&0x829Au16.to_be_bytes());
    tiff.extend_from_slice(&5u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&data_start.to_be_bytes());

    // FNumber 8.0
    tiff.extend_from_slice(&0x829Du16.to_be_bytes());
    tiff.extend_from_slice(&5u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&(data_start + 8).to_be_bytes());

    // ISO 100
    tiff.extend_from_slice(&0x8827u16.to_be_bytes());
    tiff.extend_from_slice(&3u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&100u16.to_be_bytes());
    tiff.extend_from_slice(&0u16.to_be_bytes());

    // DateTimeOriginal
    let mut dt_bytes = date_original.as_bytes().to_vec();
    dt_bytes.push(0);
    tiff.extend_from_slice(&0x9003u16.to_be_bytes());
    tiff.extend_from_slice(&2u16.to_be_bytes());
    tiff.extend_from_slice(&(dt_bytes.len() as u32).to_be_bytes());
    tiff.extend_from_slice(&(data_start + 16).to_be_bytes());
    tiff.extend_from_slice(&0u32.to_be_bytes());

    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&250u32.to_be_bytes());
    tiff.extend_from_slice(&80u32.to_be_bytes());
    tiff.extend_from_slice(&10u32.to_be_bytes());
    tiff.extend_from_slice(&dt_bytes);

    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff);
    let len = (app1.len() + 2) as u16;
    let mut out = Vec::with_capacity(raw_jpeg.len() + app1.len() + 4);
    out.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE1]);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&app1);
    out.extend_from_slice(&raw_jpeg[2..]);
    out
}

// Covers: SPEC-009 AC-1
#[test]
fn ac1_dct_downscaled_jpeg_and_fallback_png() {
    let big_jpg = encode_jpeg(3200, 2400, [40, 90, 140]);
    let (w, h, rgb) = decode_downscaled_rgb(&big_jpg).expect("DCT scaled decode");
    assert!(
        w <= 1600 && h <= 1200,
        "expected downscaled dims, got {w}x{h}"
    );
    assert_eq!(rgb.len(), (w * h * 3) as usize);
    let ratio = w as f64 / h as f64;
    assert!(
        (ratio - 4.0 / 3.0).abs() < 0.05,
        "aspect ratio drifted: {ratio}"
    );

    let small_jpg = encode_jpeg(120, 90, [10, 20, 30]);
    let (sw, sh, srgb) = decode_downscaled_rgb(&small_jpg).expect("small jpeg decode");
    assert_eq!((sw, sh), (120, 90));
    assert_eq!(srgb.len(), (sw * sh * 3) as usize);

    let mut png_bytes = Vec::new();
    RgbImage::from_pixel(320, 240, Rgb([200, 100, 50]))
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .unwrap();
    let (pw, ph, prgb) = decode_downscaled_rgb(&png_bytes).expect("png fallback decode");
    assert_eq!((pw, ph), (320, 240));
    assert_eq!(prgb.len(), (pw * ph * 3) as usize);
}

// Covers: SPEC-009 AC-2
#[test]
fn ac2_three_stage_pipeline_with_custom_options() {
    let dir = TempDir::new().unwrap();
    let template = encode_jpeg_with_exif(800, 600, "2025:06:15 14:30:00");
    for i in 0..60 {
        fs::write(dir.path().join(format!("p_{i:03}.jpg")), &template).unwrap();
    }

    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let opts = ScanOptions {
        io_workers: 2,
        io_queue_bound: 8,
        db_batch_size: 25,
    };
    let cancel = AtomicBool::new(false);
    let report = indexer
        .scan_directory_with_options(&opts, |_, _| {}, &cancel)
        .unwrap();

    assert_eq!(report.total_files, 60);
    assert_eq!(report.newly_indexed, 60);
    assert!(!report.cancelled);

    let conn = Connection::open(indexer.db_path()).unwrap();
    let (dt, ev, thumb): (String, Option<f64>, Vec<u8>) = conn
        .query_row(
            "SELECT date_taken, ev100, thumbnail FROM photos WHERE filename = 'p_000.jpg'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(dt, "2025-06-15 14:30:00");
    assert_eq!(ev, Some(13.97));
    let decoded = image::load_from_memory(&thumb).expect("valid thumbnail");
    assert_eq!(decoded.height(), 300);
}

// Covers: SPEC-009 AC-3
#[test]
fn ac3_invalid_scan_options_rejected() {
    let dir = TempDir::new().unwrap();
    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let cancel = AtomicBool::new(false);

    for bad in [
        ScanOptions {
            io_workers: 0,
            io_queue_bound: 8,
            db_batch_size: 10,
        },
        ScanOptions {
            io_workers: 2,
            io_queue_bound: 0,
            db_batch_size: 10,
        },
        ScanOptions {
            io_workers: 2,
            io_queue_bound: 8,
            db_batch_size: 0,
        },
    ] {
        assert!(matches!(
            indexer.scan_directory_with_options(&bad, |_, _| {}, &cancel),
            Err(AppError::InvalidInput(_))
        ));
    }
}

// Covers: SPEC-009 AC-4
#[test]
fn ac4_three_stage_pipeline_cancellation() {
    let dir = TempDir::new().unwrap();
    let template = encode_jpeg(160, 120, [10, 20, 30]);
    for i in 0..10 {
        fs::write(dir.path().join(format!("c_{i:02}.jpg")), &template).unwrap();
    }

    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let cancel = AtomicBool::new(true);
    let report = indexer
        .scan_directory_with_options(&ScanOptions::default(), |_, _| {}, &cancel)
        .unwrap();
    assert!(report.cancelled);
    assert_eq!(report.newly_indexed, 0);
}

// Covers: SPEC-009 AC-5
#[test]
fn ac5_format_scan_throughput_and_eta() {
    let s1 = format_scan_throughput(200, 1000, 2.0);
    assert!(s1.contains("100/s"), "expected 100/s, got {s1}");
    assert!(s1.contains("10s"), "expected 10s, got {s1}");

    let s2 = format_scan_throughput(100, 6000, 1.0);
    assert!(s2.contains("100/s"), "expected 100/s, got {s2}");
    assert!(s2.contains("1m"), "expected minutes in ETA, got {s2}");

    assert_eq!(format_scan_throughput(0, 100, 2.0), "");
    assert_eq!(format_scan_throughput(10, 100, 0.0), "");
    assert_eq!(format_scan_throughput(10, 100, -1.0), "");
}
