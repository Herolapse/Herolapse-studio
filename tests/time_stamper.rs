use std::fs::{self, File};
use std::io::{BufReader, Cursor};
use std::sync::atomic::AtomicBool;

use exif::{In, Reader as ExifReader, Tag};
use herolapse_studio::core::time_stamper::{
    format_exif_timestamp, resolve_timestamp_origin, stamp_directory, stamp_single_image,
    WatermarkConfig, WatermarkPosition,
};
use herolapse_studio::error::AppError;
use image::{ImageFormat, Rgb, RgbImage};
use tempfile::TempDir;

fn build_black_jpeg_with_date(width: u32, height: u32, date_original: &str) -> Vec<u8> {
    let img = RgbImage::from_pixel(width, height, Rgb([0, 0, 0]));
    let mut raw_jpeg = Vec::new();
    img.write_to(&mut Cursor::new(&mut raw_jpeg), ImageFormat::Jpeg)
        .expect("encode base jpeg");

    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"MM");
    tiff.extend_from_slice(&42u16.to_be_bytes());
    tiff.extend_from_slice(&8u32.to_be_bytes());

    // IFD0: 1 entry (ExifIFDPointer = 0x8769)
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&0x8769u16.to_be_bytes());
    tiff.extend_from_slice(&4u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&26u32.to_be_bytes());
    tiff.extend_from_slice(&0u32.to_be_bytes());

    // ExifIFD at offset 26: 1 entry (DateTimeOriginal = 0x9003)
    let data_start: u32 = 26 + 2 + 12 + 4; // 44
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

fn has_red_pixels_in_rect(img: &RgbImage, x0: u32, y0: u32, x1: u32, y1: u32) -> bool {
    for y in y0..y1 {
        for x in x0..x1 {
            let p = img.get_pixel(x, y);
            if p[0] > 180 && p[1] < 80 && p[2] < 80 {
                return true;
            }
        }
    }
    false
}

fn read_date_time_original(path: &std::path::Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let exif = ExifReader::new().read_from_container(&mut reader).ok()?;
    let field = exif.get_field(Tag::DateTimeOriginal, In::PRIMARY)?;
    let raw = field.display_value().to_string();
    Some(raw.trim().trim_matches('"').to_string())
}

// Covers: SPEC-004 AC-1
#[test]
fn ac1_format_exif_timestamp_valid_and_invalid() {
    assert_eq!(
        format_exif_timestamp("2025:06:15 14:30:05").unwrap(),
        "2025/06/15\n14:30:05"
    );
    assert!(matches!(
        format_exif_timestamp("invalid-date"),
        Err(AppError::InvalidInput(_))
    ));
}

// Covers: SPEC-004 AC-2
#[test]
fn ac2_stamp_single_image_renders_at_normalized_coords_and_preserves_exif() {
    let dir = TempDir::new().unwrap();
    let input_path = dir.path().join("src.jpg");
    let out_tl = dir.path().join("out_tl.jpg");
    let out_br = dir.path().join("out_br.jpg");

    fs::write(
        &input_path,
        build_black_jpeg_with_date(800, 600, "2025:06:15 14:30:05"),
    )
    .unwrap();

    // Top-left placement
    let cfg_tl = WatermarkConfig {
        position: WatermarkPosition::Normalized {
            x_pct: 0.05,
            y_pct: 0.05,
        },
        ..WatermarkConfig::default()
    };
    assert!(stamp_single_image(&input_path, &out_tl, &cfg_tl).unwrap());
    let img_tl = image::open(&out_tl).unwrap().to_rgb8();
    assert!(
        has_red_pixels_in_rect(&img_tl, 0, 0, 400, 300),
        "expected red watermark pixels in top-left quadrant"
    );
    let dt_tl = read_date_time_original(&out_tl).expect("EXIF must be preserved");
    assert!(dt_tl.contains("2025") && dt_tl.contains("14:30:05"));

    // Default bottom-right placement
    let cfg_br = WatermarkConfig::default();
    assert!(stamp_single_image(&input_path, &out_br, &cfg_br).unwrap());
    let img_br = image::open(&out_br).unwrap().to_rgb8();
    assert!(
        has_red_pixels_in_rect(&img_br, 400, 300, 800, 600),
        "expected red watermark pixels in bottom-right quadrant"
    );
    let dt_br = read_date_time_original(&out_br).expect("EXIF must be preserved");
    assert!(dt_br.contains("2025") && dt_br.contains("14:30:05"));
}

