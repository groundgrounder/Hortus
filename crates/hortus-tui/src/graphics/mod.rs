// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Pure-Rust 2x PNG rasterizer for `hortus-diagram::Scene` and `hortus-math::Scene`,
//! plus shared font loading and ASCII/Unicode fallbacks.

mod diagram;
pub mod diagram_ascii;
pub mod fonts;
mod math;
pub mod math_ascii;

pub use crate::tty::{AssetKind, CellMetrics};
pub use diagram_ascii::{render_mermaid_ascii, render_mermaid_ascii_localized};

use crate::theme::{Palette, Rgb};
use diagram::layout_diagram;
use fonts::FontAtlas;
use hortus_diagram::{SystemFonts, parse_diagram_at};
use hortus_math::{Engine as MathEngine, Style as MStyle};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use tiny_skia::{
    FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapPaint,
    Stroke, StrokeDash, Transform,
};

const MAX_CACHE_ENTRIES: usize = 256;
const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;
const MAX_PIXMAP_DIM: u32 = 4096;
const RASTER_SCALE: f32 = 2.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    kind: AssetKind,
    content_hash: u64,
    width_key: u32,
    cell_w: u32,
    cell_h: u32,
    max_cols: u16,
    max_rows: u16,
    theme_hash: u64,
    bg_key: Option<(u8, u8, u8)>,
}

/// Owned 2x PNG bitmap produced by pure-Rust rasterization (no resident RGBA duplicate).
#[derive(Clone, Debug)]
pub struct RasterImage {
    pub width_px: u32,
    pub height_px: u32,
    pub cell_cols: u16,
    pub cell_rows: u16,
    pub png: Vec<u8>,
}

impl RasterImage {
    pub fn byte_len(&self) -> usize {
        self.png.len()
    }
}

pub struct Rasterizer {
    fonts: Option<FontAtlas>,
    diagram_fonts: Option<SystemFonts>,
    math_engine: MathEngine,
    measured_math: HashSet<char>,
    cache: HashMap<CacheKey, Arc<RasterImage>>,
    order: VecDeque<CacheKey>,
    cached_bytes: usize,
}

impl Default for Rasterizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Rasterizer {
    /// Constructs a lazy rasterizer without scanning system fonts on startup.
    pub fn new() -> Self {
        Self {
            fonts: None,
            diagram_fonts: None,
            math_engine: MathEngine::default(),
            measured_math: HashSet::new(),
            cache: HashMap::new(),
            order: VecDeque::new(),
            cached_bytes: 0,
        }
    }

    /// Starts warming the shared system font database off the main thread for image mode.
    pub fn warm_fonts_async() {
        fonts::warm_database_in_background();
    }

    fn ensure_fonts(&mut self) -> (&mut FontAtlas, Option<&mut SystemFonts>) {
        if self.fonts.is_none() {
            let db = fonts::shared_database();
            self.fonts = Some(FontAtlas::from_database(Arc::clone(&db)));
            self.diagram_fonts = SystemFonts::from_shared_database(db).ok();
        }
        (
            self.fonts.as_mut().expect("font atlas initialized"),
            self.diagram_fonts.as_mut(),
        )
    }

    /// Rasterizes a Mermaid diagram centered onto an exact `(cols * cell.width_px) x (rows * cell.height_px)`
    /// canvas (transparent when `palette.ansi` is set) so virtual placements never letterbox.
    pub fn rasterize_mermaid_fitted(
        &mut self,
        source: &str,
        width_logical: f64,
        max_cols: usize,
        max_rows: u16,
        cell: CellMetrics,
        palette: &Palette,
    ) -> Result<(Arc<RasterImage>, u16, u16), String> {
        let width_logical = width_logical.clamp(220.0, 1200.0);
        let max_c = max_cols.clamp(1, u16::MAX as usize) as u16;
        let max_r = max_rows.max(1);
        let bg = (!palette.ansi).then_some(palette.doc_bg);
        let key = CacheKey {
            kind: AssetKind::Diagram,
            content_hash: hash_str(source),
            width_key: width_logical.round() as u32,
            cell_w: cell.width_px,
            cell_h: cell.height_px,
            max_cols: max_c,
            max_rows: max_r,
            theme_hash: palette.cache_fingerprint(),
            bg_key: bg.map(|c| (c.r, c.g, c.b)),
        };
        if let Some(hit) = self.get_cached(&key) {
            let (c, r) = (hit.cell_cols, hit.cell_rows);
            return Ok((hit, c, r));
        }
        let pixmap = self.render_mermaid_pixmap(source, width_logical, palette)?;
        let (cols, rows) = fit_block_cells(pixmap.width(), pixmap.height(), max_c, max_r, cell);
        let image = Arc::new(composite_to_cell_canvas(
            &pixmap, cols, rows, cell, bg, true,
        )?);
        self.insert_cache(key, Arc::clone(&image));
        Ok((image, cols, rows))
    }

