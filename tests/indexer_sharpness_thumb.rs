use herolapse_studio::core::indexer::compute_sharpness_and_thumbnail;
use image::{GenericImageView, Rgb, RgbImage};
use tempfile::TempDir;

// Covers: SPEC-002 AC-5
#[test]
fn ac5_sharpness_laplacian_and_thumbnail_dimensions() {
    let dir = TempDir::new().unwrap();

    // 1. Solid color 800x600 image -> sharpness 0.0, thumbnail 400x300
    let solid_path = dir.path().join("solid.png");
    let solid = RgbImage::from_pixel(800, 600, Rgb([128, 128, 128]));
    solid.save(&solid_path).unwrap();

    let (solid_sharp, solid_thumb) = compute_sharpness_and_thumbnail(&solid_path).unwrap();
    assert!(
        solid_sharp.abs() < 1e-6,
        "solid image sharpness should be 0.0, got {solid_sharp}"
    );
    assert!(!solid_thumb.is_empty());
    let decoded_solid = image::load_from_memory(&solid_thumb).expect("valid JPEG thumbnail");
    assert_eq!(decoded_solid.dimensions(), (400, 300));

    // 2. High-contrast checkerboard 800x600 -> sharpness > 100.0, thumbnail 400x300
    let checker_path = dir.path().join("checker.png");
    let mut checker = RgbImage::new(800, 600);
    for (x, y, px) in checker.enumerate_pixels_mut() {
        let v = if ((x / 4) + (y / 4)) % 2 == 0 { 255 } else { 0 };
        *px = Rgb([v, v, v]);
    }
    checker.save(&checker_path).unwrap();

    let (checker_sharp, checker_thumb) = compute_sharpness_and_thumbnail(&checker_path).unwrap();
    assert!(
        checker_sharp > 100.0,
        "checkerboard sharpness should be > 100.0, got {checker_sharp}"
    );
    let decoded_checker = image::load_from_memory(&checker_thumb).expect("valid JPEG thumbnail");
    assert_eq!(decoded_checker.dimensions(), (400, 300));

    // 3. Large JPEG 2400x1600 -> thumbnail 450x300
    let large_path = dir.path().join("large.jpg");
    let large = RgbImage::from_pixel(2400, 1600, Rgb([40, 120, 200]));
    large.save(&large_path).unwrap();

    let (_large_sharp, large_thumb) = compute_sharpness_and_thumbnail(&large_path).unwrap();
    let decoded_large = image::load_from_memory(&large_thumb).expect("valid JPEG thumbnail");
    assert_eq!(decoded_large.dimensions(), (450, 300));
}