// Covers: SPEC-004 AC-3
#[test]
fn ac3_resolve_timestamp_origin_clamping_and_absolute() {
    let clamped = resolve_timestamp_origin(
        800,
        600,
        200,
        80,
        &WatermarkPosition::Normalized {
            x_pct: 1.0,
            y_pct: 1.0,
        },
    );
    assert_eq!(clamped, (600, 520));

    let abs = resolve_timestamp_origin(
        800,
        600,
        200,
        80,
        &WatermarkPosition::Absolute { x: 42, y: 99 },
    );
    assert_eq!(abs, (42, 99));
}

// Covers: SPEC-004 AC-4
#[test]
fn ac4_stamp_directory_batch_processing_and_filtering() {
    let in_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();

    let valid_jpg = build_black_jpeg_with_date(320, 240, "2025:06:15 14:30:05");
    for i in 0..4 {
        fs::write(in_dir.path().join(format!("ok_{i}.jpg")), &valid_jpg).unwrap();
    }
    // 1 JPEG without EXIF
    RgbImage::from_pixel(320, 240, Rgb([0, 0, 0]))
        .save(in_dir.path().join("no_exif.jpeg"))
        .unwrap();
    // 1 PNG (ignored)
    RgbImage::from_pixel(320, 240, Rgb([0, 0, 0]))
        .save(in_dir.path().join("ignore.png"))
        .unwrap();

    let cancel = AtomicBool::new(false);
    let report = stamp_directory(
        in_dir.path(),
        out_dir.path(),
        &WatermarkConfig::default(),
        |_, _, _, _| {},
        &cancel,
    )
    .unwrap();

    assert_eq!(report.total, 5);
    assert_eq!(report.succeeded, 4);
    assert_eq!(report.failed, 1);
    assert!(!report.cancelled);
    for i in 0..4 {
        assert!(out_dir.path().join(format!("ok_{i}.jpg")).is_file());
    }
}

// Covers: SPEC-004 AC-5
#[test]
fn ac5_stamp_directory_cancellation() {
    let in_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();
    fs::write(
        in_dir.path().join("a.jpg"),
        build_black_jpeg_with_date(160, 120, "2025:06:15 14:30:05"),
    )
    .unwrap();

    let cancel = AtomicBool::new(true);
    let report = stamp_directory(
        in_dir.path(),
        out_dir.path(),
        &WatermarkConfig::default(),
        |_, _, _, _| {},
        &cancel,
    )
    .unwrap();

    assert!(report.cancelled);
    assert_eq!(report.succeeded, 0);
}

// Covers: SPEC-004 AC-6
#[test]
fn ac6_validation_rejects_same_dir_missing_dir_bad_quality_and_bad_coords() {
    let dir = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let cancel = AtomicBool::new(false);

    // Same input and output dir
    assert!(matches!(
        stamp_directory(
            dir.path(),
            dir.path(),
            &WatermarkConfig::default(),
            |_, _, _, _| {},
            &cancel
        ),
        Err(AppError::InvalidInput(_))
    ));

    // Non-existent input dir
    assert!(matches!(
        stamp_directory(
            dir.path().join("missing"),
            out.path(),
            &WatermarkConfig::default(),
            |_, _, _, _| {},
            &cancel
        ),
        Err(AppError::InvalidInput(_))
    ));

    // Quality == 0
    let bad_q = WatermarkConfig {
        jpeg_quality: 0,
        ..WatermarkConfig::default()
    };
    assert!(matches!(
        stamp_directory(dir.path(), out.path(), &bad_q, |_, _, _, _| {}, &cancel),
        Err(AppError::InvalidInput(_))
    ));

    // Out-of-bounds normalized coordinate
    let bad_pos = WatermarkConfig {
        position: WatermarkPosition::Normalized {
            x_pct: 1.5,
            y_pct: 0.5,
        },
        ..WatermarkConfig::default()
    };
    assert!(matches!(
        stamp_directory(dir.path(), out.path(), &bad_pos, |_, _, _, _| {}, &cancel),
        Err(AppError::InvalidInput(_))
    ));
}