    /// Rasterizes a Mermaid diagram at its natural zoomed cell size (for Diagram Viewer panning)
    /// pre-composited onto an exact cell-aligned canvas.
    pub fn rasterize_mermaid_scaled(
        &mut self,
        source: &str,
        width_logical: f64,
        cell: CellMetrics,
        palette: &Palette,
    ) -> Result<(Arc<RasterImage>, u16, u16), String> {
        let max_cols = (MAX_PIXMAP_DIM / cell.width_px.max(1)).clamp(1, 256) as usize;
        let max_rows = (MAX_PIXMAP_DIM / cell.height_px.max(1)).clamp(1, 128) as u16;
        self.rasterize_mermaid_fitted(source, width_logical, max_cols, max_rows, cell, palette)
    }

    fn render_mermaid_pixmap(
        &mut self,
        source: &str,
        width_logical: f64,
        palette: &Palette,
    ) -> Result<Pixmap, String> {
        if palette.ansi {
            return Err("ANSI theme uses plain-text rendering".to_owned());
        }
        let diagram = parse_diagram_at(source, 0).map_err(|e| e.to_string())?;
        let (fonts, diagram_fonts) = self.ensure_fonts();
        let d_fonts = diagram_fonts
            .ok_or_else(|| "no system fonts available for diagram layout".to_owned())?;
        let scene = layout_diagram(diagram, width_logical, palette, d_fonts)?;
        diagram::rasterize_scene_pixmap(fonts, &scene, palette)
    }

    /// Rasterizes a display or inline math formula onto `palette.doc_bg` (or transparent in ANSI mode).
    pub fn rasterize_math_fitted(
        &mut self,
        latex: &str,
        display: bool,
        max_cols: usize,
        max_rows: u16,
        cell: CellMetrics,
        palette: &Palette,
    ) -> Result<(Arc<RasterImage>, u16, u16), String> {
        self.rasterize_math_fitted_on_bg(
            latex,
            display,
            max_cols,
            max_rows,
            cell,
            palette,
            palette.doc_bg,
        )
    }

    /// Rasterizes a display or inline math formula onto an explicit row background color
    /// (ignored in favor of transparency when `palette.ansi` is set).
    #[allow(clippy::too_many_arguments)]
    pub fn rasterize_math_fitted_on_bg(
        &mut self,
        latex: &str,
        display: bool,
        max_cols: usize,
        max_rows: u16,
        cell: CellMetrics,
        palette: &Palette,
        row_bg: Rgb,
    ) -> Result<(Arc<RasterImage>, u16, u16), String> {
        let kind = if display {
            AssetKind::MathDisplay
        } else {
            AssetKind::MathInline
        };
        let max_c = max_cols.clamp(1, u16::MAX as usize) as u16;
        let max_r = if display { max_rows.max(1) } else { 1 };
        let bg = (!palette.ansi).then_some(row_bg);
        let key = CacheKey {
            kind,
            content_hash: hash_str(latex),
            width_key: u32::from(display),
            cell_w: cell.width_px,
            cell_h: cell.height_px,
            max_cols: max_c,
            max_rows: max_r,
            theme_hash: palette.cache_fingerprint(),
            bg_key: bg.map(|c| (c.r, c.g, c.b)),
        };
        if let Some(hit) = self.get_cached(&key) {
            let (c, r) = (hit.cell_cols, hit.cell_rows);
            return Ok((hit, c, r));
        }
        let pixmap = self.render_math_pixmap(latex, display, palette, bg)?;
        let (cols, rows) = if display {
            fit_block_cells(pixmap.width(), pixmap.height(), max_c, max_r, cell)
        } else {
            let cols = fit_inline_math_cols(pixmap.width(), pixmap.height(), max_c, cell);
            (cols, 1)
        };
        let image = Arc::new(composite_to_cell_canvas(
            &pixmap, cols, rows, cell, bg, display,
        )?);
        self.insert_cache(key, Arc::clone(&image));
        Ok((image, cols, rows))
    }

