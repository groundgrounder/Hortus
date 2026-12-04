//! Mermaid `pie` 现代环形图布局引擎（共享 `DiagramTheme` 极简技术文档风格）。

use crate::pie::PieDiagram;
use crate::text::{Style, plain_wrap, translate};
use crate::theme::DiagramTheme;
use crate::{
    Color, FontMetrics, HitRegion, LayoutError, LayoutOptions, Metrics, Point, Primitive, Rect,
    Scene, Shape, TextSpan,
};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::time::Instant;

const SIDE: f64 = 24.0;
const TITLE_SIZE: f64 = 16.5;
const TITLE_LINE_H: f64 = 22.0;
const LEGEND_LABEL_SIZE: f64 = 13.6;
const LEGEND_VALUE_SIZE: f64 = 12.8;
const LEGEND_LINE_H: f64 = 18.5;
const SLICE_PCT_SIZE: f64 = 12.2;
const WIDE_BREAKPOINT: f64 = 580.0;

pub fn layout_pie(
    diagram: &PieDiagram,
    options: &LayoutOptions,
    fonts: &mut dyn FontMetrics,
) -> Result<Scene, LayoutError> {
    let started = Instant::now();
    if !options.width.is_finite() || options.width < 120.0 {
        return Err(LayoutError(
            "Width must be a finite value of at least 120px".into(),
        ));
    }
    if diagram.slices.is_empty() {
        return Err(LayoutError("Pie diagram has no slices".into()));
    }
    let total: f64 = diagram.slices.iter().map(|s| s.value).sum();
    if !total.is_finite() || total <= 0.0 {
        return Err(LayoutError("Pie diagram total must be positive".into()));
    }

    let theme = DiagramTheme::new(options.theme);
    let width = options.width;
    let inner_w = (width - 2.0 * SIDE).max(72.0);
    let mut primitives = Vec::new();
    let mut hit_regions = Vec::new();
    let mut min_font_px = f64::INFINITY;

    // 1. 标题排版
    let mut cursor_y = SIDE;
    if let Some(title) = &diagram.title {
        let layout = plain_wrap(
            &[(
                title.as_str(),
                Style {
                    size: TITLE_SIZE,
                    weight: 600,
                    color: theme.text,
                },
            )],
            inner_w,
            TITLE_LINE_H,
            fonts,
        );
        let title_h = layout.height;
        push_centered_text(&mut primitives, layout.primitives, SIDE, cursor_y, inner_w);
        min_font_px = min_font_px.min(TITLE_SIZE);
        cursor_y += title_h + 18.0;
    }

    // 2. 颜色与图例值文本准备
    let slice_colors: Vec<Color> = (0..diagram.slices.len())
        .map(|i| theme.chart_series_color(i))
        .collect();
    let value_strings: Vec<String> = diagram
        .slices
        .iter()
        .map(|slice| {
            let pct = (slice.value / total) * 100.0;
            if diagram.show_data {
                format!("{} · {}", format_number(slice.value), format_percent(pct))
            } else {
                format_percent(pct)
            }
        })
        .collect();
    let max_val_w = value_strings
        .iter()
        .map(|s| fonts.measure(s, LEGEND_VALUE_SIZE, 500).width)
        .fold(0.0_f64, f64::max);

    let wide = width >= WIDE_BREAKPOINT;
    let body_top = cursor_y;

    let (cx, cy, outer_r, inner_r, legend_x, legend_w, legend_top, body_h) = if wide {
        let gap = 30.0;
        let outer_r = ((inner_w * 0.40) / 2.0).clamp(72.0, 114.0);
        let inner_r = outer_r * 0.50;
        let donut_d = outer_r * 2.0;
        let legend_w = (inner_w - donut_d - gap).max(160.0);
        let legend_rows_h =
            measure_legend_height(diagram, &value_strings, max_val_w, legend_w, theme, fonts);
        let total_content_w = donut_d + gap + legend_w;
        let left_x = SIDE + ((inner_w - total_content_w) / 2.0).max(0.0);
        let body_h = donut_d.max(legend_rows_h) + 12.0;
        let cx = left_x + outer_r;
        let cy = body_top + body_h / 2.0;
        let legend_x = left_x + donut_d + gap;
        let legend_top = body_top + (body_h - legend_rows_h) / 2.0;
        (
            cx, cy, outer_r, inner_r, legend_x, legend_w, legend_top, body_h,
        )
    } else {
        let outer_r = ((inner_w * 0.56) / 2.0).clamp(58.0, 96.0);
        let inner_r = outer_r * 0.50;
        let donut_d = outer_r * 2.0;
        let cx = width / 2.0;
        let cy = body_top + outer_r + 4.0;
        let legend_w = inner_w;
        let legend_x = SIDE;
        let legend_top = body_top + donut_d + 24.0;
        let legend_rows_h =
            measure_legend_height(diagram, &value_strings, max_val_w, legend_w, theme, fonts);
        let body_h = donut_d + 24.0 + legend_rows_h + 6.0;
        (
            cx, cy, outer_r, inner_r, legend_x, legend_w, legend_top, body_h,
        )
    };

    let height = body_top + body_h + SIDE;
    theme.push_canvas(&mut primitives, width, height);
    // 将已生成的标题移到画布底板之后
    let canvas_len = 2.min(primitives.len());
    if primitives.len() > canvas_len {
        let canvas = primitives.split_off(primitives.len() - canvas_len);
        primitives.splice(0..0, canvas);
    }

    // 3. 绘制现代环形图（≤ 2°/步 高精度平滑弧线，2 px 画布色分割缝，精确包络 rect）
    let positive_slices: Vec<usize> = diagram
        .slices
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (s.value > 0.0).then_some(i))
        .collect();

    let mut angle = -FRAC_PI_2;
    let mut slice_labels: Vec<(Point, String, Color)> = Vec::new();
    let mid_r = (outer_r + inner_r) / 2.0;
    let ring_thickness = outer_r - inner_r;

    if positive_slices.len() == 1 {
        let idx = positive_slices[0];
        let color = slice_colors[idx];
        let outer_outline = circle_outline(cx, cy, outer_r, 180);
        primitives.push(Primitive::GraphShape {
            rect: bounding_rect(&outer_outline),
            shape: Shape::Circle,
            outline: outer_outline,
            details: Vec::new(),
            fill: color,
            stroke: Color::TRANSPARENT,
            stroke_width: 0.0,
        });
        let inner_outline = circle_outline(cx, cy, inner_r, 120);
        primitives.push(Primitive::GraphShape {
            rect: bounding_rect(&inner_outline),
            shape: Shape::Circle,
            outline: inner_outline,
            details: Vec::new(),
            fill: theme.canvas_bg,
            stroke: Color::TRANSPARENT,
            stroke_width: 0.0,
        });
        slice_labels.push((
            Point {
                x: cx,
                y: cy - mid_r,
            },
            "100%".into(),
            theme.contrast_text(color),
        ));
    } else {
        for (idx, slice) in diagram.slices.iter().enumerate() {
            if slice.value <= 0.0 {
                continue;
            }
            let frac = slice.value / total;
            let sweep = frac * TAU;
            let start_a = angle;
            let end_a = angle + sweep;
            angle = end_a;

            let color = slice_colors[idx];
            let outline = annular_sector_outline(cx, cy, outer_r, inner_r, start_a, end_a);
            primitives.push(Primitive::GraphShape {
                rect: bounding_rect(&outline),
                // 使用非标准形状确保跨 FFI 完整保留自定义扇区轮廓，且绝不误用 Shape::Container。
                shape: Shape::Subroutine,
                outline,
                details: Vec::new(),
                fill: color,
                stroke: theme.canvas_bg,
                stroke_width: 2.0,
            });

            // 仅在扇区角度与弦宽充裕时标注百分比，小扇区保持干净留白。
            let pct_text = format!("{}%", (frac * 100.0).round() as i64);
            let m = fonts.measure(&pct_text, SLICE_PCT_SIZE, 600);
            let chord_w = 2.0 * mid_r * (sweep * 0.5).min(FRAC_PI_2).sin();
            if sweep >= 26.0_f64.to_radians()
                && chord_w >= m.width + 12.0
                && ring_thickness >= SLICE_PCT_SIZE + 12.0
            {
                let mid_a = (start_a + end_a) * 0.5;
                slice_labels.push((
                    Point {
                        x: cx + mid_r * mid_a.cos(),
                        y: cy + mid_r * mid_a.sin(),
                    },
                    pct_text,
                    theme.contrast_text(color),
                ));
            }
        }
    }

    // 环形中心统计（仅 showData 时优雅展示总计数值）
    if diagram.show_data && inner_r >= 34.0 {
        let total_str = format_number(total);
        let total_size = 15.0;
        let m_tot = fonts.measure(&total_str, total_size, 650);
        if m_tot.width <= inner_r * 1.65 {
            push_single_line_centered(
                &mut primitives,
                &total_str,
                cx,
                cy + (m_tot.ascent - m_tot.descent) / 2.0,
                total_size,
                650,
                theme.text,
                fonts,
            );
            min_font_px = min_font_px.min(total_size);
        }
    }

    // 绘制扇区百分比文字
    for (center, text, color) in slice_labels {
        let m = fonts.measure(&text, SLICE_PCT_SIZE, 600);
        push_single_line_centered(
            &mut primitives,
            &text,
            center.x,
            center.y + (m.ascent - m.descent) / 2.0,
            SLICE_PCT_SIZE,
            600,
            color,
            fonts,
        );
        min_font_px = min_font_px.min(SLICE_PCT_SIZE);
    }

    // 4. 绘制结构化图例并记录每项 HitRegion
    let swatch_size = 11.0;
    let swatch_gap = 10.0;
    let value_gap = 12.0;
    let row_pad_x = 10.0;
    let row_pad_y = 6.0;
    let row_gap = 6.0;
    let label_avail =
        (legend_w - row_pad_x * 2.0 - swatch_size - swatch_gap - max_val_w - value_gap).max(56.0);

    let mut row_y = legend_top;
    for (idx, slice) in diagram.slices.iter().enumerate() {
        let label_layout = plain_wrap(
            &[(
                slice.label.as_str(),
                Style {
                    size: LEGEND_LABEL_SIZE,
                    weight: 500,
                    color: theme.text,
                },
            )],
            label_avail,
            LEGEND_LINE_H,
            fonts,
        );
        let row_h = label_layout.height.max(LEGEND_LINE_H) + row_pad_y * 2.0;
        let row_rect = Rect {
            x: legend_x,
            y: row_y,
            width: legend_w,
            height: row_h,
        };

        // 细微行分隔线（除首行外）保持现代列表秩序
        if idx > 0 {
            primitives.push(Primitive::Line {
                from: Point {
                    x: legend_x + row_pad_x,
                    y: row_y - row_gap / 2.0,
                },
                to: Point {
                    x: legend_x + legend_w - row_pad_x,
                    y: row_y - row_gap / 2.0,
                },
                width: 0.75,
                color: theme.divider.with_alpha(0.55),
            });
        }

        // 圆角色块
        let swatch_y = row_y + row_pad_y + (LEGEND_LINE_H - swatch_size) / 2.0;
        primitives.push(Primitive::RoundedRect {
            rect: Rect {
                x: legend_x + row_pad_x,
                y: swatch_y,
                width: swatch_size,
                height: swatch_size,
            },
            radius: 3.5,
            color: slice_colors[idx],
        });

        // 图例标签
        let mut label_prims = label_layout.primitives;
        translate(
            &mut label_prims,
            legend_x + row_pad_x + swatch_size + swatch_gap,
            row_y + row_pad_y,
        );
        primitives.extend(label_prims);
        min_font_px = min_font_px.min(LEGEND_LABEL_SIZE);

        // 右对齐数值与百分比
        let val_str = &value_strings[idx];
        let val_m = fonts.measure(val_str, LEGEND_VALUE_SIZE, 500);
        let val_x = (legend_x + legend_w - row_pad_x - val_m.width).max(legend_x + row_pad_x);
        let val_baseline_y =
            row_y + row_pad_y + (LEGEND_LINE_H + val_m.ascent - val_m.descent) / 2.0;
        push_runs(
            &mut primitives,
            val_m.runs,
            val_x,
            val_baseline_y,
            LEGEND_VALUE_SIZE,
            500,
            theme.text_secondary,
        );
        min_font_px = min_font_px.min(LEGEND_VALUE_SIZE);

        hit_regions.push(HitRegion {
            label: slice.label.clone(),
            prefix: None,
            node_id: format!("slice-{idx}"),
            rect: row_rect,
            can_collapse: false,
            collapsed: false,
            source_range: slice.source_range.clone(),
            link_target: None,
            link_heading: None,
        });

        row_y += row_h + row_gap;
    }

    let horizontal_overflow = primitives_overflow_x(&primitives, width);
    let node_overlaps = count_overlaps(&hit_regions);

    Ok(Scene {
        width,
        height,
        primitives,
        hit_regions,
        metrics: Metrics {
            columns: if wide { 2 } else { 1 },
            diagram_height: height,
            min_font_px: if min_font_px.is_finite() {
                min_font_px
            } else {
                LEGEND_LABEL_SIZE
            },
            horizontal_overflow,
            node_overlaps,
            fonts: fonts.used_fonts(),
            layout_ms: started.elapsed().as_secs_f64() * 1000.0,
            root_hue: None,
            branch_hues: Vec::new(),
            diagram_kind: "pie".into(),
        },
    })
}

