use std::collections::HashMap;

use egui::{Color32, ColorImage, TextureHandle, TextureOptions};

use crate::error::{AppError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconKind {
    Grid,
    Clock,
    Sequence,
    Video,
    Folder,
    Filter,
    Copy,
    Play,
    Cancel,
}

fn svg_body(kind: IconKind) -> &'static str {
    match kind {
        IconKind::Grid => {
            r#"<rect x="3" y="3" width="7" height="7" rx="1.2"/><rect x="14" y="3" width="7" height="7" rx="1.2"/><rect x="3" y="14" width="7" height="7" rx="1.2"/><rect x="14" y="14" width="7" height="7" rx="1.2"/>"#
        }
        IconKind::Clock => {
            r#"<circle cx="12" cy="12" r="9"/><polyline points="12 7 12 12 15.5 14"/>"#
        }
        IconKind::Sequence => {
            r#"<line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><circle cx="4" cy="6" r="1.2" fill="currentColor" stroke="none"/><circle cx="4" cy="12" r="1.2" fill="currentColor" stroke="none"/><circle cx="4" cy="18" r="1.2" fill="currentColor" stroke="none"/>"#
        }
        IconKind::Video => {
            r#"<rect x="2.5" y="4.5" width="19" height="15" rx="2"/><polygon points="10 9 15.5 12 10 15" fill="currentColor" stroke="none"/>"#
        }
        IconKind::Folder => {
            r#"<path d="M3 6.5A1.5 1.5 0 0 1 4.5 5h4.6l2 2H19.5A1.5 1.5 0 0 1 21 8.5v9A1.5 1.5 0 0 1 19.5 19h-15A1.5 1.5 0 0 1 3 17.5z"/>"#
        }
        IconKind::Filter => r#"<polygon points="3 4 21 4 14 12.5 14 19 10 21 10 12.5 3 4"/>"#,
        IconKind::Copy => {
            r#"<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"#
        }
        IconKind::Play => {
            r#"<polygon points="6 4 20 12 6 20 6 4" fill="currentColor" stroke="none"/>"#
        }
        IconKind::Cancel => {
            r#"<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>"#
        }
    }
}

pub fn rasterize_icon(kind: IconKind, size_px: u32, color: Color32) -> Result<ColorImage> {
    if size_px == 0 {
        return Err(AppError::InvalidInput("icon size_px must be > 0".into()));
    }
    let hex = format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b());
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="{hex}" color="{hex}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        svg_body(kind)
    );

    let opts = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(&svg, &opts)
        .map_err(|e| AppError::InvalidInput(format!("failed to parse icon SVG: {e}")))?;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(size_px, size_px)
        .ok_or_else(|| AppError::InvalidInput("failed to allocate icon pixmap".into()))?;
    let scale = size_px as f32 / 24.0;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );

    let pixels = pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| Color32::from_rgba_premultiplied(c[0], c[1], c[2], c[3]))
        .collect();

    Ok(ColorImage {
        size: [size_px as usize, size_px as usize],
        pixels,
    })
}

#[derive(Default)]
pub struct IconCache {
    textures: HashMap<(IconKind, bool), TextureHandle>,
}

impl IconCache {
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        kind: IconKind,
        bright: bool,
    ) -> Option<TextureHandle> {
        let key = (kind, bright);
        if let Some(tex) = self.textures.get(&key) {
            return Some(tex.clone());
        }
        let color = if bright {
            Color32::WHITE
        } else {
            Color32::from_rgb(0x9C, 0xA3, 0xAF)
        };
        let img = rasterize_icon(kind, 32, color).ok()?;
        let tex = ctx.load_texture(
            format!("icon_{kind:?}_{bright}"),
            img,
            TextureOptions::LINEAR,
        );
        self.textures.insert(key, tex.clone());
        Some(tex)
    }
}
