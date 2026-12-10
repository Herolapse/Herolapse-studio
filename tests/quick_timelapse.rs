use std::fs;
use std::sync::atomic::AtomicBool;

use herolapse_studio::core::indexer::PhotoIndexer;
use herolapse_studio::core::quick_timelapse::{
    blend_frames_50_50, compute_sampling_plan, render_timelapse, TimelapseConfig,
};
use herolapse_studio::error::AppError;
use image::{Rgb, RgbImage};
use rusqlite::{params, Connection};
use tempfile::TempDir;

// Covers: SPEC-006 AC-1
#[test]
fn ac1_sampling_plan_with_and_without_fade() {
    let no_fade = compute_sampling_plan(100, 1.0, 10.0, false).unwrap();
    assert_eq!(no_fade.sampled_indices.len(), 10);
    assert_eq!(*no_fade.sampled_indices.first().unwrap(), 0);
    assert_eq!(*no_fade.sampled_indices.last().unwrap(), 99);
    assert_eq!(no_fade.total_output_frames, 10);

    let with_fade = compute_sampling_plan(100, 1.0, 10.0, true).unwrap();
    assert_eq!(with_fade.sampled_indices.len(), 6);
    assert_eq!(*with_fade.sampled_indices.first().unwrap(), 0);
    assert_eq!(*with_fade.sampled_indices.last().unwrap(), 99);
    assert_eq!(with_fade.total_output_frames, 11);
}

// Covers: SPEC-006 AC-2
#[test]
fn ac2_blend_frames_50_50_and_length_mismatch() {
    let a = vec![0u8, 100, 200];
    let b = vec![100u8, 200, 50];
    assert_eq!(blend_frames_50_50(&a, &b).unwrap(), vec![50u8, 150, 125]);

    assert!(matches!(
        blend_frames_50_50(&a, &[1, 2]),
        Err(AppError::InvalidInput(_))
    ));
}

// Covers: SPEC-006 AC-3
#[test]
fn ac3_render_timelapse_end_to_end_with_fade() {
    let src_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();
    let out_mp4 = out_dir.path().join("preview.mp4");

    for i in 0..5u8 {
        let img = RgbImage::from_pixel(160, 120, Rgb([i * 50, 100, 255 - i * 40]));
        img.save(src_dir.path().join(format!("frame_{i:02}.png")))
            .unwrap();
    }

    let cfg = TimelapseConfig {
        duration_secs: 0.5,
        fps: 10.0,
        anti_flicker_fade: true,
        width: 160,
        height: 120,
        ..TimelapseConfig::default()
    };

    let cancel = AtomicBool::new(false);
    let report = render_timelapse(src_dir.path(), &out_mp4, &cfg, |_, _| {}, &cancel).unwrap();

    assert!(!report.cancelled);
    assert_eq!(report.rendered_frames, 5);
    assert_eq!(report.total_frames, 5);
    assert!(out_mp4.is_file());
    assert!(fs::metadata(&out_mp4).unwrap().len() > 0);
}

