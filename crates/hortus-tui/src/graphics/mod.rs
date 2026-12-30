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

pub use diagram_ascii::render_mermaid_ascii;

use crate::theme::Palette;
use diagram::layout_diagram;
use fonts::FontAtlas;
use hortus_diagram::{Scene as DiagramScene, SystemFonts, parse_diagram_at};
use hortus_math::{Engine as MathEngine, Style as MStyle};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, StrokeDash, Transform,
};

const MAX_CACHE_ENTRIES: usize = 64;
const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;
const MAX_PIXMAP_DIM: u32 = 4096;
const RASTER_SCALE: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetKind {
    Diagram,
    MathDisplay,
    MathInline,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    kind: AssetKind,
    content_hash: u64,
    width_key: u32,
    theme_hash: u64,
}

/// Owned 2x PNG bitmap produced by pure-Rust rasterization (no resident RGBA duplicate).
#[derive(Clone, Debug)]
pub struct RasterImage {
    pub width_px: u32,
    pub height_px: u32,
    pub png: Vec<u8>,
}

impl RasterImage {
    pub fn byte_len(&self) -> usize {
        self.png.len()
    }
}

pub struct Rasterizer {
    fonts: FontAtlas,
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
    pub fn new() -> Self {
        Self {
            fonts: FontAtlas::new(),
            diagram_fonts: SystemFonts::new().ok(),
            math_engine: MathEngine::default(),
            measured_math: HashSet::new(),
            cache: HashMap::new(),
            order: VecDeque::new(),
            cached_bytes: 0,
        }
    }

    pub fn rasterize_mermaid(
        &mut self,
        source: &str,
        width_logical: f64,
        palette: &Palette,
    ) -> Result<Arc<RasterImage>, String> {
        let width_logical = width_logical.clamp(220.0, 1200.0);
        let key = CacheKey {
            kind: AssetKind::Diagram,
            content_hash: hash_str(source),
            width_key: width_logical.round() as u32,
            theme_hash: palette.cache_fingerprint(),
        };
        if let Some(hit) = self.get_cached(&key) {
            return Ok(hit);
        }
        let diagram = parse_diagram_at(source, 0).map_err(|e| e.to_string())?;
        let fonts = self
            .diagram_fonts
            .as_mut()
            .ok_or_else(|| "no system fonts available for diagram layout".to_owned())?;
        let scene = layout_diagram(diagram, width_logical, palette, fonts)?;
        let image = Arc::new(self.rasterize_diagram_scene(&scene, palette)?);
        self.insert_cache(key, Arc::clone(&image));
        Ok(image)
    }

