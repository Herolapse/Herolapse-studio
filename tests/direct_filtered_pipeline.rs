use std::fs;
use std::io::Cursor;
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::{Duration, Instant};

use herolapse_studio::core::quick_timelapse::{render_timelapse_from_list, TimelapseConfig};
use herolapse_studio::core::sequence_builder::{build_sequence_from_list, SequenceMode};
use herolapse_studio::core::time_stamper::{stamp_file_list, WatermarkConfig};
use herolapse_studio::error::AppError;
use herolapse_studio::ui::app::{ActiveTab, HerolapseApp};
use herolapse_studio::ui::i18n::Language;
use image::{ImageFormat, Rgb, RgbImage};
use tempfile::TempDir;

fn build_jpeg_with_exif(color: [u8; 3], date_original: &str) -> Vec<u8> {
    let img = RgbImage::from_pixel(160, 120, Rgb(color));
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

    let data_start: u32 = 80;
    tiff.extend_from_slice(&4u16.to_be_bytes());
    tiff.extend_from_slice(&0x829Au16.to_be_bytes());
    tiff.extend_from_slice(&5u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&data_start.to_be_bytes());

    tiff.extend_from_slice(&0x829Du16.to_be_bytes());
    tiff.extend_from_slice(&5u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&(data_start + 8).to_be_bytes());

    tiff.extend_from_slice(&0x8827u16.to_be_bytes());
    tiff.extend_from_slice(&3u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&100u16.to_be_bytes());
    tiff.extend_from_slice(&0u16.to_be_bytes());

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

// Covers: SPEC-013 AC-1
#[test]
fn ac1_stamp_file_list_processes_only_selected_files() {
    let in_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();
    let jpg = build_jpeg_with_exif([10, 10, 10], "2025:06:15 14:30:05");
    for i in 0..5 {
        fs::write(in_dir.path().join(format!("p_{i}.jpg")), &jpg).unwrap();
    }

    let selected = vec!["p_1.jpg".to_string(), "p_3.jpg".to_string()];
    let cancel = AtomicBool::new(false);
    let report = stamp_file_list(
        in_dir.path(),
        &selected,
        out_dir.path(),
        &WatermarkConfig::default(),
        |_, _, _, _| {},
        &cancel,
    )
    .unwrap();

    assert_eq!(report.total, 2);
    assert_eq!(report.succeeded, 2);
    assert!(out_dir.path().join("p_1.jpg").is_file());
    assert!(out_dir.path().join("p_3.jpg").is_file());
    assert!(!out_dir.path().join("p_0.jpg").exists());
}

// Covers: SPEC-013 AC-2
#[test]
fn ac2_build_sequence_from_list_preserves_given_order() {
    let in_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();

    fs::write(
        in_dir.path().join("a.jpg"),
        build_jpeg_with_exif([0, 220, 0], "2025:06:15 10:00:00"),
    )
    .unwrap();
    fs::write(
        in_dir.path().join("b.jpg"),
        build_jpeg_with_exif([50, 50, 50], "2025:06:15 10:01:00"),
    )
    .unwrap();
    fs::write(
        in_dir.path().join("c.jpg"),
        build_jpeg_with_exif([220, 0, 0], "2025:06:15 10:02:00"),
    )
    .unwrap();
    fs::write(
        in_dir.path().join("d.jpg"),
        build_jpeg_with_exif([50, 50, 50], "2025:06:15 10:03:00"),
    )
    .unwrap();
    fs::write(
        in_dir.path().join("e.jpg"),
        build_jpeg_with_exif([0, 0, 220], "2025:06:15 10:04:00"),
    )
    .unwrap();

    let selected = vec!["c.jpg".into(), "a.jpg".into(), "e.jpg".into()];
    let cancel = AtomicBool::new(false);
    let report = build_sequence_from_list(
        in_dir.path(),
        &selected,
        SequenceMode::CopyTo(out_dir.path().to_path_buf()),
        "sel",
        |_, _, _| {},
        &cancel,
    )
    .unwrap();

    assert_eq!(report.total, 3);
    assert_eq!(report.processed, 3);
    assert!(out_dir.path().join("sel_1.jpg").is_file());
    assert!(out_dir.path().join("sel_2.jpg").is_file());
    assert!(out_dir.path().join("sel_3.jpg").is_file());
    assert!(!out_dir.path().join("sel_4.jpg").exists());

    // Verify exact order: red (c.jpg), green (a.jpg), blue (e.jpg)
    let p1 = image::open(out_dir.path().join("sel_1.jpg"))
        .unwrap()
        .to_rgb8();
    let p2 = image::open(out_dir.path().join("sel_2.jpg"))
        .unwrap()
        .to_rgb8();
    let p3 = image::open(out_dir.path().join("sel_3.jpg"))
        .unwrap()
        .to_rgb8();
    assert!(p1.get_pixel(80, 60)[0] > 180);
    assert!(p2.get_pixel(80, 60)[1] > 180);
    assert!(p3.get_pixel(80, 60)[2] > 180);
}

// Covers: SPEC-013 AC-3
#[test]
fn ac3_render_timelapse_from_list_and_empty_rejection() {
    let src_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();
    let out_mp4 = out_dir.path().join("filtered.mp4");

    for i in 0..5u8 {
        RgbImage::from_pixel(160, 120, Rgb([i * 50, 100, 150]))
            .save(src_dir.path().join(format!("f_{i}.png")))
            .unwrap();
    }

    let cfg = TimelapseConfig {
        duration_secs: 0.2,
        fps: 10.0,
        anti_flicker_fade: false,
        width: 160,
        height: 120,
        ..TimelapseConfig::default()
    };
    let cancel = AtomicBool::new(false);

    let selected = vec!["f_1.png".into(), "f_4.png".into()];
    let report = render_timelapse_from_list(
        src_dir.path(),
        &selected,
        &out_mp4,
        &cfg,
        |_, _| {},
        &cancel,
    )
    .unwrap();
    assert_eq!(report.rendered_frames, 2);
    assert!(fs::metadata(&out_mp4).unwrap().len() > 0);

    // Empty slice rejected
    assert!(matches!(
        render_timelapse_from_list(src_dir.path(), &[], &out_mp4, &cfg, |_, _| {}, &cancel),
        Err(AppError::InvalidInput(_))
    ));
}

// Covers: SPEC-013 AC-4
#[test]
fn ac4_path_traversal_rejected_across_all_filtered_list_engines() {
    let in_dir = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();
    let bad = vec!["../escape.jpg".to_string()];
    let cancel = AtomicBool::new(false);

    assert!(matches!(
        stamp_file_list(
            in_dir.path(),
            &bad,
            out_dir.path(),
            &WatermarkConfig::default(),
            |_, _, _, _| {},
            &cancel
        ),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        build_sequence_from_list(
            in_dir.path(),
            &bad,
            SequenceMode::CopyTo(out_dir.path().to_path_buf()),
            "sel",
            |_, _, _| {},
            &cancel
        ),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        render_timelapse_from_list(
            in_dir.path(),
            &bad,
            out_dir.path().join("out.mp4"),
            &TimelapseConfig {
                width: 160,
                height: 120,
                ..TimelapseConfig::default()
            },
            |_, _| {},
            &cancel
        ),
        Err(AppError::InvalidInput(_))
    ));
}

// Covers: SPEC-013 AC-5
#[test]
fn ac5_hero_select_handoff_honors_exclusions_and_renders_cleanly() {
    let dir = TempDir::new().unwrap();
    for i in 0..3 {
        let dt = format!("2025:06:02 10:0{i}:00");
        fs::write(
            dir.path().join(format!("shot_{i}.jpg")),
            build_jpeg_with_exif([80, 120, 160], &dt),
        )
        .unwrap();
    }

    let mut app = HerolapseApp::new_headless();
    app.start_hero_scan(dir.path().to_path_buf());
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.is_hero_busy() && Instant::now() < deadline {
        app.poll_worker_events();
        thread::sleep(Duration::from_millis(20));
    }
    app.poll_worker_events();
    app.apply_hero_filters();
    assert_eq!(app.hero_total_filtered(), 3);

    // Exclude 1 frame via Lightbox
    app.open_lightbox_at(0);
    app.toggle_lightbox_exclude();
    app.close_lightbox();
    assert_eq!(app.hero_total_filtered(), 2);

    // Handoff to Quick Timelapse -> 2 active filtered photos
    app.send_hero_to_quick_timelapse();
    assert_eq!(
        app.active_filtered_handoff_count(ActiveTab::QuickTimelapse),
        Some(2)
    );

    let ctx = egui::Context::default();
    for lang in [Language::En, Language::It] {
        app.set_language(lang);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            app.render_ui(ctx);
        });
        assert!(!output.shapes.is_empty());
    }
}
