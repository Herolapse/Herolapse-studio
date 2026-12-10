use egui::{
    Color32, ColorImage, FontData, FontDefinitions, FontFamily, Frame, Margin, Rounding, Stroke,
    Vec2, Visuals,
};

use crate::error::{AppError, Result};

pub const ACCENT_PRIMARY: Color32 = Color32::from_rgb(0x16, 0x7B, 0xFF);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x0D, 0x6A, 0xE6);
pub const ACCENT_SOFT: Color32 = Color32::from_rgba_premultiplied(4, 20, 42, 42);
pub const SUCCESS_PRIMARY: Color32 = Color32::from_rgb(0x10, 0xB9, 0x81);
pub const DANGER_PRIMARY: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);

pub const CANVAS_BG: Color32 = Color32::from_rgb(0x1F, 0x20, 0x24);
pub const CARD_BG: Color32 = Color32::from_rgba_premultiplied(20, 22, 27, 212);
pub const CARD_BORDER: Color32 = Color32::from_rgba_premultiplied(18, 18, 18, 18);
pub const INPUT_BG: Color32 = Color32::from_rgba_premultiplied(11, 13, 16, 190);
pub const INPUT_BORDER: Color32 = Color32::from_rgba_premultiplied(24, 24, 24, 24);
pub const HOVER_BG: Color32 = Color32::from_rgba_premultiplied(18, 18, 18, 18);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF1, 0xF5, 0xF9);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x9C, 0xA3, 0xAF);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x6B, 0x72, 0x80);

pub const CORNER_RADIUS: f32 = 6.0; // 0.375rem

const INTER_FONT_BYTES: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const BRAND_LOGO_SVG_BYTES: &[u8] = include_bytes!("../../assets/herolapse-logo.svg");

pub fn inter_font_bytes() -> &'static [u8] {
    INTER_FONT_BYTES
}

pub fn card_frame() -> Frame {
    Frame::none()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
        .rounding(Rounding::same(CORNER_RADIUS))
        .inner_margin(Margin::symmetric(14.0, 12.0))
}

pub fn transparent_panel_frame() -> Frame {
    Frame::none()
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
}

pub fn apply_studio_theme(ctx: &egui::Context) {
    // Register Inter as primary proportional font
    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert("inter".to_owned(), FontData::from_static(INTER_FONT_BYTES));
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "inter".to_owned());
    ctx.set_fonts(fonts);

    let rounding = Rounding::same(CORNER_RADIUS);
    let mut visuals = Visuals::dark();
    visuals.dark_mode = true;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.window_fill = Color32::from_rgb(0x18, 0x1A, 0x20);
    visuals.extreme_bg_color = INPUT_BG;
    visuals.faint_bg_color = Color32::from_rgba_unmultiplied(255, 255, 255, 8);
    visuals.window_rounding = rounding;
    visuals.menu_rounding = rounding;
    visuals.window_stroke = Stroke::new(1.0_f32, CARD_BORDER);

    visuals.selection.bg_fill = ACCENT_PRIMARY;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    visuals.widgets.noninteractive.bg_fill = CARD_BG;
    visuals.widgets.noninteractive.weak_bg_fill = INPUT_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, CARD_BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);
    visuals.widgets.noninteractive.rounding = rounding;

    visuals.widgets.inactive.bg_fill = INPUT_BG;
    visuals.widgets.inactive.weak_bg_fill = INPUT_BG;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, INPUT_BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.rounding = rounding;

    visuals.widgets.hovered.bg_fill = HOVER_BG;
    visuals.widgets.hovered.weak_bg_fill = HOVER_BG;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_PRIMARY);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.rounding = rounding;

    visuals.widgets.active.bg_fill = ACCENT_PRIMARY;
    visuals.widgets.active.weak_bg_fill = ACCENT_PRIMARY;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_PRIMARY);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.rounding = rounding;

    visuals.widgets.open.bg_fill = Color32::from_rgb(0x22, 0x26, 0x32);
    visuals.widgets.open.weak_bg_fill = Color32::from_rgb(0x22, 0x26, 0x32);
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT_PRIMARY);
    visuals.widgets.open.rounding = rounding;

    ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Dark);
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, visuals.clone());
    ctx.set_visuals_of(egui::Theme::Light, visuals);

    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 8.0);
        style.spacing.window_margin = Margin::same(12.0);
        style.spacing.interact_size.y = 34.0;

        style.text_styles.insert(
            egui::TextStyle::Body,
            egui::FontId::new(14.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            egui::FontId::new(14.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Small,
            egui::FontId::new(12.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Monospace,
            egui::FontId::new(13.0, FontFamily::Monospace),
        );
        style.text_styles.insert(
            egui::TextStyle::Heading,
            egui::FontId::new(20.0, FontFamily::Proportional),
        );
    });
}

