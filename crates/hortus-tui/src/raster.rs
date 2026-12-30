// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Pure-Rust 2x RGBA rasterizer for `hortus-diagram::Scene` and `hortus-math::Scene`.
//!
//! Renders diagrams and formulas directly onto the active theme surface with zero
//! outer `1px` container border, backed by a bounded LRU cache.

use crate::fonts::FontAtlas;
use crate::theme::{Palette, Rgb};
use hortus_diagram::{
    Color as DColor, Diagram, EdgeLine, LayoutOptions, Marker, Point as DPoint, Primitive, Rect,
    Scene as DiagramScene, Shape, SystemFonts, Theme as DTheme, layout, layout_architecture,
    layout_block, layout_c4, layout_class, layout_er, layout_gantt, layout_git_graph, layout_graph,
    layout_journey, layout_kanban, layout_packet, layout_pie, layout_quadrant, layout_radar,
    layout_requirement, layout_sankey, layout_sequence, layout_state, layout_timeline,
    layout_treemap, layout_xy_chart, parse_diagram_at,
};
use hortus_math::{Command as MCommand, Engine as MathEngine, Item as MItem, Style as MStyle};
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

/// Owned 2x RGBA bitmap produced by pure-Rust rasterization.
#[derive(Clone, Debug)]
pub struct RasterImage {
    pub width_px: u32,
    pub height_px: u32,
    /// Straight RGBA8 pixels (`width_px * height_px * 4` bytes).
    pub rgba: Vec<u8>,
    pub png: Vec<u8>,
}

impl RasterImage {
    pub fn byte_len(&self) -> usize {
        self.rgba.len() + self.png.len()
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

    /// Parses, lays out, and rasterizes a Mermaid diagram source directly onto `palette.doc_bg`.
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
        let scene = self.layout_diagram(diagram, width_logical, palette)?;
        let image = Arc::new(self.rasterize_diagram_scene(&scene, palette)?);
        self.insert_cache(key, Arc::clone(&image));
        Ok(image)
    }

    /// Lays out and rasterizes a LaTeX formula directly onto `palette.doc_bg` in `palette.math_fg`.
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
            width_key: if display { 1 } else { 0 },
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
        let logical_w = scene.width.max(16.0) as f32;
        let logical_h = scene.height.max(16.0) as f32;
        let px_w = ((logical_w * RASTER_SCALE).ceil() as u32).clamp(1, MAX_PIXMAP_DIM);
        let px_h = ((logical_h * RASTER_SCALE).ceil() as u32).clamp(1, MAX_PIXMAP_DIM);
        let scale_x = px_w as f32 / logical_w;
        let scale_y = px_h as f32 / logical_h;
        let scale = scale_x.min(scale_y);

        let mut pixmap = Pixmap::new(px_w, px_h)
            .ok_or_else(|| "failed to allocate diagram pixmap".to_owned())?;
        pixmap.fill(palette.doc_bg.to_skia());

