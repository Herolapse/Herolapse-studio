use herolapse_studio::core::hero_select::{FilterCriteria, HeroSelectEngine};
use herolapse_studio::core::indexer::PhotoIndexer;
use herolapse_studio::error::AppError;
use rusqlite::{params, Connection};
use tempfile::TempDir;

fn seed_rows(dir: &TempDir, rows: &[(&str, &str, Option<f64>, f64)]) {
    let indexer = PhotoIndexer::new(dir.path()).unwrap();
    let conn = Connection::open(indexer.db_path()).unwrap();
    for (name, dt, ev, sharp) in rows {
        conn.execute(
            "INSERT INTO photos (filename, date_taken, iso, aperture, shutter, ev100, sharpness_score, thumbnail)
             VALUES (?1, ?2, 100, 8.0, 0.004, ?3, ?4, ?5)",
            params![name, dt, ev, sharp, vec![0xFFu8, 0xD8, 0xFF, 0xD9]],
        )
        .unwrap();
    }
}

// Covers: SPEC-003 AC-1
#[test]
fn ac1_dataset_stats_populated_and_empty() {
    // Empty DB
    let empty_dir = TempDir::new().unwrap();
    let _indexer = PhotoIndexer::new(empty_dir.path()).unwrap();
    let empty_engine = HeroSelectEngine::new(empty_dir.path()).unwrap();
    let empty_stats = empty_engine.dataset_stats().unwrap();
    assert_eq!(empty_stats.ev_range, None);
    assert_eq!(empty_stats.date_range, None);
    assert_eq!(empty_stats.sharpness_mean, 0.0);
    assert_eq!(empty_stats.sharpness_recommended, 0.0);

    // Populated DB with 20 photos: sharpness 10.0, 20.0, ..., 200.0
    // Mean = 105.0; 15th percentile (linear or nearest on 10..200 step 10):
    // idx = 0.15 * 19 = 2.85 -> 30 + 0.85 * 10 = 38.5 (or index 2/3 -> let's use exact linear interpolation matching numpy.percentile!)
    let dir = TempDir::new().unwrap();
    let mut rows: Vec<(String, String, Option<f64>, f64)> = Vec::new();
    for i in 1..=20 {
        let day = format!("2025-05-{i:02} 10:00:00");
        rows.push((
            format!("p_{i:02}.jpg"),
            day,
            Some(5.0 + i as f64 * 0.5),
            (i * 10) as f64,
        ));
    }
    let refs: Vec<(&str, &str, Option<f64>, f64)> = rows
        .iter()
        .map(|(a, b, c, d)| (a.as_str(), b.as_str(), *c, *d))
        .collect();
    seed_rows(&dir, &refs);

    let engine = HeroSelectEngine::new(dir.path()).unwrap();
    let stats = engine.dataset_stats().unwrap();
    assert_eq!(stats.ev_range, Some((5.5, 15.0)));
    assert_eq!(
        stats.date_range,
        Some(("2025-05-01".to_string(), "2025-05-20".to_string()))
    );
    assert!((stats.sharpness_mean - 105.0).abs() < 0.01);
    assert!(
        (stats.sharpness_recommended - 38.5).abs() <= 1.5,
        "expected ~38.5 (15th percentile), got {}",
        stats.sharpness_recommended
    );
}

// Covers: SPEC-003 AC-2
#[test]
fn ac2_combined_filtering_date_time_weekday_ev_sharpness() {
    let dir = TempDir::new().unwrap();
    // 2025-06-02 is Monday (0), 2025-06-07 is Saturday (5), 2025-06-08 is Sunday (6)
    seed_rows(
        &dir,
        &[
            // Matches everything
            ("match_1.jpg", "2025-06-02 09:30:00", Some(10.0), 150.0),
            ("match_2.jpg", "2025-06-03 17:45:00", Some(12.0), 200.0),
            // Out of date range
            ("bad_date.jpg", "2025-05-01 10:00:00", Some(10.0), 200.0),
            // Out of time range
            ("bad_time.jpg", "2025-06-02 22:00:00", Some(10.0), 200.0),
            // Weekend (Saturday) excluded
            ("bad_day.jpg", "2025-06-07 10:00:00", Some(10.0), 200.0),
            // EV out of range
            ("bad_ev.jpg", "2025-06-02 11:00:00", Some(2.0), 200.0),
            // Blurry (sharpness <= threshold)
            ("blurry.jpg", "2025-06-02 12:00:00", Some(10.0), 50.0),
        ],
    );

    let engine = HeroSelectEngine::new(dir.path()).unwrap();
    let criteria = FilterCriteria {
        start_date: "2025-06-01".into(),
        end_date: "2025-06-30".into(),
        start_time: "08:00".into(),
        end_time: "18:00".into(),
        allowed_days: vec![0, 1, 2, 3, 4], // Mon-Fri
        min_ev: 8.0,
        max_ev: 14.0,
        exclude_blur: true,
        sharpness_threshold: 100.0,
    };

    assert_eq!(engine.count_filtered(&criteria).unwrap(), 2);
    let page = engine.query_page(&criteria, 50, 0).unwrap();
    let names: Vec<&str> = page.iter().map(|p| p.filename.as_str()).collect();
    assert_eq!(names, vec!["match_1.jpg", "match_2.jpg"]);

    // With exclude_blur = false, blurry.jpg is also included
    let mut no_blur_criteria = criteria;
    no_blur_criteria.exclude_blur = false;
    assert_eq!(engine.count_filtered(&no_blur_criteria).unwrap(), 3);
}

