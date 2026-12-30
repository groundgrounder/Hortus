// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! `hortus-math::Scene` pure-Rust outline and rule rasterization.

use crate::graphics::fonts::FontAtlas;
use crate::graphics::{
    MAX_PIXMAP_DIM, RASTER_SCALE, RasterImage, fill_path, pixmap_to_raster_image, rect_path,
    stroke_path,
};
use crate::theme::Palette;
use hortus_math::{Command as MCommand, Item as MItem};
use tiny_skia::{PathBuilder, Pixmap, Transform};

pub(crate) fn rasterize_scene(
    fonts: &mut FontAtlas,
    scene: &hortus_math::Scene,
    body_size: f64,
    palette: &Palette,
) -> Result<RasterImage, String> {
    pixmap_to_raster_image(rasterize_scene_pixmap(fonts, scene, body_size, palette)?)
}

pub(crate) fn rasterize_scene_pixmap(
    fonts: &mut FontAtlas,
    scene: &hortus_math::Scene,
    body_size: f64,
    palette: &Palette,
) -> Result<Pixmap, String> {
    let em = (body_size * hortus_math::TYPOGRAPHY_SCALE) as f32;
    let (pad_x, pad_y) = (8.0_f32, 6.0_f32);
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
                if let Some(path) = fonts.math_glyph_path(
                    font,
                    *codepoint,
                    *fallback,
                    *x as f32 * em,
                    *y as f32 * em,
                    (*gscale as f32 * em).max(1.0),
                ) {
                    fill_path(&mut pixmap, &path, math_color(color, default_fg), transform);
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
                if let Some(path) = rect_path(
                    *x as f32 * em,
                    *y as f32 * em,
                    (*width as f32 * em).max(0.5),
                    (*height as f32 * em).max(0.5),
                ) {
                    fill_path(&mut pixmap, &path, math_color(color, default_fg), transform);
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
                let (ox, oy) = (*x as f32 * em, *y as f32 * em);
                let mut pb = PathBuilder::new();
                for cmd in commands {
                    match cmd {
                        MCommand::MoveTo { x, y } => {
                            pb.move_to(ox + *x as f32 * em, oy + *y as f32 * em)
                        }
                        MCommand::LineTo { x, y } => {
                            pb.line_to(ox + *x as f32 * em, oy + *y as f32 * em)
                        }
                        MCommand::QuadTo { x1, y1, x, y } => pb.quad_to(
                            ox + *x1 as f32 * em,
                            oy + *y1 as f32 * em,
                            ox + *x as f32 * em,
                            oy + *y as f32 * em,
                        ),
                        MCommand::CubicTo {
                            x1,
                            y1,
                            x2,
                            y2,
                            x,
                            y,
                        } => pb.cubic_to(
                            ox + *x1 as f32 * em,
                            oy + *y1 as f32 * em,
                            ox + *x2 as f32 * em,
                            oy + *y2 as f32 * em,
                            ox + *x as f32 * em,
                            oy + *y as f32 * em,
                        ),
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
    Ok(pixmap)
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