        let transform = Transform::from_scale(scale, scale);
        for primitive in &scene.primitives {
            match primitive {
                Primitive::RoundedRect {
                    rect,
                    radius,
                    color,
                } => {
                    if is_full_canvas_rect(rect, scene.width, scene.height) {
                        // Never paint a 1px rectangular canvas box around diagrams.
                        continue;
                    }
                    let mapped = remap_diagram_fill(*color, palette);
                    fill_rounded_rect(&mut pixmap, rect, *radius as f32, mapped, transform);
                }
                Primitive::LabelBackground { rect, color, .. } => {
                    let mapped = if is_neutral(*color) && color.a > 0.001 {
                        palette.doc_bg.to_skia_alpha(color.a as f32)
                    } else {
                        remap_diagram_fill(*color, palette)
                    };
                    fill_rounded_rect(&mut pixmap, rect, 4.0, mapped, transform);
                }
                Primitive::Line {
                    from,
                    to,
                    width,
                    color,
                } => {
                    let mut pb = PathBuilder::new();
                    pb.move_to(from.x as f32, from.y as f32);
                    pb.line_to(to.x as f32, to.y as f32);
                    if let Some(path) = pb.finish() {
                        let mapped = remap_diagram_stroke(*color, palette);
                        stroke_path(
                            &mut pixmap,
                            &path,
                            mapped,
                            (*width as f32).max(0.75),
                            false,
                            transform,
                        );
                    }
                }
                Primitive::GraphShape {
                    rect,
                    shape,
                    outline,
                    details,
                    fill,
                    stroke,
                    stroke_width,
                } => {
                    if is_full_canvas_rect(rect, scene.width, scene.height) {
                        continue;
                    }
                    let mapped_fill = remap_diagram_fill(*fill, palette);
                    let mapped_stroke = remap_diagram_stroke(*stroke, palette);
                    if outline.len() == 2 {
                        let mut pb = PathBuilder::new();
                        pb.move_to(outline[0].x as f32, outline[0].y as f32);
                        pb.line_to(outline[1].x as f32, outline[1].y as f32);
                        if let Some(path) = pb.finish() {
                            stroke_path(
                                &mut pixmap,
                                &path,
                                mapped_stroke,
                                (*stroke_width as f32).max(0.75),
                                false,
                                transform,
                            );
                        }
                    } else {
                        let path = if outline.is_empty()
                            && matches!(shape, Shape::Rectangle | Shape::Rounded | Shape::Stadium)
                        {
                            let radius = if matches!(shape, Shape::Stadium) {
                                rect.width.min(rect.height) as f32 / 2.0
                            } else {
                                (rect.height as f32 / 2.0).min(10.0)
                            };
                            rounded_rect_path(rect, radius)
                        } else {
                            polygon_path(outline, true)
                        };
                        if let Some(path) = path {
                            if fill.a > 0.001 {
                                fill_path(&mut pixmap, &path, mapped_fill, transform);
                            }
                            if stroke.a > 0.001 && *stroke_width > 0.0 {
                                stroke_path(
                                    &mut pixmap,
                                    &path,
                                    mapped_stroke,
                                    (*stroke_width as f32).max(0.75),
                                    false,
                                    transform,
                                );
                            }
                        }
                    }
                    if stroke.a > 0.001 && *stroke_width > 0.0 {
                        for detail in details {
                            if let Some(path) = polygon_path(detail, false) {
                                stroke_path(
                                    &mut pixmap,
                                    &path,
                                    mapped_stroke,
                                    (*stroke_width as f32).max(0.75),
                                    false,
                                    transform,
                                );
                            }
                        }
                    }
                }
                Primitive::GraphPath {
                    corner_radius,
                    points,
                    line,
                    start,
                    end,
                    color,
                    width,
                    ..
                } => {
                    if points.len() < 2 {
                        continue;
                    }
                    let mapped = remap_diagram_stroke(*color, palette);
                    if let Some(path) = rounded_polyline_path(points, *corner_radius as f32) {
                        stroke_path(
                            &mut pixmap,
                            &path,
                            mapped,
                            (*width as f32).max(0.75),
                            *line == EdgeLine::Dotted,
                            transform,
                        );
                    }
                    draw_marker(&mut pixmap, *start, points, true, mapped, transform);
                    draw_marker(&mut pixmap, *end, points, false, mapped, transform);
                }
                Primitive::Text(_) => {}
            }
        }

        // Paint text spans on top of node surfaces and connector paths.
        for primitive in &scene.primitives {
            if let Primitive::Text(span) = primitive {
                if span.text.is_empty() || span.width <= 0.0 {
                    continue;
                }
                let mono = span.font_family.to_ascii_lowercase().contains("mono")
                    || span.font_family.eq_ignore_ascii_case("menlo");
                let text_color = remap_diagram_text(span.color, palette);
                let paths = self.fonts.shape_text_paths(
                    &span.text,
                    span.baseline.x as f32,
                    span.baseline.y as f32,
                    span.font_size as f32,
                    span.font_weight,
                    mono,
                );
                for path in paths {
                    fill_path(&mut pixmap, &path, text_color, transform);
                }
            }
        }

