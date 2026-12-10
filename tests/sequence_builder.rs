use std::fs;
use std::io::Cursor;
use std::sync::atomic::AtomicBool;

use herolapse_studio::core::sequence_builder::{build_sequence, SequenceMode};
use herolapse_studio::error::AppError;
use image::{ImageFormat, Rgb, RgbImage};
use tempfile::TempDir;

fn build_colored_jpeg_with_date(color: [u8; 3], date_original: &str) -> Vec<u8> {
    let img = RgbImage::from_pixel(16, 16, Rgb(color));
    let mut raw_jpeg = Vec::new();
    img.write_to(&mut Cursor::new(&mut raw_jpeg), ImageFormat::Jpeg)
        .unwrap();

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

    let data_start: u32 = 44;
    let mut dt_bytes = date_original.as_bytes().to_vec();
    dt_bytes.push(0);
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&0x9003u16.to_be_bytes());
    tiff.extend_from_slice(&2u16.to_be_bytes());
    tiff.extend_from_slice(&(dt_bytes.len() as u32).to_be_bytes());
    tiff.extend_from_slice(&data_start.to_be_bytes());
    tiff.extend_from_slice(&0u32.to_be_bytes());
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

// Covers: SPEC-005 AC-1
#[test]
fn ac1_copy_to_sorts_chronologically_with_dynamic_padding_and_mtime_fallback() {
    let in_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();

    // 8 JPEGs with EXIF dates in 2020 (out of alphabetical order)
    for i in 0..8u8 {
        let rev = 8 - i;
        let date = format!("2020:01:0{rev} 12:00:00");
        let name = format!("z_{i:02}.JPG");
        fs::write(
            in_dir.path().join(&name),
            build_colored_jpeg_with_date([rev * 20, 0, 0], &date),
        )
        .unwrap();
    }
    // 2 PNGs without EXIF (mtime in current year > 2020 -> sorted after the 8 JPEGs)
    RgbImage::from_pixel(16, 16, Rgb([0, 255, 0]))
        .save(in_dir.path().join("fallback_a.png"))
        .unwrap();
    RgbImage::from_pixel(16, 16, Rgb([0, 0, 255]))
        .save(in_dir.path().join("fallback_b.png"))
        .unwrap();
    // 1 unsupported text file (ignored)
    fs::write(in_dir.path().join("readme.txt"), "skip").unwrap();

    let cancel = AtomicBool::new(false);
    let report = build_sequence(
        in_dir.path(),
        SequenceMode::CopyTo(out_dir.path().to_path_buf()),
        "hero",
        |_, _, _| {},
        &cancel,
    )
    .unwrap();

    assert_eq!(report.total, 10);
    assert_eq!(report.processed, 10);
    assert!(!report.cancelled);

    // 2-digit padding for 10 files: hero_01.jpg .. hero_08.jpg, hero_09.png, hero_10.png
    for i in 1..=8 {
        assert!(
            out_dir.path().join(format!("hero_{i:02}.jpg")).is_file(),
            "missing hero_{i:02}.jpg"
        );
    }
    assert!(out_dir.path().join("hero_09.png").is_file());
    assert!(out_dir.path().join("hero_10.png").is_file());

    // First image should have the earliest date (rev=1 -> red ~20)
    let first = image::open(out_dir.path().join("hero_01.jpg"))
        .unwrap()
        .to_rgb8();
    let eighth = image::open(out_dir.path().join("hero_08.jpg"))
        .unwrap()
        .to_rgb8();
    assert!(
        first.get_pixel(8, 8)[0] < eighth.get_pixel(8, 8)[0],
        "expected chronological order from darkest red to brightest red"
    );

    // Originals untouched
    assert!(in_dir.path().join("z_00.JPG").is_file());
    assert!(in_dir.path().join("fallback_a.png").is_file());
}

// Covers: SPEC-005 AC-2
#[test]
fn ac2_identical_timestamps_break_ties_by_filename_asc() {
    let in_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();

    fs::write(
        in_dir.path().join("b.jpg"),
        build_colored_jpeg_with_date([200, 0, 0], "2025:06:15 10:00:00"),
    )
    .unwrap();
    fs::write(
        in_dir.path().join("a.jpg"),
        build_colored_jpeg_with_date([0, 200, 0], "2025:06:15 10:00:00"),
    )
    .unwrap();

    let cancel = AtomicBool::new(false);
    build_sequence(
        in_dir.path(),
        SequenceMode::CopyTo(out_dir.path().to_path_buf()),
        "tie",
        |_, _, _| {},
        &cancel,
    )
    .unwrap();

    let first = image::open(out_dir.path().join("tie_1.jpg"))
        .unwrap()
        .to_rgb8();
    let second = image::open(out_dir.path().join("tie_2.jpg"))
        .unwrap()
        .to_rgb8();
    // a.jpg is green, b.jpg is red
    assert!(first.get_pixel(8, 8)[1] > first.get_pixel(8, 8)[0]);
    assert!(second.get_pixel(8, 8)[0] > second.get_pixel(8, 8)[1]);
}