    fn render_math_pixmap(
        &mut self,
        latex: &str,
        display: bool,
        palette: &Palette,
        bg: Option<Rgb>,
    ) -> Result<Pixmap, String> {
        if palette.ansi {
            return Err("ANSI theme uses plain-text rendering".to_owned());
        }
        let style = if display {
            MStyle::Display
        } else {
            MStyle::Text
        };
        let mut scene = self
            .math_engine
            .render(latex, style)
            .map_err(|e| e.to_string())?;
        if !scene.missing_metrics.is_empty() {
            let mut updates = Vec::new();
            let missing = scene.missing_metrics.clone();
            let _ = self.ensure_fonts();
            if let Some(fonts) = self.fonts.as_mut() {
                for cp in missing {
                    if let Some(ch) = char::from_u32(cp)
                        && self.measured_math.insert(ch)
                    {
                        updates.push((ch, fonts.measure_math_fallback(ch)));
                    }
                }
            }
            if !updates.is_empty() {
                self.math_engine
                    .set_metrics(updates)
                    .map_err(|e| e.to_string())?;
                scene = self
                    .math_engine
                    .render(latex, style)
                    .map_err(|e| e.to_string())?;
            }
        }
        let body_size = if display { 18.0 } else { 14.0 };
        let (fonts, _) = self.ensure_fonts();
        math::rasterize_scene_pixmap(fonts, &scene, body_size, palette, bg)
    }

    fn get_cached(&mut self, key: &CacheKey) -> Option<Arc<RasterImage>> {
        let img = self.cache.get(key).cloned()?;
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
        Some(img)
    }

    fn insert_cache(&mut self, key: CacheKey, image: Arc<RasterImage>) {
        let bytes = image.byte_len();
        if bytes > MAX_CACHE_BYTES {
            return;
        }
        if let Some(prev) = self.cache.remove(&key) {
            self.cached_bytes = self.cached_bytes.saturating_sub(prev.byte_len());
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        while self.cache.len() >= MAX_CACHE_ENTRIES || self.cached_bytes + bytes > MAX_CACHE_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.cache.remove(&oldest) {
                self.cached_bytes = self.cached_bytes.saturating_sub(removed.byte_len());
            }
        }
        self.cached_bytes += bytes;
        self.order.push_back(key.clone());
        self.cache.insert(key, image);
    }
}

fn pixmap_to_raster_image_with_cells(
    pixmap: Pixmap,
    cell_cols: u16,
    cell_rows: u16,
) -> Result<RasterImage, String> {
    let width_px = pixmap.width();
    let height_px = pixmap.height();
    let png = pixmap
        .encode_png()
        .map_err(|e| format!("failed to encode PNG: {e}"))?;
    Ok(RasterImage {
        width_px,
        height_px,
        cell_cols,
        cell_rows,
        png,
    })
}

fn fit_block_cells(
    src_w: u32,
    src_h: u32,
    max_cols: u16,
    max_rows: u16,
    cell: CellMetrics,
) -> (u16, u16) {
    let cw = cell.width_px.max(1) as f32;
    let ch = cell.height_px.max(1) as f32;
    let nat_cols = (src_w as f32 / cw).ceil().max(1.0);
    let nat_rows = (src_h as f32 / ch).ceil().max(1.0);
    let max_c = (u32::from(max_cols).min(MAX_PIXMAP_DIM / cell.width_px.max(1))).max(1) as f32;
    let max_r = (u32::from(max_rows).min(MAX_PIXMAP_DIM / cell.height_px.max(1))).max(1) as f32;
    let mut scale = 1.0_f32;
    if nat_cols > max_c {
        scale = scale.min(max_c / nat_cols);
    }
    if nat_rows * scale > max_r {
        scale = scale.min(max_r / nat_rows);
    }
    (
        (nat_cols * scale).round().clamp(1.0, max_c) as u16,
        (nat_rows * scale).round().clamp(1.0, max_r) as u16,
    )
}

fn fit_inline_math_cols(src_w: u32, src_h: u32, max_cols: u16, cell: CellMetrics) -> u16 {
    let max_c = u32::from(max_cols)
        .min(MAX_PIXMAP_DIM / cell.width_px.max(1))
        .max(1);
    let scaled_w = src_w as f32 * (cell.height_px as f32 / src_h.max(1) as f32);
    ((scaled_w / cell.width_px.max(1) as f32).ceil().max(1.0) as u32).min(max_c) as u16
}

