use herolapse_studio::ui::app::{drag_delta_to_normalized, load_embedded_app_icon};
use herolapse_studio::ui::i18n::{t, Language, TextKey, ALL_TEXT_KEYS};

// Covers: SPEC-007 AC-1
#[test]
fn ac1_i18n_all_keys_non_empty_and_localized() {
    assert!(!ALL_TEXT_KEYS.is_empty());
    for &key in ALL_TEXT_KEYS {
        let en = t(Language::En, key);
        let it = t(Language::It, key);
        assert!(!en.trim().is_empty(), "empty EN translation for {key:?}");
        assert!(!it.trim().is_empty(), "empty IT translation for {key:?}");
    }

    assert_ne!(
        t(Language::En, TextKey::ApplyFilters),
        t(Language::It, TextKey::ApplyFilters)
    );
    assert_ne!(
        t(Language::En, TextKey::Cancel),
        t(Language::It, TextKey::Cancel)
    );
    assert_ne!(
        t(Language::En, TextKey::SelectSource),
        t(Language::It, TextKey::SelectSource)
    );
}

// Covers: SPEC-007 AC-3
#[test]
fn ac3_embedded_icon_decodes_valid_rgba() {
    let icon = load_embedded_app_icon().expect("embedded assets/herolapse.ico must decode");
    assert!(icon.width > 0);
    assert!(icon.height > 0);
    assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
}

// Covers: SPEC-007 AC-4
#[test]
fn ac4_drag_delta_to_normalized_clamps_and_avoids_nan() {
    let (x, y) = drag_delta_to_normalized(0.5, 0.5, 100.0, -50.0, 400.0, 200.0);
    assert!((x - 0.75).abs() < 1e-5);
    assert!((y - 0.25).abs() < 1e-5);

    let (cx, cy) = drag_delta_to_normalized(0.5, 0.5, 9999.0, -9999.0, 400.0, 200.0);
    assert_eq!((cx, cy), (1.0, 0.0));

    let (zx, zy) = drag_delta_to_normalized(0.5, 0.5, 100.0, 100.0, 0.0, 200.0);
    assert_eq!((zx, zy), (0.5, 0.5));
    assert!(!zx.is_nan() && !zy.is_nan());
}
