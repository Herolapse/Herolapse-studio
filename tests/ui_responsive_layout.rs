use egui::{Pos2, Rect};
use herolapse_studio::ui::app::{
    compute_gallery_columns, is_compact_header, is_compact_sidebar, ActiveTab, HerolapseApp,
    COMPACT_HEADER_BREAKPOINT, COMPACT_SIDEBAR_BREAKPOINT, COMPACT_SUMMARY_BREAKPOINT,
};
use herolapse_studio::ui::i18n::{t, Language, TextKey};

// Covers: SPEC-015 AC-1
#[test]
fn ac1_responsive_breakpoints_and_gallery_columns() {
    assert_eq!(COMPACT_HEADER_BREAKPOINT, 1050.0);
    assert_eq!(COMPACT_SIDEBAR_BREAKPOINT, 880.0);
    assert_eq!(COMPACT_SUMMARY_BREAKPOINT, 520.0);

    assert!(is_compact_header(800.0));
    assert!(is_compact_header(1049.9));
    assert!(!is_compact_header(1050.0));
    assert!(!is_compact_header(1440.0));
    assert!(!is_compact_header(f32::NAN));

    assert!(is_compact_sidebar(600.0));
    assert!(is_compact_sidebar(879.9));
    assert!(!is_compact_sidebar(880.0));
    assert!(!is_compact_sidebar(1280.0));
    assert!(!is_compact_sidebar(f32::NAN));

    assert_eq!(compute_gallery_columns(0.0), 1);
    assert_eq!(compute_gallery_columns(-50.0), 1);
    assert_eq!(compute_gallery_columns(f32::NAN), 1);
    assert_eq!(compute_gallery_columns(360.0), 1);
    assert_eq!(compute_gallery_columns(500.0), 2);
    assert_eq!(compute_gallery_columns(950.0), 3);
    assert_eq!(compute_gallery_columns(2000.0), 5);
}

// Covers: SPEC-015 AC-2
#[test]
fn ac2_headless_render_across_narrow_medium_and_wide_viewports() {
    let mut app = HerolapseApp::new_headless();
    let ctx = egui::Context::default();

    let viewports = [(540.0_f32, 700.0_f32), (900.0, 720.0), (1440.0, 900.0)];
    let tabs = [
        ActiveTab::HeroSelect,
        ActiveTab::TimeStamper,
        ActiveTab::SequenceBuilder,
        ActiveTab::QuickTimelapse,
    ];

    for (w, h) in viewports {
        for drawer_open in [false, true] {
            app.set_compact_filters_open(drawer_open);
            assert_eq!(app.is_compact_filters_open(), drawer_open);

            for lang in [Language::En, Language::It] {
                app.set_language(lang);
                for tab in tabs {
                    app.set_active_tab(tab);
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_max(Pos2::ZERO, Pos2::new(w, h))),
                        ..Default::default()
                    };
                    let output = ctx.run(input, |ctx| {
                        app.render_ui(ctx);
                    });
                    assert!(
                        !output.shapes.is_empty(),
                        "expected non-empty shapes at {w}x{h} tab={tab:?} lang={lang:?} open={drawer_open}"
                    );
                }
            }
        }
    }
}

// Covers: SPEC-015 AC-3
#[test]
fn ac3_toggle_filters_label_localized() {
    let en = t(Language::En, TextKey::ToggleFilters);
    let it = t(Language::It, TextKey::ToggleFilters);
    assert!(!en.trim().is_empty());
    assert!(!it.trim().is_empty());
    assert_ne!(en, it);
}
