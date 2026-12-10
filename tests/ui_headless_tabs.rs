use std::fs;
use std::io::Cursor;
use std::thread;
use std::time::{Duration, Instant};

use herolapse_studio::ui::app::{ActiveTab, HerolapseApp};
use herolapse_studio::ui::i18n::Language;
use image::{ImageFormat, Rgb, RgbImage};
use tempfile::TempDir;

fn build_jpeg_with_exif_exposure(date_original: &str) -> Vec<u8> {
    let img = RgbImage::from_pixel(64, 48, Rgb([100, 120, 140]));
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

// Covers: SPEC-007 AC-2
#[test]
fn ac2_headless_render_all_tabs_in_en_and_it() {
    let mut app = HerolapseApp::new_headless();
    let ctx = egui::Context::default();

    let tabs = [
        ActiveTab::HeroSelect,
        ActiveTab::TimeStamper,
        ActiveTab::SequenceBuilder,
        ActiveTab::QuickTimelapse,
    ];
    let langs = [Language::En, Language::It];

    for lang in langs {
        app.set_language(lang);
        for tab in tabs {
            app.set_active_tab(tab);
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                app.render_ui(ctx);
            });
            assert!(
                !output.shapes.is_empty(),
                "expected non-empty egui shapes for {tab:?} ({lang:?})"
            );
        }
    }
}

// Covers: SPEC-007 AC-5
#[test]
fn ac5_hero_select_background_scan_and_filter_updates_state() {
    let dir = TempDir::new().unwrap();
    // 2025-06-02 is a Monday
    for i in 0..3 {
        let dt = format!("2025:06:02 10:0{i}:00");
        fs::write(
            dir.path().join(format!("shot_{i}.jpg")),
            build_jpeg_with_exif_exposure(&dt),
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
    assert!(!app.is_hero_busy(), "scan should have completed");

    app.apply_hero_filters();
    assert_eq!(app.hero_total_filtered(), 3);
    assert_eq!(app.hero_page_size(), 50);
    assert_eq!(app.hero_current_page(), 0);
}

// Covers: SPEC-007 AC-6
#[test]
fn ac6_invalid_tab_inputs_populate_errors_without_spawning_workers() {
    let mut app = HerolapseApp::new_headless();

    // Quick Timelapse: invalid duration
    app.set_quick_timelapse_duration("abc");
    app.start_quick_timelapse();
    assert!(!app.is_quick_timelapse_busy());
    assert!(app.quick_timelapse_error().is_some());

    // Sequence Builder: empty prefix
    app.set_sequence_prefix("   ");
    app.start_sequence_builder();
    assert!(!app.is_sequence_busy());
    assert!(app.sequence_error().is_some());

    // TimeStamper: missing directories
    app.start_time_stamper();
    assert!(!app.is_time_stamper_busy());
    assert!(app.time_stamper_error().is_some());
}