fn composite_to_cell_canvas(
    src: &Pixmap,
    cols: u16,
    rows: u16,
    cell: CellMetrics,
    bg: Option<Rgb>,
    allow_downscale_only: bool,
) -> Result<RasterImage, String> {
    let canvas_w = (u32::from(cols) * cell.width_px.max(1)).clamp(1, MAX_PIXMAP_DIM);
    let canvas_h = (u32::from(rows) * cell.height_px.max(1)).clamp(1, MAX_PIXMAP_DIM);
    let src_w = src.width().max(1) as f32;
    let src_h = src.height().max(1) as f32;
    let mut scale = (canvas_w as f32 / src_w).min(canvas_h as f32 / src_h);
    if allow_downscale_only {
        scale = scale.min(1.0);
    }
    let draw_w = src_w * scale;
    let draw_h = src_h * scale;
    let dx = (canvas_w as f32 - draw_w) * 0.5;
    let dy = (canvas_h as f32 - draw_h) * 0.5;

    let mut canvas = Pixmap::new(canvas_w, canvas_h)
        .ok_or_else(|| "failed to allocate cell canvas".to_owned())?;
    canvas.fill(bg.map_or(tiny_skia::Color::TRANSPARENT, Rgb::to_skia));
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    let transform = Transform::from_scale(scale, scale).post_translate(dx, dy);
    canvas.draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
    pixmap_to_raster_image_with_cells(canvas, cols, rows)
}

pub(crate) fn fill_path(
    pixmap: &mut Pixmap,
    path: &Path,
    color: tiny_skia::Color,
    transform: Transform,
) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, transform, None);
}

pub(crate) fn stroke_path(
    pixmap: &mut Pixmap,
    path: &Path,
    color: tiny_skia::Color,
    width: f32,
    dashed: bool,
    transform: Transform,
) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash: dashed
            .then(|| StrokeDash::new(vec![4.0, 4.0], 0.0))
            .flatten(),
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, transform, None);
}

pub(crate) fn rect_path(x: f32, y: f32, w: f32, h: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(x, y);
    pb.line_to(x + w, y);
    pb.line_to(x + w, y + h);
    pb.line_to(x, y + h);
    pb.close();
    pb.finish()
}