// Covers: SPEC-003 AC-3, AC-4
#[test]
fn ac3_ac4_pagination_and_blob_free_filenames() {
    let dir = TempDir::new().unwrap();
    let mut rows = Vec::new();
    for i in 1..=12 {
        // Insert out of filename order to verify chronological ORDER BY
        let minute = 12 - i;
        rows.push((
            format!("img_{i:02}.jpg"),
            format!("2025-06-02 10:{minute:02}:00"),
            Some(10.0),
            120.0,
        ));
    }
    let refs: Vec<(&str, &str, Option<f64>, f64)> = rows
        .iter()
        .map(|(a, b, c, d)| (a.as_str(), b.as_str(), *c, *d))
        .collect();
    seed_rows(&dir, &refs);

    let engine = HeroSelectEngine::new(dir.path()).unwrap();
    let criteria = FilterCriteria {
        start_date: "2025-06-01".into(),
        end_date: "2025-06-30".into(),
        start_time: "00:00".into(),
        end_time: "23:59".into(),
        allowed_days: vec![0, 1, 2, 3, 4, 5, 6],
        min_ev: -20.0,
        max_ev: 20.0,
        exclude_blur: false,
        sharpness_threshold: 0.0,
    };

    assert_eq!(engine.count_filtered(&criteria).unwrap(), 12);

    let p0 = engine.query_page(&criteria, 5, 0).unwrap();
    let p1 = engine.query_page(&criteria, 5, 5).unwrap();
    let p2 = engine.query_page(&criteria, 5, 10).unwrap();
    assert_eq!(p0.len(), 5);
    assert_eq!(p1.len(), 5);
    assert_eq!(p2.len(), 2);

    let paged_names: Vec<String> = p0
        .into_iter()
        .chain(p1)
        .chain(p2)
        .map(|p| p.filename)
        .collect();

    let all_names = engine.query_filenames(&criteria).unwrap();
    assert_eq!(all_names, paged_names);
    assert_eq!(all_names.first().unwrap(), "img_12.jpg");
    assert_eq!(all_names.last().unwrap(), "img_01.jpg");
}

// Covers: SPEC-003 AC-7
#[test]
fn ac7_empty_days_and_invalid_criteria_validation() {
    let dir = TempDir::new().unwrap();
    seed_rows(&dir, &[("a.jpg", "2025-06-02 10:00:00", Some(10.0), 150.0)]);
    let engine = HeroSelectEngine::new(dir.path()).unwrap();

    let base = FilterCriteria {
        start_date: "2025-06-01".into(),
        end_date: "2025-06-30".into(),
        start_time: "08:00".into(),
        end_time: "18:00".into(),
        allowed_days: vec![],
        min_ev: -20.0,
        max_ev: 20.0,
        exclude_blur: false,
        sharpness_threshold: 0.0,
    };

    // Empty allowed_days -> 0 results, no SQL error
    assert_eq!(engine.count_filtered(&base).unwrap(), 0);
    assert!(engine.query_page(&base, 50, 0).unwrap().is_empty());
    assert!(engine.query_filenames(&base).unwrap().is_empty());

    // Malformed start_time
    let mut bad_time = base.clone();
    bad_time.allowed_days = vec![0];
    bad_time.start_time = "25:99".into();
    assert!(matches!(
        engine.count_filtered(&bad_time),
        Err(AppError::InvalidInput(_))
    ));

    // Malformed start_date
    let mut bad_date = base.clone();
    bad_date.allowed_days = vec![0];
    bad_date.start_date = "not-a-date".into();
    assert!(matches!(
        engine.count_filtered(&bad_date),
        Err(AppError::InvalidInput(_))
    ));

    // Out-of-range weekday (7)
    let mut bad_day = base;
    bad_day.allowed_days = vec![7];
    assert!(matches!(
        engine.count_filtered(&bad_day),
        Err(AppError::InvalidInput(_))
    ));
}
