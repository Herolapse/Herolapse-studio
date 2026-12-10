use std::fs;
use std::io::Cursor;
use std::thread;
use std::time::{Duration, Instant};

use herolapse_studio::core::hero_select::{FilterCriteria, HeroSelectEngine};
use herolapse_studio::core::indexer::{PhotoIndexer, CACHE_DB_NAME};
use herolapse_studio::ui::app::HerolapseApp;
use image::{ImageFormat, Rgb, RgbImage};
use rusqlite::{params, Connection};
use tempfile::TempDir;

fn build_jpeg_with_exif(date_original: &str) -> Vec<u8> {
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

fn all_matching_criteria() -> FilterCriteria {
    FilterCriteria {
        start_date: "2025-01-01".into(),
        end_date: "2025-12-31".into(),
        start_time: "00:00".into(),
        end_time: "23:59".into(),
        allowed_days: vec![0, 1, 2, 3, 4, 5, 6],
        min_ev: -20.0,
        max_ev: 20.0,
        exclude_blur: false,
        sharpness_threshold: 0.0,
    }
}

// Covers: SPEC-011 AC-1
#[test]
fn ac1_migrates_legacy_db_missing_excluded_column() {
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
                sharpness_score REAL,
                thumbnail BLOB
            )",
            [],
        )
        .unwrap();
        for name in ["a.jpg", "b.jpg"] {
            conn.execute(
                "INSERT INTO photos VALUES (?1, '2025-06-02 10:00:00', 100, 8.0, 0.004, 13.97, 50.0, X'FFD8FFD9')",
                params![name],
            )
            .unwrap();
        }
    }

    let engine = HeroSelectEngine::new(dir.path()).unwrap();
    assert!(!engine.is_photo_excluded("a.jpg").unwrap());
    assert!(!engine.is_photo_excluded("b.jpg").unwrap());
    assert_eq!(engine.excluded_count().unwrap(), 0);
}

// Covers: SPEC-011 AC-2, AC-3
#[test]
fn ac2_ac3_exclusion_crud_filters_and_metadata() {
    let dir = TempDir::new().unwrap();
    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let conn = Connection::open(indexer.db_path()).unwrap();
    for i in 1..=5 {
        conn.execute(
            "INSERT INTO photos (filename, date_taken, iso, aperture, shutter, ev100, sharpness_score, thumbnail)
             VALUES (?1, ?2, 100, 8.0, 0.004, 13.97, 120.5, X'FFD8FFD9')",
            params![format!("p_{i:02}.jpg"), format!("2025-06-02 10:0{i}:00")],
        )
        .unwrap();
    }

    let engine = HeroSelectEngine::new(dir.path()).unwrap();
    let crit = all_matching_criteria();
    assert_eq!(engine.count_filtered(&crit).unwrap(), 5);

    assert!(engine.set_photo_excluded("p_02.jpg", true).unwrap());
    assert!(engine.is_photo_excluded("p_02.jpg").unwrap());
    assert_eq!(engine.excluded_count().unwrap(), 1);
    assert_eq!(engine.count_filtered(&crit).unwrap(), 4);

    let names = engine.query_filenames(&crit).unwrap();
    assert!(!names.contains(&"p_02.jpg".to_string()));
    let page = engine.query_page(&crit, 50, 0).unwrap();
    assert!(page.iter().all(|p| p.filename != "p_02.jpg"));

    // Unknown filename edge cases (AC-3)
    assert!(!engine.set_photo_excluded("nonexistent.jpg", true).unwrap());
    assert_eq!(engine.get_photo_metadata("nonexistent.jpg").unwrap(), None);

    let meta = engine
        .get_photo_metadata("p_01.jpg")
        .unwrap()
        .expect("p_01 metadata");
    assert_eq!(meta.filename, "p_01.jpg");
    assert_eq!(meta.iso, Some(100));
    assert_eq!(meta.ev100, Some(13.97));
    assert!(!meta.excluded);

    // Reset exclusions restores count to 5
    assert_eq!(engine.reset_all_exclusions().unwrap(), 1);
    assert_eq!(engine.excluded_count().unwrap(), 0);
    assert_eq!(engine.count_filtered(&crit).unwrap(), 5);
}

// Covers: SPEC-011 AC-4
#[test]
fn ac4_headless_lightbox_navigation_and_exclusion() {
    let dir = TempDir::new().unwrap();
    for i in 0..3 {
        let dt = format!("2025:06:02 10:0{i}:00");
        fs::write(
            dir.path().join(format!("shot_{i}.jpg")),
            build_jpeg_with_exif(&dt),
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

    // Out-of-bounds index is a safe no-op
    app.open_lightbox_at(99);
    assert_eq!(app.lightbox_active_filename(), None);

    // Open at 0, navigate next/prev, render headlessly, exclude
    app.open_lightbox_at(0);
    assert_eq!(app.lightbox_active_filename(), Some("shot_0.jpg"));
    app.lightbox_next();
    assert_eq!(app.lightbox_active_filename(), Some("shot_1.jpg"));
    app.lightbox_prev();
    assert_eq!(app.lightbox_active_filename(), Some("shot_0.jpg"));
    app.lightbox_prev(); // clamps at 0
    assert_eq!(app.lightbox_active_filename(), Some("shot_0.jpg"));

    let ctx = egui::Context::default();
    let output = ctx.run(egui::RawInput::default(), |ctx| {
        app.render_ui(ctx);
    });
    assert!(!output.shapes.is_empty());

    app.toggle_lightbox_exclude();
    app.close_lightbox();
    assert_eq!(app.lightbox_active_filename(), None);
    assert_eq!(app.hero_total_filtered(), 2);
}