fn hash_str(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
pub(crate) fn decode_png_rgba(png_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    let mut reader = decoder.read_info().expect("valid PNG header");
    let mut buf = vec![0; reader.output_buffer_size().expect("PNG buffer size")];
    let info = reader.next_frame(&mut buf).expect("decoded PNG frame");
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{CATPPUCCIN_LATTE, CATPPUCCIN_MOCHA, GRUVBOX_DARK_MEDIUM, Rgb};

    fn assert_no_outer_frame_border(img: &RasterImage, bg: Rgb) {
        let (w, h, rgba) = decode_png_rgba(&img.png);
        let (w, h) = (w as usize, h as usize);
        let is_bg = |x: usize, y: usize| {
            let idx = (y * w + x) * 4;
            rgba[idx].abs_diff(bg.r) <= 4
                && rgba[idx + 1].abs_diff(bg.g) <= 4
                && rgba[idx + 2].abs_diff(bg.b) <= 4
        };
        assert!((0..w).filter(|&x| is_bg(x, 0)).count() * 100 / w >= 90);
        assert!((0..w).filter(|&x| is_bg(x, h - 1)).count() * 100 / w >= 90);
        assert!((0..h).filter(|&y| is_bg(0, y)).count() * 100 / h >= 90);
        assert!((0..h).filter(|&y| is_bg(w - 1, y)).count() * 100 / h >= 90);
    }

    fn count_non_bg(img: &RasterImage, bg: Rgb) -> usize {
        let (_, _, rgba) = decode_png_rgba(&img.png);
        rgba.as_chunks::<4>()
            .0
            .iter()
            .filter(|px| {
                px[0].abs_diff(bg.r) > 6 || px[1].abs_diff(bg.g) > 6 || px[2].abs_diff(bg.b) > 6
            })
            .count()
    }

    fn has_near_color(img: &RasterImage, target: Rgb, tol: u8) -> bool {
        let (_, _, rgba) = decode_png_rgba(&img.png);
        rgba.as_chunks::<4>().0.iter().any(|px| {
            px[0].abs_diff(target.r) <= tol
                && px[1].abs_diff(target.g) <= tol
                && px[2].abs_diff(target.b) <= tol
        })
    }

    #[test]
    fn rasterizes_flowchart_mindmap_and_math_without_outer_frame() {
        let mut r = Rasterizer::new();
        let (flow, cols, rows) = r
            .rasterize_mermaid_fitted(
                "flowchart LR\n  A[本地文件夹] --> B[文档会话]\n  B --> C[终端内联]",
                640.0,
                80,
                24,
                CellMetrics::DEFAULT,
                &CATPPUCCIN_MOCHA,
            )
            .unwrap();
        assert!(cols > 0 && rows > 0 && flow.width_px > 100 && flow.height_px > 60);
        assert!(count_non_bg(&flow, CATPPUCCIN_MOCHA.doc_bg) > 500);
        assert_no_outer_frame_border(&flow, CATPPUCCIN_MOCHA.doc_bg);
        assert_eq!(flow.byte_len(), flow.png.len());

        let (mind, _, _) = r
            .rasterize_mermaid_fitted(
                "mindmap\n  Hortus\n    阅读\n      图表\n    编辑\n      公式",
                640.0,
                80,
                24,
                CellMetrics::DEFAULT,
                &CATPPUCCIN_MOCHA,
            )
            .unwrap();
        assert!(count_non_bg(&mind, CATPPUCCIN_MOCHA.doc_bg) > 300);
        assert_no_outer_frame_border(&mind, CATPPUCCIN_MOCHA.doc_bg);

        let (inline_math, _, _) = r
            .rasterize_math_fitted(
                r"\Delta t \le 16\text{ ms}",
                false,
                80,
                1,
                CellMetrics::DEFAULT,
                &CATPPUCCIN_MOCHA,
            )
            .unwrap();
        assert!(count_non_bg(&inline_math, CATPPUCCIN_MOCHA.doc_bg) > 100);
        assert_no_outer_frame_border(&inline_math, CATPPUCCIN_MOCHA.doc_bg);

        let (display_math, _, _) = r
            .rasterize_math_fitted(
                r"L(\theta) = \sum_{i=1}^{n} \int_0^1 w_i \cdot \nabla f_i(\theta)\,dt + \lambda \|\theta\|_2^2",
                true,
                80,
                8,
                CellMetrics::DEFAULT,
                &CATPPUCCIN_MOCHA,
            )
            .unwrap();
        assert!(count_non_bg(&display_math, CATPPUCCIN_MOCHA.doc_bg) > 500);
        assert_no_outer_frame_border(&display_math, CATPPUCCIN_MOCHA.doc_bg);
        let (cached, _, _) = r
            .rasterize_math_fitted(
                r"L(\theta) = \sum_{i=1}^{n} \int_0^1 w_i \cdot \nabla f_i(\theta)\,dt + \lambda \|\theta\|_2^2",
                true,
                80,
                8,
                CellMetrics::DEFAULT,
                &CATPPUCCIN_MOCHA,
            )
            .unwrap();
        assert!(Arc::ptr_eq(&display_math, &cached));
    }

    #[test]
    fn recolors_mermaid_and_math_dynamically_for_light_dark_and_custom_themes() {
        let mut custom = GRUVBOX_DARK_MEDIUM.clone();
        custom.slug = std::borrow::Cow::Owned("custom.toml".into());
        custom.doc_bg = Rgb::hex(0x101820);
        custom.node_bg = Rgb::hex(0x1D2B38);
        custom.math_fg = Rgb::hex(0xFFA657);

        let mut r = Rasterizer::new();
        let src = "flowchart LR\n  A[Start] --> B[End]";
        let latex = r"L(\theta) = \sum_{i=1}^{n} w_i";
        for palette in [&CATPPUCCIN_LATTE, &GRUVBOX_DARK_MEDIUM, &custom] {
            let (diag, _, _) = r
                .rasterize_mermaid_fitted(src, 560.0, 80, 24, CellMetrics::DEFAULT, palette)
                .unwrap();
            assert_no_outer_frame_border(&diag, palette.doc_bg);
            assert!(has_near_color(&diag, palette.doc_bg, 2));
            assert!(has_near_color(&diag, palette.node_bg, 3));
            let (math, _, _) = r
                .rasterize_math_fitted(latex, true, 80, 8, CellMetrics::DEFAULT, palette)
                .unwrap();
            assert_no_outer_frame_border(&math, palette.doc_bg);
            assert!(has_near_color(&math, palette.doc_bg, 2));
            assert!(has_near_color(&math, palette.math_fg, 4));
        }

        let mut custom_v2 = custom.clone();
        custom_v2.doc_bg = Rgb::hex(0xF6F2E8);
        custom_v2.dark = false;
        custom_v2.math_fg = Rgb::hex(0x7A2048);
        let (v1, _, _) = r
            .rasterize_math_fitted(latex, true, 80, 8, CellMetrics::DEFAULT, &custom)
            .unwrap();
        let (v2, _, _) = r
            .rasterize_math_fitted(latex, true, 80, 8, CellMetrics::DEFAULT, &custom_v2)
            .unwrap();
        assert!(!Arc::ptr_eq(&v1, &v2));
        assert!(has_near_color(&v2, custom_v2.doc_bg, 2));
        assert!(has_near_color(&v2, custom_v2.math_fg, 4));
    }
}