        pixmap_to_raster_image(pixmap)
    }

    pub fn rasterize_math_scene(
        &mut self,
        scene: &hortus_math::Scene,
        body_size: f64,
        palette: &Palette,
    ) -> Result<RasterImage, String> {
        let em = (body_size * hortus_math::TYPOGRAPHY_SCALE) as f32;
        let pad_x = 8.0_f32;
        let pad_y = 6.0_f32;
        let logical_w = (scene.width as f32 * em + pad_x * 2.0).max(12.0);
        let logical_h = ((scene.height + scene.depth) as f32 * em + pad_y * 2.0).max(12.0);
        let px_w = ((logical_w * RASTER_SCALE).ceil() as u32).clamp(1, MAX_PIXMAP_DIM);
        let px_h = ((logical_h * RASTER_SCALE).ceil() as u32).clamp(1, MAX_PIXMAP_DIM);
        let scale = (px_w as f32 / logical_w).min(px_h as f32 / logical_h);

        let mut pixmap =
            Pixmap::new(px_w, px_h).ok_or_else(|| "failed to allocate math pixmap".to_owned())?;
        pixmap.fill(palette.doc_bg.to_skia());

        let transform =
            Transform::from_scale(scale, scale).post_translate(pad_x * scale, pad_y * scale);
        let default_fg = palette.math_fg.to_skia();

        for item in &scene.items {
            match item {
                MItem::Glyph {
                    x,
                    y,
                    scale: gscale,
                    font,
                    codepoint,
                    fallback,
                    color,
                } => {
                    let size_px = (*gscale as f32 * em).max(1.0);
                    let fg = math_color(color, default_fg);
                    if let Some(path) = self.fonts.math_glyph_path(
                        font,
                        *codepoint,
                        *fallback,
                        *x as f32 * em,
                        *y as f32 * em,
                        size_px,
                    ) {
                        fill_path(&mut pixmap, &path, fg, transform);
                    }
                }
                MItem::Line {
                    x,
                    y,
                    width,
                    thickness,
                    dashed,
                    color,
                } => {
                    let fg = math_color(color, default_fg);
                    let thick = (*thickness as f32 * em).max(0.75);
                    if *dashed {
                        let mut pb = PathBuilder::new();
                        pb.move_to(*x as f32 * em, *y as f32 * em);
                        pb.line_to((*x + *width) as f32 * em, *y as f32 * em);
                        if let Some(path) = pb.finish() {
                            stroke_path(&mut pixmap, &path, fg, thick, true, transform);
                        }
                    } else if let Some(path) = rect_path(
                        *x as f32 * em,
                        *y as f32 * em - thick / 2.0,
                        (*width as f32 * em).max(0.5),
                        thick,
                    ) {
                        fill_path(&mut pixmap, &path, fg, transform);
                    }
                }
                MItem::Rect {
                    x,
                    y,
                    width,
                    height,
                    color,
                } => {
                    let fg = math_color(color, default_fg);
                    if let Some(path) = rect_path(
                        *x as f32 * em,
                        *y as f32 * em,
                        (*width as f32 * em).max(0.5),
                        (*height as f32 * em).max(0.5),
                    ) {
                        fill_path(&mut pixmap, &path, fg, transform);
                    }
                }
                MItem::Path {
                    x,
                    y,
                    commands,
                    fill,
                    color,
                } => {
                    let fg = math_color(color, default_fg);
                    let ox = *x as f32 * em;
                    let oy = *y as f32 * em;
                    let mut pb = PathBuilder::new();
                    for cmd in commands {
                        match cmd {
                            MCommand::MoveTo { x, y } => {
                                pb.move_to(ox + *x as f32 * em, oy + *y as f32 * em);
                            }
                            MCommand::LineTo { x, y } => {
                                pb.line_to(ox + *x as f32 * em, oy + *y as f32 * em);
                            }
                            MCommand::QuadTo { x1, y1, x, y } => {
                                pb.quad_to(
                                    ox + *x1 as f32 * em,
                                    oy + *y1 as f32 * em,
                                    ox + *x as f32 * em,
                                    oy + *y as f32 * em,
                                );
                            }
                            MCommand::CubicTo {
                                x1,
                                y1,
                                x2,
                                y2,
                                x,
                                y,
                            } => {
                                pb.cubic_to(
                                    ox + *x1 as f32 * em,
                                    oy + *y1 as f32 * em,
                                    ox + *x2 as f32 * em,
                                    oy + *y2 as f32 * em,
                                    ox + *x as f32 * em,
                                    oy + *y as f32 * em,
                                );
                            }
                            MCommand::Close => pb.close(),
                        }
                    }
                    if let Some(path) = pb.finish() {
                        if *fill {
                            fill_path(&mut pixmap, &path, fg, transform);
                        } else {
                            stroke_path(&mut pixmap, &path, fg, 1.5, false, transform);
                        }
                    }
                }
            }
        }

        pixmap_to_raster_image(pixmap)
    }

    fn layout_diagram(
        &mut self,
        diagram: Diagram,
        width: f64,
        palette: &Palette,
    ) -> Result<DiagramScene, String> {
        let Some(fonts) = self.diagram_fonts.as_mut() else {
            return Err("no system fonts available for diagram layout".into());
        };
        let options = LayoutOptions {
            width,
            theme: if palette.dark {
                DTheme::Dark
            } else {
                DTheme::Light
            },
            collapsed: HashSet::new(),
            ..LayoutOptions::default()
        };
        let scene = (match diagram {
            Diagram::Tree(tree) => layout(&tree, &options, fonts),
            Diagram::Graph(graph) => layout_graph(&graph, &options, fonts).map(|g| g.scene),
            Diagram::Sequence(seq) => layout_sequence(&seq, &options, fonts),
            Diagram::State(state) => layout_state(&state, &options, fonts),
            Diagram::Class(class) => layout_class(&class, &options, fonts),
            Diagram::Er(er) => layout_er(&er, &options, fonts),
            Diagram::Pie(pie) => layout_pie(&pie, &options, fonts),
            Diagram::Timeline(tl) => layout_timeline(&tl, &options, fonts),
            Diagram::Quadrant(q) => layout_quadrant(&q, &options, fonts),
            Diagram::Gantt(g) => layout_gantt(&g, &options, fonts),
            Diagram::GitGraph(gg) => layout_git_graph(&gg, &options, fonts),
            Diagram::XyChart(xy) => layout_xy_chart(&xy, &options, fonts),
            Diagram::Journey(j) => layout_journey(&j, &options, fonts),
            Diagram::Kanban(k) => layout_kanban(&k, &options, fonts),
            Diagram::Radar(r) => layout_radar(&r, &options, fonts),
            Diagram::Sankey(s) => layout_sankey(&s, &options, fonts),
            Diagram::Treemap(t) => layout_treemap(&t, &options, fonts),
            Diagram::Packet(p) => layout_packet(&p, &options, fonts),
            Diagram::Block(b) => layout_block(&b, &options, fonts),
            Diagram::Requirement(req) => layout_requirement(&req, &options, fonts),
            Diagram::Architecture(arch) => layout_architecture(&arch, &options, fonts),
            Diagram::C4(c4) => layout_c4(&c4, &options, fonts),
        })
        .map_err(|e| e.to_string())?;
        Ok(scene)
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

fn is_full_canvas_rect(rect: &Rect, scene_w: f64, scene_h: f64) -> bool {
    rect.x <= 2.0 && rect.y <= 2.0 && rect.width >= scene_w - 4.0 && rect.height >= scene_h - 4.0
}

fn is_neutral(c: DColor) -> bool {
    let spread = c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b);
    spread < 0.08
}

