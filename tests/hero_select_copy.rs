use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use herolapse_studio::core::hero_select::HeroSelectEngine;
use herolapse_studio::core::indexer::PhotoIndexer;
use tempfile::TempDir;

// Covers: SPEC-003 AC-5
#[test]
fn ac5_copy_files_and_resume_skips_matching_sizes() {
    let src_dir = TempDir::new().unwrap();
    let dst_dir = TempDir::new().unwrap();
    let _indexer = PhotoIndexer::new(src_dir.path()).unwrap();

    let mut names = Vec::new();
    for i in 0..5 {
        let name = format!("photo_{i}.jpg");
        fs::write(src_dir.path().join(&name), format!("payload-{i}-data")).unwrap();
        names.push(name);
    }

    let engine = HeroSelectEngine::new(src_dir.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let last_done = Arc::new(AtomicUsize::new(0));
    let last_done_cb = Arc::clone(&last_done);

    let r1 = engine
        .copy_files(
            &names,
            dst_dir.path(),
            move |done, _total| {
                last_done_cb.store(done, Ordering::Relaxed);
            },
            &cancel,
        )
        .unwrap();

    assert_eq!(r1.total, 5);
    assert_eq!(r1.copied, 5);
    assert_eq!(r1.skipped, 0);
    assert!(!r1.cancelled);
    assert_eq!(last_done.load(Ordering::Relaxed), 5);
    for name in &names {
        assert!(dst_dir.path().join(name).is_file());
    }

    // Second run: all 5 skipped because size matches
    let r2 = engine
        .copy_files(&names, dst_dir.path(), |_, _| {}, &cancel)
        .unwrap();
    assert_eq!(r2.total, 5);
    assert_eq!(r2.copied, 0);
    assert_eq!(r2.skipped, 5);
    assert!(!r2.cancelled);
}

// Covers: SPEC-003 AC-6
#[test]
fn ac6_copy_files_respects_cancellation() {
    let src_dir = TempDir::new().unwrap();
    let dst_dir = TempDir::new().unwrap();
    let _indexer = PhotoIndexer::new(src_dir.path()).unwrap();

    let names = vec!["a.jpg".to_string(), "b.jpg".to_string()];
    for name in &names {
        fs::write(src_dir.path().join(name), b"hello").unwrap();
    }

    let engine = HeroSelectEngine::new(src_dir.path()).unwrap();
    let cancel = AtomicBool::new(true);
    let report = engine
        .copy_files(&names, dst_dir.path(), |_, _| {}, &cancel)
        .unwrap();

    assert!(report.cancelled);
    assert_eq!(report.copied, 0);
}