    pub fn rasterize_math(
        &mut self,
        latex: &str,
        display: bool,
        palette: &Palette,
    ) -> Result<Arc<RasterImage>, String> {
        let kind = if display {
            AssetKind::MathDisplay
        } else {
            AssetKind::MathInline
        };
        let key = CacheKey {
            kind,
            content_hash: hash_str(latex),
            width_key: u32::from(display),
            theme_hash: palette.cache_fingerprint(),
        };
        if let Some(hit) = self.get_cached(&key) {
            return Ok(hit);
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
            for &cp in &scene.missing_metrics {
                if let Some(ch) = char::from_u32(cp)
                    && self.measured_math.insert(ch)
                {
                    updates.push((ch, self.fonts.measure_math_fallback(ch)));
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
        let image = Arc::new(self.rasterize_math_scene(&scene, body_size, palette)?);
        self.insert_cache(key, Arc::clone(&image));
        Ok(image)
    }

    pub fn rasterize_diagram_scene(
        &mut self,
        scene: &DiagramScene,
        palette: &Palette,
    ) -> Result<RasterImage, String> {
        diagram::rasterize_scene(&mut self.fonts, scene, palette)
    }

    pub fn rasterize_math_scene(
        &mut self,
        scene: &hortus_math::Scene,
        body_size: f64,
        palette: &Palette,
    ) -> Result<RasterImage, String> {
        math::rasterize_scene(&mut self.fonts, scene, body_size, palette)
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

pub(crate) fn pixmap_to_raster_image(pixmap: Pixmap) -> Result<RasterImage, String> {
    let width_px = pixmap.width();
    let height_px = pixmap.height();
    let png = pixmap
        .encode_png()
        .map_err(|e| format!("failed to encode PNG: {e}"))?;
    Ok(RasterImage {
        width_px,
        height_px,
        png,
    })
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
        rgba.chunks_exact(4)
            .filter(|px| {
                px[0].abs_diff(bg.r) > 6 || px[1].abs_diff(bg.g) > 6 || px[2].abs_diff(bg.b) > 6
            })
            .count()
    }

    fn has_near_color(img: &RasterImage, target: Rgb, tol: u8) -> bool {
        let (_, _, rgba) = decode_png_rgba(&img.png);
        rgba.chunks_exact(4).any(|px| {
            px[0].abs_diff(target.r) <= tol
                && px[1].abs_diff(target.g) <= tol
                && px[2].abs_diff(target.b) <= tol
        })
    }

    #[test]
    fn rasterizes_flowchart_mindmap_and_math_without_outer_frame() {
        let mut r = Rasterizer::new();
        let flow = r
            .rasterize_mermaid(
                "flowchart LR\n  A[本地文件夹] --> B[文档会话]\n  B --> C[终端内联]",
                640.0,
                &CATPPUCCIN_MOCHA,
            )
            .unwrap();
        assert!(flow.width_px > 100 && flow.height_px > 60);
        assert!(count_non_bg(&flow, CATPPUCCIN_MOCHA.doc_bg) > 500);
        assert_no_outer_frame_border(&flow, CATPPUCCIN_MOCHA.doc_bg);
        assert_eq!(flow.byte_len(), flow.png.len());

        let mind = r
            .rasterize_mermaid(
                "mindmap\n  Hortus\n    阅读\n      图表\n    编辑\n      公式",
                640.0,
                &CATPPUCCIN_MOCHA,
            )
            .unwrap();
        assert!(count_non_bg(&mind, CATPPUCCIN_MOCHA.doc_bg) > 300);
        assert_no_outer_frame_border(&mind, CATPPUCCIN_MOCHA.doc_bg);

        let inline_math = r
            .rasterize_math(r"\Delta t \le 16\text{ ms}", false, &CATPPUCCIN_MOCHA)
            .unwrap();
        assert!(count_non_bg(&inline_math, CATPPUCCIN_MOCHA.doc_bg) > 100);
        assert_no_outer_frame_border(&inline_math, CATPPUCCIN_MOCHA.doc_bg);

        let display_math = r
            .rasterize_math(
                r"L(\theta) = \sum_{i=1}^{n} \int_0^1 w_i \cdot \nabla f_i(\theta)\,dt + \lambda \|\theta\|_2^2",
                true,
                &CATPPUCCIN_MOCHA,
            )
            .unwrap();
        assert!(count_non_bg(&display_math, CATPPUCCIN_MOCHA.doc_bg) > 500);
        assert_no_outer_frame_border(&display_math, CATPPUCCIN_MOCHA.doc_bg);
        let cached = r
            .rasterize_math(
                r"L(\theta) = \sum_{i=1}^{n} \int_0^1 w_i \cdot \nabla f_i(\theta)\,dt + \lambda \|\theta\|_2^2",
                true,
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
            let diag = r.rasterize_mermaid(src, 560.0, palette).unwrap();
            assert_no_outer_frame_border(&diag, palette.doc_bg);
            assert!(has_near_color(&diag, palette.doc_bg, 2));
            assert!(has_near_color(&diag, palette.node_bg, 3));
            let math = r.rasterize_math(latex, true, palette).unwrap();
            assert_no_outer_frame_border(&math, palette.doc_bg);
            assert!(has_near_color(&math, palette.doc_bg, 2));
            assert!(has_near_color(&math, palette.math_fg, 4));
        }

        let mut custom_v2 = custom.clone();
        custom_v2.doc_bg = Rgb::hex(0xF6F2E8);
        custom_v2.dark = false;
        custom_v2.math_fg = Rgb::hex(0x7A2048);
        let v1 = r.rasterize_math(latex, true, &custom).unwrap();
        let v2 = r.rasterize_math(latex, true, &custom_v2).unwrap();
        assert!(!Arc::ptr_eq(&v1, &v2));
        assert!(has_near_color(&v2, custom_v2.doc_bg, 2));
        assert!(has_near_color(&v2, custom_v2.math_fg, 4));
    }
}
