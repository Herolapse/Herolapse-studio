use egui::Color32;
use herolapse_studio::error::AppError;
use herolapse_studio::ui::app::{ActiveTab, HerolapseApp};
use herolapse_studio::ui::i18n::Language;
use herolapse_studio::ui::theme::{
    apply_studio_theme, generate_ambient_background, inter_font_bytes, load_embedded_brand_logo,
    ACCENT_PRIMARY, CORNER_RADIUS,
};

// Covers: SPEC-008 AC-1
#[test]
fn ac1_theme_tokens_and_visuals_application() {
    assert_eq!(ACCENT_PRIMARY, Color32::from_rgb(0x16, 0x7B, 0xFF));
    assert!((CORNER_RADIUS - 6.0).abs() < f32::EPSILON);

    let ctx = egui::Context::default();
    apply_studio_theme(&ctx);

    let style = ctx.style();
    assert!(style.visuals.dark_mode);
    assert_eq!(style.visuals.selection.bg_fill, ACCENT_PRIMARY);
}

// Covers: SPEC-008 AC-2
#[test]
fn ac2_embedded_inter_font_is_valid_ttf_or_otf() {
    let bytes = inter_font_bytes();
    assert!(bytes.len() > 1024, "Inter font bytes must be non-empty");
    let magic = &bytes[0..4];
    let is_ttf = magic == [0x00, 0x01, 0x00, 0x00];
    let is_otf = magic == b"OTTO";
    let is_ttc = magic == b"ttcf";
    assert!(
        is_ttf || is_otf || is_ttc,
        "expected TTF/OTF/TTC magic bytes, got {magic:?}"
    );
}

// Covers: SPEC-008 AC-3
#[test]
fn ac3_ambient_background_gradient_and_zero_dimension_validation() {
    let img = generate_ambient_background(160, 90).expect("valid ambient background");
    assert_eq!(img.size, [160, 90]);
    assert_eq!(img.pixels.len(), 160 * 90);

    let center = img.pixels[45 * 160 + 80];
    let bottom_left = img.pixels[82 * 160 + 18];
    let top_right = img.pixels[8 * 160 + 142];

    assert!(
        bottom_left.b() > center.b(),
        "bottom-left glow should have higher blue channel than center ({bottom_left:?} vs {center:?})"
    );
    assert!(
        (top_right.r() as u16 + top_right.b() as u16) > (center.r() as u16 + center.b() as u16),
        "top-right plum glow should be warmer/more violet than center ({top_right:?} vs {center:?})"
    );

    assert!(matches!(
        generate_ambient_background(0, 90),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        generate_ambient_background(160, 0),
        Err(AppError::InvalidInput(_))
    ));
}

// Covers: SPEC-008 AC-4
#[test]
fn ac4_embedded_svg_brand_logo_rasterizes_and_rejects_zero() {
    let logo = load_embedded_brand_logo(64).expect("embedded SVG logo must rasterize");
    assert_eq!(logo.size, [64, 64]);
    let white_opaque_count = logo
        .pixels
        .iter()
        .filter(|p| p.a() > 128 && p.r() > 200 && p.g() > 200 && p.b() > 200)
        .count();
    assert!(
        white_opaque_count > 100,
        "expected visible white logo pixels, found {white_opaque_count}"
    );

    assert!(matches!(
        load_embedded_brand_logo(0),
        Err(AppError::InvalidInput(_))
    ));
}

// Covers: SPEC-008 AC-5
#[test]
fn ac5_redesigned_tabs_render_headlessly_including_compact_viewport() {
    let mut app = HerolapseApp::new_headless();
    let ctx = egui::Context::default();
    apply_studio_theme(&ctx);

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
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(640.0, 480.0),
                )),
                ..egui::RawInput::default()
            };
            let output = ctx.run(input, |ctx| {
                app.render_ui(ctx);
            });
            assert!(
                !output.shapes.is_empty(),
                "expected non-empty shapes for {tab:?} ({lang:?}) at 640x480"
            );
        }
    }
}