fn remap_diagram_fill(c: DColor, palette: &Palette) -> tiny_skia::Color {
    if c.a <= 0.001 {
        return tiny_skia::Color::TRANSPARENT;
    }
    if is_neutral(c) {
        let lum = c.relative_luminance();
        let target: Rgb = if palette.dark {
            if lum < 0.009 {
                palette.doc_bg
            } else if lum < 0.0125 {
                palette.container_bg
            } else if lum < 0.016 {
                palette.node_bg
            } else {
                palette.node_header_bg
            }
        } else if lum > 0.93 {
            palette.node_bg
        } else if lum > 0.84 {
            palette.container_bg
        } else {
            palette.node_header_bg
        };
        return target.to_skia_alpha(c.a as f32);
    }
    skia_color(c)
}

fn remap_diagram_stroke(c: DColor, palette: &Palette) -> tiny_skia::Color {
    if c.a <= 0.001 {
        return tiny_skia::Color::TRANSPARENT;
    }
    if is_neutral(c) {
        let lum = c.relative_luminance();
        let target = if palette.dark {
            if lum < 0.053 {
                palette.container_stroke
            } else if lum < 0.12 {
                palette.node_stroke
            } else {
                palette.edge_fg
            }
        } else if lum < 0.35 {
            palette.edge_fg
        } else if lum < 0.54 {
            palette.node_stroke
        } else {
            palette.container_stroke
        };
        return target.to_skia_alpha(c.a as f32);
    }
    skia_color(c)
}

