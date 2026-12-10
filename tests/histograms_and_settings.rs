use std::fs;

use herolapse_studio::core::hero_select::HeroSelectEngine;
use herolapse_studio::core::indexer::PhotoIndexer;
use herolapse_studio::core::settings::{default_settings_path, AppSettings, FilterPreset};
use herolapse_studio::error::AppError;
use herolapse_studio::ui::app::HerolapseApp;
use herolapse_studio::ui::i18n::Language;
use rusqlite::{params, Connection};
use tempfile::TempDir;

// Covers: SPEC-012 AC-1
#[test]
fn ac1_sql_histograms_populated_and_empty() {
    let empty_dir = TempDir::new().unwrap();
    let _idx = PhotoIndexer::new(empty_dir.path()).unwrap();
    let empty_engine = HeroSelectEngine::new(empty_dir.path()).unwrap();
    assert_eq!(empty_engine.ev100_histogram(10).unwrap(), None);
    assert_eq!(empty_engine.sharpness_histogram(10).unwrap(), None);

    let dir = TempDir::new().unwrap();
    let idx = PhotoIndexer::new(dir.path()).unwrap();
    let conn = Connection::open(idx.db_path()).unwrap();
    for i in 0..20 {
        let ev = 2.0 + (i as f64) * (10.0 / 19.0);
        let sharp = 10.0 + (i as f64) * 10.0;
        conn.execute(
            "INSERT INTO photos (filename, date_taken, ev100, sharpness_score, thumbnail)
             VALUES (?1, '2025-06-02 10:00:00', ?2, ?3, X'FFD8FFD9')",
            params![format!("p_{i:02}.jpg"), ev, sharp],
        )
        .unwrap();
    }

    let engine = HeroSelectEngine::new(dir.path()).unwrap();
    let ev_hist = engine.ev100_histogram(10).unwrap().expect("ev histogram");
    assert_eq!(ev_hist.bins.len(), 10);
    assert_eq!(ev_hist.bins.iter().sum::<usize>(), 20);
    assert!((ev_hist.min - 2.0).abs() < 1e-6);
    assert!((ev_hist.max - 12.0).abs() < 1e-6);

    let sh_hist = engine
        .sharpness_histogram(10)
        .unwrap()
        .expect("sharpness histogram");
    assert_eq!(sh_hist.bins.len(), 10);
    assert_eq!(sh_hist.bins.iter().sum::<usize>(), 20);
    assert!((sh_hist.min - 10.0).abs() < 1e-6);
    assert!((sh_hist.max - 200.0).abs() < 1e-6);
}

// Covers: SPEC-012 AC-2
#[test]
fn ac2_histogram_single_value_and_zero_bins_validation() {
    let dir = TempDir::new().unwrap();
    let idx = PhotoIndexer::new(dir.path()).unwrap();
    let conn = Connection::open(idx.db_path()).unwrap();
    for i in 0..5 {
        conn.execute(
            "INSERT INTO photos (filename, date_taken, ev100, sharpness_score, thumbnail)
             VALUES (?1, '2025-06-02 10:00:00', 10.0, 50.0, X'FFD8FFD9')",
            params![format!("s_{i}.jpg")],
        )
        .unwrap();
    }

    let engine = HeroSelectEngine::new(dir.path()).unwrap();
    let h = engine.ev100_histogram(8).unwrap().expect("single-val hist");
    assert_eq!(h.bins.len(), 8);
    assert_eq!(h.bins[0], 5);
    assert_eq!(h.bins.iter().sum::<usize>(), 5);

    assert!(matches!(
        engine.ev100_histogram(0),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        engine.sharpness_histogram(0),
        Err(AppError::InvalidInput(_))
    ));
}

// Covers: SPEC-012 AC-3, AC-4
#[test]
fn ac3_ac4_settings_roundtrip_preset_crud_and_validation() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("nested/settings.json");

    // Non-existent file -> default
    let mut settings = AppSettings::load_from_path(&path).unwrap();
    assert!(settings.presets.is_empty());

    // Invalid empty preset name
    let bad_preset = FilterPreset {
        name: "   ".into(),
        start_time: "08:00".into(),
        end_time: "18:00".into(),
        allowed_days: vec![0, 1, 2, 3, 4],
        min_ev: 6.0,
        max_ev: 14.0,
        exclude_blur: true,
        sharpness_threshold: 80.0,
    };
    assert!(matches!(
        settings.upsert_preset(bad_preset),
        Err(AppError::InvalidInput(_))
    ));

    // Insert + update same preset name
    let p1 = FilterPreset {
        name: "Golden Hour".into(),
        start_time: "17:00".into(),
        end_time: "20:00".into(),
        allowed_days: vec![0, 1, 2, 3, 4, 5, 6],
        min_ev: 7.0,
        max_ev: 12.0,
        exclude_blur: true,
        sharpness_threshold: 90.0,
    };
    settings.upsert_preset(p1).unwrap();
    let p1_updated = FilterPreset {
        name: "Golden Hour".into(),
        start_time: "16:30".into(),
        end_time: "19:30".into(),
        allowed_days: vec![0, 1, 2, 3, 4],
        min_ev: 6.5,
        max_ev: 13.0,
        exclude_blur: false,
        sharpness_threshold: 75.0,
    };
    settings.upsert_preset(p1_updated.clone()).unwrap();
    assert_eq!(settings.presets.len(), 1);

    settings.language = "it".into();
    settings.fast_nas_mode = true;
    settings.save_to_path(&path).unwrap();

    let mut loaded = AppSettings::load_from_path(&path).unwrap();
    assert_eq!(loaded.language, "it");
    assert!(loaded.fast_nas_mode);
    assert_eq!(loaded.presets.len(), 1);
    assert_eq!(loaded.presets[0], p1_updated);

    assert!(loaded.delete_preset("Golden Hour"));
    assert!(!loaded.delete_preset("Golden Hour"));
    assert!(loaded.presets.is_empty());

    // Corrupted JSON -> Err(InvalidInput)
    let bad_path = dir.path().join("corrupt.json");
    fs::write(&bad_path, "{bad").unwrap();
    assert!(matches!(
        AppSettings::load_from_path(&bad_path),
        Err(AppError::InvalidInput(_))
    ));

    // Default settings path is non-empty
    assert!(!default_settings_path().as_os_str().is_empty());
}

// Covers: SPEC-012 AC-5
#[test]
fn ac5_headless_render_with_histograms_and_presets() {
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