/// Generates the matte charcoal ambient gradient canvas matching the Herolapse website:
/// `#1F2024` base with bottom-left deep blue, top-right plum/violet, and top-left slate glows.
pub fn generate_ambient_background(width: u32, height: u32) -> Result<ColorImage> {
    if width == 0 || height == 0 {
        return Err(AppError::InvalidInput(format!(
            "ambient background dimensions must be > 0, got {width}x{height}"
        )));
    }

    let w = width as usize;
    let h = height as usize;
    let mut pixels = Vec::with_capacity(w * h);

    let base_r = 31.0_f32;
    let base_g = 32.0_f32;
    let base_b = 36.0_f32;

    for y in 0..h {
        let ny = (y as f32 + 0.5) / (h as f32);
        for x in 0..w {
            let nx = (x as f32 + 0.5) / (w as f32);

            let mut r = base_r;
            let mut g = base_g;
            let mut b = base_b;

            // Glow 1: bottom-left ocean blue (14%, 92%)
            let g1 = radial_falloff(nx, ny, 0.14, 0.92, 0.52, 0.48) * 0.52;
            r = lerp(r, 34.0, g1);
            g = lerp(g, 74.0, g1);
            b = lerp(b, 128.0, g1);

            // Glow 2: top-right muted plum/violet (88%, 10%)
            let g2 = radial_falloff(nx, ny, 0.88, 0.10, 0.48, 0.45) * 0.44;
            r = lerp(r, 84.0, g2);
            g = lerp(g, 48.0, g2);
            b = lerp(b, 100.0, g2);

            // Glow 3: top-left subtle slate blue (18%, 8%)
            let g3 = radial_falloff(nx, ny, 0.18, 0.08, 0.42, 0.38) * 0.36;
            r = lerp(r, 42.0, g3);
            g = lerp(g, 62.0, g3);
            b = lerp(b, 88.0, g3);

            pixels.push(Color32::from_rgb(
                r.round().clamp(0.0, 255.0) as u8,
                g.round().clamp(0.0, 255.0) as u8,
                b.round().clamp(0.0, 255.0) as u8,
            ));
        }
    }

    Ok(ColorImage {
        size: [w, h],
        pixels,
    })
}

/// Rasterizes the embedded `assets/herolapse-logo.svg` into an RGBA `ColorImage`.
pub fn load_embedded_brand_logo(size_px: u32) -> Result<ColorImage> {
    if size_px == 0 {
        return Err(AppError::InvalidInput(
            "brand logo size_px must be > 0".into(),
        ));
    }

    let opts = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(BRAND_LOGO_SVG_BYTES, &opts)
        .map_err(|e| AppError::InvalidInput(format!("failed to parse embedded SVG logo: {e}")))?;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(size_px, size_px)
        .ok_or_else(|| AppError::InvalidInput("failed to allocate SVG pixmap".into()))?;

    let svg_size = tree.size();
    let sx = size_px as f32 / svg_size.width().max(1.0);
    let sy = size_px as f32 / svg_size.height().max(1.0);
    let transform = resvg::tiny_skia::Transform::from_scale(sx, sy);

    resvg::render(&tree, transform, &mut pixmap.as_mut());

    // Convert premultiplied RGBA pixmap bytes to egui ColorImage
    let mut pixels = Vec::with_capacity((size_px * size_px) as usize);
    for chunk in pixmap.data().as_chunks::<4>().0 {
        pixels.push(Color32::from_rgba_premultiplied(
            chunk[0], chunk[1], chunk[2], chunk[3],
        ));
    }

    Ok(ColorImage {
        size: [size_px as usize, size_px as usize],
        pixels,
    })
}

/// Custom toggle switch widget matching the website design.
pub fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired_size = Vec2::new(36.0, 20.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let radius = 0.5 * rect.height();
        let bg = if *on { ACCENT_PRIMARY } else { INPUT_BG };
        let border = if *on { ACCENT_PRIMARY } else { INPUT_BORDER };
        ui.painter()
            .rect(rect, radius, bg, Stroke::new(1.0_f32, border));
        let circle_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let center = egui::pos2(circle_x, rect.center().y);
        let knob_color = if *on { Color32::WHITE } else { TEXT_SECONDARY };
        ui.painter()
            .circle_filled(center, 0.72 * radius, knob_color);
    }
    response
}

fn radial_falloff(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let dx = (x - cx) / rx;
    let dy = (y - cy) / ry;
    let d2 = dx * dx + dy * dy;
    if d2 >= 1.0 {
        0.0
    } else {
        let t = 1.0 - d2.sqrt();
        t * t * (3.0 - 2.0 * t) // smoothstep
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
