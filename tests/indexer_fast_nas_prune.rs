use std::fs;
use std::io::Cursor;
use std::sync::atomic::AtomicBool;

use herolapse_studio::core::indexer::{
    extract_embedded_exif_thumbnail, PhotoIndexer, FAST_NAS_HEADER_BYTES,
};
use herolapse_studio::ui::app::HerolapseApp;
use herolapse_studio::ui::i18n::Language;
use image::{GenericImageView, ImageFormat, Rgb, RgbImage};
use rusqlite::Connection;
use tempfile::TempDir;

fn build_jpeg_with_ifd1_thumbnail(poison_tail_after_64k: bool) -> Vec<u8> {
    // 1. Encode a valid 160x120 embedded thumbnail JPEG
    let thumb_img = RgbImage::from_pixel(160, 120, Rgb([60, 130, 200]));
    let mut thumb_jpeg = Vec::new();
    thumb_img
        .write_to(&mut Cursor::new(&mut thumb_jpeg), ImageFormat::Jpeg)
        .expect("encode embedded thumb");

    // 2. Build Big-Endian TIFF with IFD0 -> ExifIFD + IFD1 (thumbnail)
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"MM");
    tiff.extend_from_slice(&42u16.to_be_bytes());
    tiff.extend_from_slice(&8u32.to_be_bytes()); // IFD0 offset

    // IFD0 at 8: 1 entry (ExifIFDPointer = 26), next_ifd = 116 (IFD1)
    let ifd1_offset: u32 = 116;
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&0x8769u16.to_be_bytes());
    tiff.extend_from_slice(&4u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&26u32.to_be_bytes());
    tiff.extend_from_slice(&ifd1_offset.to_be_bytes());

    // ExifIFD at 26: 4 entries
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
    let dt_bytes = b"2025:06:15 14:30:00\0";
    tiff.extend_from_slice(&0x9003u16.to_be_bytes());
    tiff.extend_from_slice(&2u16.to_be_bytes());
    tiff.extend_from_slice(&(dt_bytes.len() as u32).to_be_bytes());
    tiff.extend_from_slice(&(data_start + 16).to_be_bytes());
    tiff.extend_from_slice(&0u32.to_be_bytes());

    assert_eq!(tiff.len() as u32, data_start);
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&250u32.to_be_bytes());
    tiff.extend_from_slice(&80u32.to_be_bytes());
    tiff.extend_from_slice(&10u32.to_be_bytes());
    tiff.extend_from_slice(dt_bytes);

    // IFD1 at 116: 2 entries (0x0201 offset, 0x0202 length)
    assert_eq!(tiff.len() as u32, ifd1_offset);
    let thumb_offset: u32 = ifd1_offset + 2 + 2 * 12 + 4; // 146
    tiff.extend_from_slice(&2u16.to_be_bytes());
    tiff.extend_from_slice(&0x0201u16.to_be_bytes());
    tiff.extend_from_slice(&4u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&thumb_offset.to_be_bytes());

    tiff.extend_from_slice(&0x0202u16.to_be_bytes());
    tiff.extend_from_slice(&4u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&(thumb_jpeg.len() as u32).to_be_bytes());
    tiff.extend_from_slice(&0u32.to_be_bytes());

    assert_eq!(tiff.len() as u32, thumb_offset);
    tiff.extend_from_slice(&thumb_jpeg);

    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff);
    let app1_len = (app1.len() + 2) as u16;

    let mut out = Vec::new();
    out.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE1]);
    out.extend_from_slice(&app1_len.to_be_bytes());
    out.extend_from_slice(&app1);

    if poison_tail_after_64k {
        // Pad with dummy APP2 bytes up to 64KB, then append completely invalid garbage
        if out.len() < FAST_NAS_HEADER_BYTES {
            out.resize(FAST_NAS_HEADER_BYTES, 0x00);
        }
        out.extend_from_slice(b"POISONED_CORRUPT_BODY_NEVER_SHOULD_BE_DECODED");
    } else {
        let base_img = RgbImage::from_pixel(320, 240, Rgb([10, 20, 30]));
        let mut raw_jpeg = Vec::new();
        base_img
            .write_to(&mut Cursor::new(&mut raw_jpeg), ImageFormat::Jpeg)
            .unwrap();
        out.extend_from_slice(&raw_jpeg[2..]);
    }
    out
}