fn measure_legend_height(
    diagram: &PieDiagram,
    _value_strings: &[String],
    max_val_w: f64,
    legend_w: f64,
    theme: DiagramTheme,
    fonts: &mut dyn FontMetrics,
) -> f64 {
    let label_avail = (legend_w - 20.0 - 11.0 - 10.0 - max_val_w - 12.0).max(56.0);
    let mut h = 0.0;
    for (idx, slice) in diagram.slices.iter().enumerate() {
        let layout = plain_wrap(
            &[(
                slice.label.as_str(),
                Style {
                    size: LEGEND_LABEL_SIZE,
                    weight: 500,
                    color: theme.text,
                },
            )],
            label_avail,
            LEGEND_LINE_H,
            fonts,
        );
        if idx > 0 {
            h += 6.0;
        }
        h += layout.height.max(LEGEND_LINE_H) + 12.0;
    }
    h
}

/// 生成环形扇区闭合多边形（外弧正向 + 内弧反向，步长 ≤ 2° 确保圆弧顺滑）。
fn annular_sector_outline(
    cx: f64,
    cy: f64,
    outer_r: f64,
    inner_r: f64,
    start_angle: f64,
    end_angle: f64,
) -> Vec<Point> {
    let sweep = (end_angle - start_angle).abs();
    let max_step = 2.0_f64.to_radians();
    let steps = ((sweep / max_step).ceil() as usize).max(4);
    let mut pts = Vec::with_capacity((steps + 1) * 2);
    for i in 0..=steps {
        let a = start_angle + (end_angle - start_angle) * (i as f64 / steps as f64);
        pts.push(Point {
            x: cx + outer_r * a.cos(),
            y: cy + outer_r * a.sin(),
        });
    }
    for i in (0..=steps).rev() {
        let a = start_angle + (end_angle - start_angle) * (i as f64 / steps as f64);
        pts.push(Point {
            x: cx + inner_r * a.cos(),
            y: cy + inner_r * a.sin(),
        });
    }
    pts
}