// Covers: SPEC-006 AC-4
#[test]
fn ac4_render_timelapse_follows_cache_db_date_taken_order() {
    let src_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();
    let out_mp4 = out_dir.path().join("ordered.mp4");

    // z_first.png is a valid image with an EARLIER date_taken in DB
    // a_second.png is corrupted with a LATER date_taken in DB
    // If alphabetical order were used for 1 frame, a_second.png would be picked and fail.
    // Because DB date_taken order is used, z_first.png is picked as index 0 and succeeds!
    RgbImage::from_pixel(160, 120, Rgb([20, 200, 20]))
        .save(src_dir.path().join("z_first.png"))
        .unwrap();
    fs::write(src_dir.path().join("a_second.png"), b"corrupt-not-an-image").unwrap();

    let indexer = PhotoIndexer::new(src_dir.path()).unwrap();
    let conn = Connection::open(indexer.db_path()).unwrap();
    conn.execute(
        "INSERT INTO photos (filename, date_taken, sharpness_score, thumbnail)
         VALUES (?1, ?2, 10.0, X'FFD8FFD9')",
        params!["z_first.png", "2024-01-01 08:00:00"],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO photos (filename, date_taken, sharpness_score, thumbnail)
         VALUES (?1, ?2, 10.0, X'FFD8FFD9')",
        params!["a_second.png", "2024-01-02 08:00:00"],
    )
    .unwrap();

    let cfg = TimelapseConfig {
        duration_secs: 0.1,
        fps: 10.0, // K = 1 -> picks index 0 only
        anti_flicker_fade: false,
        width: 160,
        height: 120,
        ..TimelapseConfig::default()
    };

    let cancel = AtomicBool::new(false);
    let report = render_timelapse(src_dir.path(), &out_mp4, &cfg, |_, _| {}, &cancel).unwrap();
    assert!(!report.cancelled);
    assert_eq!(report.rendered_frames, 1);
    assert!(out_mp4.is_file());
}

// Covers: SPEC-006 AC-5
#[test]
fn ac5_cancellation_removes_partial_output() {
    let src_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();
    let out_mp4 = out_dir.path().join("cancelled.mp4");

    RgbImage::from_pixel(160, 120, Rgb([10, 20, 30]))
        .save(src_dir.path().join("f1.png"))
        .unwrap();

    let cfg = TimelapseConfig {
        duration_secs: 1.0,
        fps: 10.0,
        anti_flicker_fade: false,
        width: 160,
        height: 120,
        ..TimelapseConfig::default()
    };

    let cancel = AtomicBool::new(true);
    let report = render_timelapse(src_dir.path(), &out_mp4, &cfg, |_, _| {}, &cancel).unwrap();
    assert!(report.cancelled);
    assert!(!out_mp4.exists(), "partial mp4 must be deleted on cancel");
}

// Covers: SPEC-006 AC-6
#[test]
fn ac6_invalid_config_empty_dir_and_missing_ffmpeg() {
    let empty_dir = TempDir::new().unwrap();
    let src_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();
    let out_mp4 = out_dir.path().join("out.mp4");
    let cancel = AtomicBool::new(false);

    RgbImage::from_pixel(160, 120, Rgb([10, 20, 30]))
        .save(src_dir.path().join("f1.png"))
        .unwrap();

    // duration_secs = 0.0
    let bad_dur = TimelapseConfig {
        duration_secs: 0.0,
        ..TimelapseConfig::default()
    };
    assert!(matches!(
        render_timelapse(src_dir.path(), &out_mp4, &bad_dur, |_, _| {}, &cancel),
        Err(AppError::InvalidInput(_))
    ));

    // Odd width
    let bad_w = TimelapseConfig {
        width: 101,
        ..TimelapseConfig::default()
    };
    assert!(matches!(
        render_timelapse(src_dir.path(), &out_mp4, &bad_w, |_, _| {}, &cancel),
        Err(AppError::InvalidInput(_))
    ));

    // Empty source_dir
    let ok_cfg = TimelapseConfig {
        duration_secs: 1.0,
        fps: 10.0,
        width: 160,
        height: 120,
        ..TimelapseConfig::default()
    };
    assert!(matches!(
        render_timelapse(empty_dir.path(), &out_mp4, &ok_cfg, |_, _| {}, &cancel),
        Err(AppError::InvalidInput(_))
    ));

    // Missing ffmpeg binary
    let bad_bin = TimelapseConfig {
        ffmpeg_bin: "nonexistent-ffmpeg-binary-xyz".into(),
        ..ok_cfg
    };
    assert!(matches!(
        render_timelapse(src_dir.path(), &out_mp4, &bad_bin, |_, _| {}, &cancel),
        Err(AppError::ExternalTool(_))
    ));
}