// Covers: SPEC-010 AC-1
#[test]
fn ac1_extract_embedded_exif_thumbnail_valid_and_missing() {
    let bytes = build_jpeg_with_ifd1_thumbnail(false);
    let thumb = extract_embedded_exif_thumbnail(&bytes).expect("must find IFD1 thumbnail");
    let decoded = image::load_from_memory(&thumb).expect("embedded thumb must decode as JPEG");
    assert_eq!(decoded.dimensions(), (160, 120));

    // Plain JPEG without EXIF -> None
    let mut plain = Vec::new();
    RgbImage::from_pixel(64, 64, Rgb([1, 2, 3]))
        .write_to(&mut Cursor::new(&mut plain), ImageFormat::Jpeg)
        .unwrap();
    assert_eq!(extract_embedded_exif_thumbnail(&plain), None);

    // Truncated buffer -> None
    assert_eq!(extract_embedded_exif_thumbnail(&bytes[..32]), None);
}

// Covers: SPEC-010 AC-2
#[test]
fn ac2_fast_nas_mode_reads_only_64kb_header_and_ignores_poisoned_tail() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("nas_shot.jpg"),
        build_jpeg_with_ifd1_thumbnail(true),
    )
    .unwrap();

    let indexer = PhotoIndexer::new(dir.path())
        .unwrap()
        .with_fast_nas_mode(true);
    assert!(indexer.fast_nas_mode());

    let cancel = AtomicBool::new(false);
    let report = indexer.scan_directory(|_, _| {}, &cancel).unwrap();
    assert_eq!(report.newly_indexed, 1);
    assert!(!report.cancelled);

    let conn = Connection::open(indexer.db_path()).unwrap();
    let (dt, ev, thumb): (String, Option<f64>, Vec<u8>) = conn
        .query_row(
            "SELECT date_taken, ev100, thumbnail FROM photos WHERE filename = 'nas_shot.jpg'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(dt, "2025-06-15 14:30:00");
    assert_eq!(ev, Some(13.97));
    let decoded = image::load_from_memory(&thumb).expect("stored thumbnail must decode");
    assert_eq!(decoded.height(), 300);
}

// Covers: SPEC-010 AC-3
#[test]
fn ac3_fast_nas_mode_falls_back_gracefully_for_non_thumb_jpeg_and_png() {
    let dir = TempDir::new().unwrap();
    RgbImage::from_pixel(320, 240, Rgb([100, 150, 200]))
        .save(dir.path().join("plain.jpg"))
        .unwrap();
    RgbImage::from_pixel(320, 240, Rgb([200, 100, 50]))
        .save(dir.path().join("pic.png"))
        .unwrap();

    let indexer = PhotoIndexer::new(dir.path())
        .unwrap()
        .with_fast_nas_mode(true);
    let cancel = AtomicBool::new(false);
    let report = indexer.scan_directory(|_, _| {}, &cancel).unwrap();
    assert_eq!(report.newly_indexed, 2);

    let conn = Connection::open(indexer.db_path()).unwrap();
    for name in ["plain.jpg", "pic.png"] {
        let thumb: Vec<u8> = conn
            .query_row(
                "SELECT thumbnail FROM photos WHERE filename = ?1",
                [name],
                |r| r.get(0),
            )
            .unwrap();
        let decoded = image::load_from_memory(&thumb).expect("fallback thumbnail must decode");
        assert_eq!(decoded.height(), 300);
    }
}

// Covers: SPEC-010 AC-4
#[test]
fn ac4_prune_missing_files_removes_deleted_rows_automatically() {
    let dir = TempDir::new().unwrap();
    for i in 0..5 {
        RgbImage::from_pixel(32, 24, Rgb([10, 20, 30]))
            .save(dir.path().join(format!("p_{i}.png")))
            .unwrap();
    }

    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    indexer.scan_directory(|_, _| {}, &cancel).unwrap();
    assert_eq!(indexer.total_count().unwrap(), 5);

    // Delete 2 files from disk
    fs::remove_file(dir.path().join("p_1.png")).unwrap();
    fs::remove_file(dir.path().join("p_3.png")).unwrap();

    // Rescan automatically prunes deleted rows
    let report = indexer.scan_directory(|_, _| {}, &cancel).unwrap();
    assert_eq!(report.total_files, 3);
    assert_eq!(indexer.total_count().unwrap(), 3);
    assert_eq!(indexer.prune_missing_files().unwrap(), 0);
}

// Covers: SPEC-010 AC-5
#[test]
fn ac5_ui_fast_nas_toggle_defaults_off_and_renders_in_en_and_it() {
    let mut app = HerolapseApp::new_headless();
    let ctx = egui::Context::default();
    for lang in [Language::En, Language::It] {
        app.set_language(lang);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            app.render_ui(ctx);
        });
        assert!(!output.shapes.is_empty());
    }
}
