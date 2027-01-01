// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! `hortus-diagram::Scene` layout dispatch, neutral palette remapping, and vector painting.

use crate::graphics::fonts::FontAtlas;
use crate::graphics::{MAX_PIXMAP_DIM, RASTER_SCALE, fill_path, rect_path, stroke_path};
use crate::theme::{Palette, Rgb};
use hortus_diagram::{
    Color as DColor, Diagram, EdgeLine, LayoutOptions, Marker, Point as DPoint, Primitive, Rect,
    Scene as DiagramScene, Shape, SystemFonts, Theme as DTheme, layout, layout_architecture,
    layout_block, layout_c4, layout_class, layout_er, layout_gantt, layout_git_graph, layout_graph,
    layout_journey, layout_kanban, layout_packet, layout_pie, layout_quadrant, layout_radar,
    layout_requirement, layout_sankey, layout_sequence, layout_state, layout_timeline,
    layout_treemap, layout_xy_chart,
};
use std::collections::HashSet;
use tiny_skia::{Path, PathBuilder, Pixmap, Transform};

pub(crate) fn layout_diagram(
    diagram: Diagram,
    width: f64,
    palette: &Palette,
    fonts: &mut SystemFonts,
) -> Result<DiagramScene, String> {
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
    (match diagram {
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
    .map_err(|e| e.to_string())
}

pub(crate) fn rasterize_scene_pixmap(
    fonts: &mut FontAtlas,
    scene: &DiagramScene,
    palette: &Palette,
) -> Result<Pixmap, String> {
    if palette.ansi {
        return Err("ANSI theme uses plain-text rendering".to_owned());
    }
    let logical_w = scene.width.max(16.0) as f32;
    let logical_h = scene.height.max(16.0) as f32;
    let px_w = ((logical_w * RASTER_SCALE).ceil() as u32).clamp(1, MAX_PIXMAP_DIM);
    let px_h = ((logical_h * RASTER_SCALE).ceil() as u32).clamp(1, MAX_PIXMAP_DIM);
    let scale = (px_w as f32 / logical_w).min(px_h as f32 / logical_h);

    let mut pixmap =
        Pixmap::new(px_w, px_h).ok_or_else(|| "failed to allocate diagram pixmap".to_owned())?;
    pixmap.fill(if palette.ansi {
        tiny_skia::Color::TRANSPARENT
    } else {
        palette.doc_bg.to_skia()
    });
    let transform = Transform::from_scale(scale, scale);

    for primitive in &scene.primitives {
        match primitive {
            Primitive::RoundedRect {
                rect,
                radius,
                color,
            } if !is_full_canvas_rect(rect, scene.width, scene.height) => {
                let mapped = remap_fill(*color, palette);
                if let Some(path) = rounded_rect_path(rect, *radius as f32) {
                    fill_path(&mut pixmap, &path, mapped, transform);
                }
            }
            Primitive::LabelBackground { rect, color, .. } => {
                let mapped = if is_neutral(*color) && color.a > 0.001 {
                    if palette.ansi {
                        tiny_skia::Color::TRANSPARENT
                    } else {
                        palette.doc_bg.to_skia_alpha(color.a as f32)
                    }
                } else {
                    remap_fill(*color, palette)
                };
                if let Some(path) = rounded_rect_path(rect, 4.0) {
                    fill_path(&mut pixmap, &path, mapped, transform);
                }
            }
            Primitive::Line {
                from,
                to,
                width,
                color,
            } => {
                if let Some(path) = polygon_path(&[*from, *to], false) {
                    stroke_path(
                        &mut pixmap,
                        &path,
                        remap_stroke(*color, palette),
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
                let mapped_fill = remap_fill(*fill, palette);
                let mapped_stroke = remap_stroke(*stroke, palette);
                let sw = (*stroke_width as f32).max(0.75);
                if outline.len() == 2 {
                    if let Some(path) = polygon_path(outline, false) {
                        stroke_path(&mut pixmap, &path, mapped_stroke, sw, false, transform);
                    }
                } else {
                    let path = if outline.is_empty()
                        && matches!(shape, Shape::Rectangle | Shape::Rounded | Shape::Stadium)
                    {
                        let r = if matches!(shape, Shape::Stadium) {
                            rect.width.min(rect.height) as f32 / 2.0
                        } else {
                            (rect.height as f32 / 2.0).min(10.0)
                        };
                        rounded_rect_path(rect, r)
                    } else {
                        polygon_path(outline, true)
                    };
                    if let Some(path) = path {
                        if fill.a > 0.001 {
                            fill_path(&mut pixmap, &path, mapped_fill, transform);
                        }
                        if stroke.a > 0.001 && *stroke_width > 0.0 {
                            stroke_path(&mut pixmap, &path, mapped_stroke, sw, false, transform);
                        }
                    }
                }
                if stroke.a > 0.001 && *stroke_width > 0.0 {
                    for detail in details {
                        if let Some(path) = polygon_path(detail, false) {
                            stroke_path(&mut pixmap, &path, mapped_stroke, sw, false, transform);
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
            } if points.len() >= 2 => {
                let mapped = remap_stroke(*color, palette);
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
            _ => {}
        }
    }

    for primitive in &scene.primitives {
        if let Primitive::Text(span) = primitive
            && !span.text.is_empty()
            && span.width > 0.0
        {
            let mono = span.font_family.to_ascii_lowercase().contains("mono")
                || span.font_family.eq_ignore_ascii_case("menlo");
            let text_color = remap_text(span.color, palette);
            for path in fonts.shape_text_paths(
                &span.text,
                span.baseline.x as f32,
                span.baseline.y as f32,
                span.font_size as f32,
                span.font_weight,
                mono,
            ) {
                fill_path(&mut pixmap, &path, text_color, transform);
            }
        }
    }
    Ok(pixmap)
}

fn is_full_canvas_rect(rect: &Rect, scene_w: f64, scene_h: f64) -> bool {
    rect.x <= 2.0 && rect.y <= 2.0 && rect.width >= scene_w - 4.0 && rect.height >= scene_h - 4.0
}

fn is_neutral(c: DColor) -> bool {
    c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b) < 0.08
}

fn remap_neutral(c: DColor, pick: impl FnOnce(f64) -> Rgb) -> tiny_skia::Color {
    if c.a <= 0.001 {
        return tiny_skia::Color::TRANSPARENT;
    }
    if is_neutral(c) {
        return pick(c.relative_luminance()).to_skia_alpha(c.a as f32);
    }
    tiny_skia::Color::from_rgba(
        c.r.clamp(0.0, 1.0) as f32,
        c.g.clamp(0.0, 1.0) as f32,
        c.b.clamp(0.0, 1.0) as f32,
        c.a.clamp(0.0, 1.0) as f32,
    )
    .unwrap_or(tiny_skia::Color::WHITE)
}

fn remap_fill(c: DColor, p: &Palette) -> tiny_skia::Color {
    remap_neutral(c, |lum| {
        if p.dark {
            if lum < 0.009 {
                p.doc_bg
            } else if lum < 0.0125 {
                p.container_bg
            } else if lum < 0.016 {
                p.node_bg
            } else {
                p.node_header_bg
            }
        } else if lum > 0.93 {
            p.node_bg
        } else if lum > 0.84 {
            p.container_bg
        } else {
            p.node_header_bg
        }
    })
}

fn remap_stroke(c: DColor, p: &Palette) -> tiny_skia::Color {
    remap_neutral(c, |lum| {
        if p.dark {
            if lum < 0.053 {
                p.container_stroke
            } else if lum < 0.12 {
                p.node_stroke
            } else {
                p.edge_fg
            }
        } else if lum < 0.35 {
            p.edge_fg
        } else if lum < 0.54 {
            p.node_stroke
        } else {
            p.container_stroke
        }
    })
}

fn remap_text(c: DColor, p: &Palette) -> tiny_skia::Color {
    remap_neutral(c, |lum| {
        if p.dark {
            if lum > 0.66 {
                p.ink_primary
            } else if lum > 0.39 {
                p.ink_secondary
            } else {
                p.ink_muted
            }
        } else if lum < 0.022 {
            p.ink_primary
        } else if lum < 0.09 {
            p.ink_secondary
        } else {
            p.ink_muted
        }
    })
}

fn rounded_rect_path(rect: &Rect, radius: f32) -> Option<Path> {
    let (x, y, w, h) = (
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
    );
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.clamp(0.0, (w / 2.0).min(h / 2.0));
    if r < 0.1 {
        return rect_path(x, y, w, h);
    }
    let c = r * 0.552_284_8;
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
    for triple in points.windows(3) {
        let (a, b, c) = (triple[0], triple[1], triple[2]);
        let in_len = (b.x - a.x).hypot(b.y - a.y) as f32;
        let out_len = (c.x - b.x).hypot(c.y - b.y) as f32;
        let r = corner_radius.min(in_len / 2.0).min(out_len / 2.0);
        if r > 0.05 && in_len > 0.01 && out_len > 0.01 {
            pb.line_to(
                b.x as f32 + (a.x - b.x) as f32 * r / in_len,
                b.y as f32 + (a.y - b.y) as f32 * r / in_len,
            );
            pb.quad_to(
                b.x as f32,
                b.y as f32,
                b.x as f32 + (c.x - b.x) as f32 * r / out_len,
                b.y as f32 + (c.y - b.y) as f32 * r / out_len,
            );
        } else {
            pb.line_to(b.x as f32, b.y as f32);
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
    let (dx, dy) = (tip.x - prev.x, tip.y - prev.y);
    let len = dx.hypot(dy);
    if len <= 0.001 {
        return;
    }
    let (ux, uy) = ((dx / len) as f32, (dy / len) as f32);
    let (tx, ty) = (tip.x as f32, tip.y as f32);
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
            let (cx, cy) = (tx - ux * 5.0, ty - uy * 5.0);
            for s in [-1.0_f32, 1.0] {
                let mut pb = PathBuilder::new();
                pb.move_to(cx - ux * 3.0 - uy * 3.0 * s, cy - uy * 3.0 + ux * 3.0 * s);
                pb.line_to(cx + ux * 3.0 + uy * 3.0 * s, cy + uy * 3.0 - ux * 3.0 * s);
                if let Some(path) = pb.finish() {
                    stroke_path(pixmap, &path, color, 1.5, false, transform);
                }
            }
        }
    }
}