fn remap_diagram_text(c: DColor, palette: &Palette) -> tiny_skia::Color {
    if c.a <= 0.001 {
        return tiny_skia::Color::TRANSPARENT;
    }
    if is_neutral(c) {
        let lum = c.relative_luminance();
        let target = if palette.dark {
            if lum > 0.66 {
                palette.ink_primary
            } else if lum > 0.39 {
                palette.ink_secondary
            } else {
                palette.ink_muted
            }
        } else if lum < 0.022 {
            palette.ink_primary
        } else if lum < 0.09 {
            palette.ink_secondary
        } else {
            palette.ink_muted
        };
        return target.to_skia_alpha(c.a as f32);
    }
    skia_color(c)
}

fn skia_color(c: DColor) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba(
        c.r.clamp(0.0, 1.0) as f32,
        c.g.clamp(0.0, 1.0) as f32,
        c.b.clamp(0.0, 1.0) as f32,
        c.a.clamp(0.0, 1.0) as f32,
    )
    .unwrap_or(tiny_skia::Color::WHITE)
}

fn math_color(color: &hortus_math::Color, default_fg: tiny_skia::Color) -> tiny_skia::Color {
    if color.foreground {
        default_fg
    } else {
        tiny_skia::Color::from_rgba(
            color.rgba[0].clamp(0.0, 1.0),
            color.rgba[1].clamp(0.0, 1.0),
            color.rgba[2].clamp(0.0, 1.0),
            color.rgba[3].clamp(0.0, 1.0),
        )
        .unwrap_or(default_fg)
    }
}

fn fill_path(pixmap: &mut Pixmap, path: &Path, color: tiny_skia::Color, transform: Transform) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, transform, None);
}

fn stroke_path(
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
    let dash = if dashed {
        StrokeDash::new(vec![4.0, 4.0], 0.0)
    } else {
        None
    };
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, transform, None);
}

fn fill_rounded_rect(
    pixmap: &mut Pixmap,
    rect: &Rect,
    radius: f32,
    color: tiny_skia::Color,
    transform: Transform,
) {
    if let Some(path) = rounded_rect_path(rect, radius) {
        fill_path(pixmap, &path, color, transform);
    }
}

fn rect_path(x: f32, y: f32, w: f32, h: f32) -> Option<Path> {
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

fn rounded_rect_path(rect: &Rect, radius: f32) -> Option<Path> {
    let x = rect.x as f32;
    let y = rect.y as f32;
    let w = rect.width as f32;
    let h = rect.height as f32;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.clamp(0.0, (w / 2.0).min(h / 2.0));
    if r < 0.1 {
        return rect_path(x, y, w, h);
    }
    const K: f32 = 0.552_284_8;
    let c = r * K;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + c, y, x + w, y + r - c, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + c, x + w - r + c, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - c, y + h, x, y + h - r + c, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - c, x + r - c, y, x + r, y);
    pb.close();
    pb.finish()
}