// Covers: SPEC-005 AC-3
#[test]
fn ac3_in_place_rename_swaps_colliding_names_safely() {
    let dir = TempDir::new().unwrap();

    // seq_1.jpg is NEWER (red), seq_2.jpg is OLDER (green)
    fs::write(
        dir.path().join("seq_1.jpg"),
        build_colored_jpeg_with_date([220, 0, 0], "2025:06:16 10:00:00"),
    )
    .unwrap();
    fs::write(
        dir.path().join("seq_2.jpg"),
        build_colored_jpeg_with_date([0, 220, 0], "2025:06:15 10:00:00"),
    )
    .unwrap();

    let cancel = AtomicBool::new(false);
    let report = build_sequence(
        dir.path(),
        SequenceMode::InPlace,
        "seq",
        |_, _, _| {},
        &cancel,
    )
    .unwrap();

    assert_eq!(report.total, 2);
    assert_eq!(report.processed, 2);
    assert!(!report.cancelled);

    // After swap: seq_1.jpg must be OLDER (green), seq_2.jpg must be NEWER (red)
    let first = image::open(dir.path().join("seq_1.jpg")).unwrap().to_rgb8();
    let second = image::open(dir.path().join("seq_2.jpg")).unwrap().to_rgb8();
    assert!(first.get_pixel(8, 8)[1] > first.get_pixel(8, 8)[0]);
    assert!(second.get_pixel(8, 8)[0] > second.get_pixel(8, 8)[1]);

    // No leftover TMP_RENAME_* files
    for entry in fs::read_dir(dir.path()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().to_string();
        assert!(
            !name.starts_with("TMP_RENAME_"),
            "leftover temp file: {name}"
        );
    }
}

// Covers: SPEC-005 AC-4
#[test]
fn ac4_cancellation_leaves_directories_unmodified() {
    let in_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();

    fs::write(
        in_dir.path().join("orig.jpg"),
        build_colored_jpeg_with_date([100, 100, 100], "2025:06:15 10:00:00"),
    )
    .unwrap();

    let cancel = AtomicBool::new(true);
    let report = build_sequence(
        in_dir.path(),
        SequenceMode::CopyTo(out_dir.path().to_path_buf()),
        "hero",
        |_, _, _| {},
        &cancel,
    )
    .unwrap();

    assert!(report.cancelled);
    assert!(in_dir.path().join("orig.jpg").is_file());
    assert_eq!(fs::read_dir(out_dir.path()).unwrap().count(), 0);
}

// Covers: SPEC-005 AC-5
#[test]
fn ac5_validation_rejects_bad_prefix_missing_dir_and_same_copy_dir() {
    let dir = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let cancel = AtomicBool::new(false);

    // Empty prefix
    assert!(matches!(
        build_sequence(
            dir.path(),
            SequenceMode::CopyTo(out.path().to_path_buf()),
            "   ",
            |_, _, _| {},
            &cancel
        ),
        Err(AppError::InvalidInput(_))
    ));

    // Prefix with slash
    assert!(matches!(
        build_sequence(
            dir.path(),
            SequenceMode::CopyTo(out.path().to_path_buf()),
            "bad/prefix",
            |_, _, _| {},
            &cancel
        ),
        Err(AppError::InvalidInput(_))
    ));

    // Non-existent input_dir
    assert!(matches!(
        build_sequence(
            dir.path().join("nope"),
            SequenceMode::InPlace,
            "hero",
            |_, _, _| {},
            &cancel
        ),
        Err(AppError::InvalidInput(_))
    ));

    // CopyTo same directory as input_dir
    assert!(matches!(
        build_sequence(
            dir.path(),
            SequenceMode::CopyTo(dir.path().to_path_buf()),
            "hero",
            |_, _, _| {},
            &cancel
        ),
        Err(AppError::InvalidInput(_))
    ));
}