pub(crate) fn circle_outline(cx: f64, cy: f64, r: f64, steps: usize) -> Vec<Point> {
    let steps = steps.max(16);
    (0..steps)
        .map(|i| {
            let a = TAU * (i as f64 / steps as f64);
            Point {
                x: cx + r * a.cos(),
                y: cy + r * a.sin(),
            }
        })
        .collect()
}

pub(crate) fn bounding_rect(points: &[Point]) -> Rect {
    let Some(first) = points.first() else {
        return Rect::default();
    };
    let mut min_x = first.x;
    let mut max_x = first.x;
    let mut min_y = first.y;
    let mut max_y = first.y;
    for p in points.iter().skip(1) {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    Rect {
        x: min_x,
        y: min_y,
        width: (max_x - min_x).max(0.0),
        height: (max_y - min_y).max(0.0),
    }
}

fn push_centered_text(
    target: &mut Vec<Primitive>,
    primitives: Vec<Primitive>,
    box_x: f64,
    box_y: f64,
    box_w: f64,
) {
    // 按 baseline.y 分组并逐行居中
    let mut lines: Vec<(f64, Vec<TextSpan>)> = Vec::new();
    for p in primitives {
        if let Primitive::Text(span) = p {
            if let Some((_, group)) = lines
                .iter_mut()
                .find(|(y, _)| (*y - span.baseline.y).abs() < 0.01)
            {
                group.push(span);
            } else {
                lines.push((span.baseline.y, vec![span]));
            }
        }
    }
    for (_, group) in lines {
        let min_x = group
            .iter()
            .map(|s| s.baseline.x)
            .fold(f64::INFINITY, f64::min);
        let max_x = group
            .iter()
            .map(|s| s.baseline.x + s.width)
            .fold(f64::NEG_INFINITY, f64::max);
        let line_w = (max_x - min_x).max(0.0);
        let dx = box_x + ((box_w - line_w) / 2.0).max(0.0) - min_x;
        for mut span in group {
            span.baseline.x += dx;
            span.baseline.y += box_y;
            target.push(Primitive::Text(span));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_single_line_centered(
    primitives: &mut Vec<Primitive>,
    text: &str,
    center_x: f64,
    baseline_y: f64,
    size: f64,
    weight: u16,
    color: Color,
    fonts: &mut dyn FontMetrics,
) {
    let m = fonts.measure(text, size, weight);
    let start_x = center_x - m.width / 2.0;
    push_runs(primitives, m.runs, start_x, baseline_y, size, weight, color);
}

fn push_runs(
    primitives: &mut Vec<Primitive>,
    runs: Vec<crate::MeasuredRun>,
    mut x: f64,
    baseline_y: f64,
    size: f64,
    weight: u16,
    color: Color,
) {
    for run in runs {
        primitives.push(Primitive::Text(TextSpan {
            text: run.text,
            baseline: Point { x, y: baseline_y },
            width: run.width,
            font_size: size,
            font_weight: weight,
            font_family: run.font_family,
            color,
        }));
        x += run.width;
    }
}

fn format_number(value: f64) -> String {
    if (value - value.round()).abs() < 1e-6 {
        format!("{}", value.round() as i64)
    } else {
        let s = format!("{value:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn format_percent(pct: f64) -> String {
    if (pct - pct.round()).abs() < 0.05 {
        format!("{}%", pct.round() as i64)
    } else {
        format!("{pct:.1}%")
    }
}

pub(crate) fn primitives_overflow_x(primitives: &[Primitive], width: f64) -> bool {
    let eps = 0.5;
    primitives.iter().any(|p| match p {
        Primitive::RoundedRect { rect, .. } | Primitive::LabelBackground { rect, .. } => {
            rect.x < -eps || rect.x + rect.width > width + eps
        }
        Primitive::Line { from, to, .. } => {
            from.x < -eps || from.x > width + eps || to.x < -eps || to.x > width + eps
        }
        Primitive::GraphPath { points, .. } => {
            points.iter().any(|pt| pt.x < -eps || pt.x > width + eps)
        }
        Primitive::GraphShape { rect, outline, .. } => {
            rect.x < -eps
                || rect.x + rect.width > width + eps
                || outline.iter().any(|pt| pt.x < -eps || pt.x > width + eps)
        }
        Primitive::Text(span) => {
            span.baseline.x < -eps || span.baseline.x + span.width > width + eps
        }
    })
}

pub(crate) fn count_overlaps(hits: &[HitRegion]) -> usize {
    let mut overlaps = 0;
    for i in 0..hits.len() {
        for j in (i + 1)..hits.len() {
            if hits[i].rect.intersects(hits[j].rect) {
                overlaps += 1;
            }
        }
    }
    overlaps
}