fn polygon_path(points: &[DPoint], closed: bool) -> Option<Path> {
    let first = points.first()?;
    let mut pb = PathBuilder::new();
    pb.move_to(first.x as f32, first.y as f32);
    for p in &points[1..] {
        pb.line_to(p.x as f32, p.y as f32);
    }
    if closed {
        pb.close();
    }
    pb.finish()
}

fn rounded_polyline_path(points: &[DPoint], corner_radius: f32) -> Option<Path> {
    let first = points.first()?;
    let mut pb = PathBuilder::new();
    pb.move_to(first.x as f32, first.y as f32);
    if points.len() > 2 {
        for triple in points.windows(3) {
            let (a, b, c) = (triple[0], triple[1], triple[2]);
            let in_len = (b.x - a.x).hypot(b.y - a.y) as f32;
            let out_len = (c.x - b.x).hypot(c.y - b.y) as f32;
            let r = corner_radius.min(in_len / 2.0).min(out_len / 2.0);
            if r > 0.05 && in_len > 0.01 && out_len > 0.01 {
                let p1x = b.x as f32 + (a.x - b.x) as f32 * r / in_len;
                let p1y = b.y as f32 + (a.y - b.y) as f32 * r / in_len;
                let p2x = b.x as f32 + (c.x - b.x) as f32 * r / out_len;
                let p2y = b.y as f32 + (c.y - b.y) as f32 * r / out_len;
                pb.line_to(p1x, p1y);
                pb.quad_to(b.x as f32, b.y as f32, p2x, p2y);
            } else {
                pb.line_to(b.x as f32, b.y as f32);
            }
        }
    }
    if let Some(last) = points.last() {
        pb.line_to(last.x as f32, last.y as f32);
    }
    pb.finish()
}

fn draw_marker(
    pixmap: &mut Pixmap,
    marker: Marker,
    points: &[DPoint],
    at_start: bool,
    color: tiny_skia::Color,
    transform: Transform,
) {
    if marker == Marker::None || points.len() < 2 {
        return;
    }
    let (tip, prev) = if at_start {
        (points[0], points[1])
    } else {
        (points[points.len() - 1], points[points.len() - 2])
    };
    let dx = tip.x - prev.x;
    let dy = tip.y - prev.y;
    let len = dx.hypot(dy);
    if len <= 0.001 {
        return;
    }
    let ux = (dx / len) as f32;
    let uy = (dy / len) as f32;
    let tx = tip.x as f32;
    let ty = tip.y as f32;
    match marker {
        Marker::None => {}
        Marker::Arrow => {
            let mut pb = PathBuilder::new();
            pb.move_to(tx, ty);
            pb.line_to(tx - ux * 9.0 - uy * 4.0, ty - uy * 9.0 + ux * 4.0);
            pb.line_to(tx - ux * 9.0 + uy * 4.0, ty - uy * 9.0 - ux * 4.0);
            pb.close();
            if let Some(path) = pb.finish() {
                fill_path(pixmap, &path, color, transform);
            }
        }
        Marker::Circle => {
            if let Some(path) = PathBuilder::from_circle(tx - ux * 4.25, ty - uy * 4.25, 3.5) {
                fill_path(pixmap, &path, color, transform);
                stroke_path(pixmap, &path, color, 1.5, false, transform);
            }
        }
        Marker::Cross => {
            let cx = tx - ux * 5.0;
            let cy = ty - uy * 5.0;
            for sign in [-1.0_f32, 1.0] {
                let mut pb = PathBuilder::new();
                pb.move_to(
                    cx - ux * 3.0 - uy * 3.0 * sign,
                    cy - uy * 3.0 + ux * 3.0 * sign,
                );
                pb.line_to(
                    cx + ux * 3.0 + uy * 3.0 * sign,
                    cy + uy * 3.0 - ux * 3.0 * sign,
                );
                if let Some(path) = pb.finish() {
                    stroke_path(pixmap, &path, color, 1.5, false, transform);
                }
            }
        }
    }
}

fn pixmap_to_raster_image(pixmap: Pixmap) -> Result<RasterImage, String> {
    let width_px = pixmap.width();
    let height_px = pixmap.height();
    let mut rgba = Vec::with_capacity((width_px as usize) * (height_px as usize) * 4);
    for px in pixmap.pixels() {
        let c = px.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    let png = pixmap
        .encode_png()
        .map_err(|e| format!("failed to encode PNG: {e}"))?;
    Ok(RasterImage {
        width_px,
        height_px,
        rgba,
        png,
    })
}

fn hash_str(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::CATPPUCCIN_MOCHA;

    fn assert_no_outer_frame_border(img: &RasterImage, bg: Rgb) {
        let w = img.width_px as usize;
        let h = img.height_px as usize;
        let is_bg = |x: usize, y: usize| {
            let idx = (y * w + x) * 4;
            let dr = img.rgba[idx].abs_diff(bg.r);
            let dg = img.rgba[idx + 1].abs_diff(bg.g);
            let db = img.rgba[idx + 2].abs_diff(bg.b);
            dr <= 4 && dg <= 4 && db <= 4
        };
        let top_bg = (0..w).filter(|&x| is_bg(x, 0)).count();
        let bottom_bg = (0..w).filter(|&x| is_bg(x, h - 1)).count();
        let left_bg = (0..h).filter(|&y| is_bg(0, y)).count();
        let right_bg = (0..h).filter(|&y| is_bg(w - 1, y)).count();
        assert!(
            top_bg * 100 / w >= 90,
            "top edge painted border: {top_bg}/{w}"
        );
        assert!(
            bottom_bg * 100 / w >= 90,
            "bottom edge painted border: {bottom_bg}/{w}"
        );
        assert!(
            left_bg * 100 / h >= 90,
            "left edge painted border: {left_bg}/{h}"
        );
        assert!(
            right_bg * 100 / h >= 90,
            "right edge painted border: {right_bg}/{h}"
        );
    }

    fn count_non_bg_pixels(img: &RasterImage, bg: Rgb) -> usize {
        img.rgba
            .chunks_exact(4)
            .filter(|px| {
                px[0].abs_diff(bg.r) > 6 || px[1].abs_diff(bg.g) > 6 || px[2].abs_diff(bg.b) > 6
            })
            .count()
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
            .expect("flowchart raster");
        assert!(flow.width_px > 100 && flow.height_px > 60);
        assert!(count_non_bg_pixels(&flow, CATPPUCCIN_MOCHA.doc_bg) > 500);
        assert_no_outer_frame_border(&flow, CATPPUCCIN_MOCHA.doc_bg);
        assert!(flow.png.starts_with(b"\x89PNG\r\n\x1a\n"));

        let mind = r
            .rasterize_mermaid(
                "mindmap\n  Hortus\n    阅读\n      图表\n    编辑\n      公式",
                640.0,
                &CATPPUCCIN_MOCHA,
            )
            .expect("mindmap raster");
        assert!(mind.width_px > 100 && mind.height_px > 60);
        assert!(count_non_bg_pixels(&mind, CATPPUCCIN_MOCHA.doc_bg) > 300);
        assert_no_outer_frame_border(&mind, CATPPUCCIN_MOCHA.doc_bg);

        let inline_math = r
            .rasterize_math(r"\Delta t \le 16\text{ ms}", false, &CATPPUCCIN_MOCHA)
            .expect("inline math raster");
        assert!(count_non_bg_pixels(&inline_math, CATPPUCCIN_MOCHA.doc_bg) > 100);
        assert_no_outer_frame_border(&inline_math, CATPPUCCIN_MOCHA.doc_bg);

        let display_math = r
            .rasterize_math(
                r"L(\theta) = \sum_{i=1}^{n} \int_0^1 w_i \cdot \nabla f_i(\theta)\,dt + \lambda \|\theta\|_2^2",
                true,
                &CATPPUCCIN_MOCHA,
            )
            .expect("display math raster");
        assert!(display_math.width_px > 150 && display_math.height_px > 40);
        assert!(count_non_bg_pixels(&display_math, CATPPUCCIN_MOCHA.doc_bg) > 500);
        assert_no_outer_frame_border(&display_math, CATPPUCCIN_MOCHA.doc_bg);

        // Cache hit returns identical Arc
        let display_math_2 = r
            .rasterize_math(
                r"L(\theta) = \sum_{i=1}^{n} \int_0^1 w_i \cdot \nabla f_i(\theta)\,dt + \lambda \|\theta\|_2^2",
                true,
                &CATPPUCCIN_MOCHA,
            )
            .expect("cached display math");
        assert!(Arc::ptr_eq(&display_math, &display_math_2));
    }

    #[test]
    fn recolors_mermaid_and_math_dynamically_for_light_dark_and_custom_themes() {
        use crate::theme::{CATPPUCCIN_LATTE, GRUVBOX_DARK_MEDIUM};

        fn has_near_color(img: &RasterImage, target: Rgb, tol: u8) -> bool {
            img.rgba.chunks_exact(4).any(|px| {
                px[0].abs_diff(target.r) <= tol
                    && px[1].abs_diff(target.g) <= tol
                    && px[2].abs_diff(target.b) <= tol
            })
        }

        let mut custom = GRUVBOX_DARK_MEDIUM.clone();
        custom.slug = std::borrow::Cow::Owned("custom.toml".into());
        custom.doc_bg = Rgb::new(0x10, 0x18, 0x20);
        custom.node_bg = Rgb::new(0x1D, 0x2B, 0x38);
        custom.math_fg = Rgb::new(0xFF, 0xA6, 0x57);

        let mut r = Rasterizer::new();
        let src = "flowchart LR\n  A[Start] --> B[End]";
        let latex = r"L(\theta) = \sum_{i=1}^{n} w_i";

        for palette in [&CATPPUCCIN_LATTE, &GRUVBOX_DARK_MEDIUM, &custom] {
            let diag = r.rasterize_mermaid(src, 560.0, palette).unwrap();
            assert_no_outer_frame_border(&diag, palette.doc_bg);
            assert!(
                has_near_color(&diag, palette.doc_bg, 2),
                "{} diagram missing doc_bg",
                palette.slug
            );
            assert!(
                has_near_color(&diag, palette.node_bg, 3),
                "{} diagram missing node_bg {:?}",
                palette.slug,
                palette.node_bg
            );

            let math = r.rasterize_math(latex, true, palette).unwrap();
            assert_no_outer_frame_border(&math, palette.doc_bg);
            assert!(
                has_near_color(&math, palette.doc_bg, 2),
                "{} math missing doc_bg",
                palette.slug
            );
            assert!(
                has_near_color(&math, palette.math_fg, 4),
                "{} math missing math_fg {:?}",
                palette.slug,
                palette.math_fg
            );
        }

        // Changing custom palette RGB colors must bypass cache even with identical slug.
        let mut custom_v2 = custom.clone();
        custom_v2.doc_bg = Rgb::new(0xF6, 0xF2, 0xE8);
        custom_v2.dark = false;
        custom_v2.math_fg = Rgb::new(0x7A, 0x20, 0x48);
        let math_v1 = r.rasterize_math(latex, true, &custom).unwrap();
        let math_v2 = r.rasterize_math(latex, true, &custom_v2).unwrap();
        assert!(!Arc::ptr_eq(&math_v1, &math_v2));
        assert!(has_near_color(&math_v2, custom_v2.doc_bg, 2));
        assert!(has_near_color(&math_v2, custom_v2.math_fg, 4));
    }
}
