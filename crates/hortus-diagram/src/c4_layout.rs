//! Mermaid `C4Context` / `C4Container` / `C4Component` / `C4Dynamic` / `C4Deployment`
//! 响应式布局引擎。

use crate::c4::{C4Boundary, C4Diagram, C4Element, C4ElementKind, C4RelDirection};
use crate::chart_layout::{
    VectorIcon, balanced_rows, bounding_rect, count_overlaps, fit_text, make_hit_region,
    primitives_overflow_x, push_centered_multiline, push_centered_runs, push_clamped_edge_label,
    push_runs, push_vector_icon, record_text_boxes, unique_hit_id, wrap_multiline,
};
use crate::shape::outline as shape_outline;
use crate::text::{Style, TextLayout, translate};
use crate::theme::{
    Accent, CARD_STROKE_WIDTH, CONTAINER_STROKE_WIDTH, DiagramTheme, EDGE_CORNER_RADIUS, EDGE_WIDTH,
};
use crate::{
    EdgeLine, FontMetrics, HitRegion, LayoutError, LayoutOptions, Marker, Metrics, Point,
    Primitive, Rect, Scene, Shape,
};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

const SIDE: f64 = 24.0;
const TITLE_SIZE: f64 = 16.5;
const TITLE_LINE_H: f64 = 22.0;
const BOUNDARY_TITLE_SIZE: f64 = 12.6;
const BOUNDARY_HEADER_H: f64 = 32.0;
const NAME_SIZE: f64 = 13.4;
const NAME_LINE_H: f64 = 18.0;
const STEREO_SIZE: f64 = 10.2;
const TECH_SIZE: f64 = 10.2;
const TECH_H: f64 = 19.0;
const DESCR_SIZE: f64 = 11.4;
const DESCR_LINE_H: f64 = 16.0;

#[derive(Clone)]
enum C4Unit {
    Boundary(usize),
    Element(usize),
}

struct MeasuredC4Card {
    header_h: f64,
    name_layout: TextLayout,
    tech_pill_w: Option<f64>,
    descr_layout: Option<TextLayout>,
    total_h: f64,
}

struct MeasuredC4Boundary {
    rows: Vec<MeasuredC4Row>,
    col_gap: f64,
    row_gap: f64,
    pad: f64,
}

struct MeasuredC4Unit {
    unit: C4Unit,
    height: f64,
    card: Option<MeasuredC4Card>,
    boundary: Option<MeasuredC4Boundary>,
}

struct MeasuredC4Row {
    units: Vec<MeasuredC4Unit>,
    col_w: f64,
    height: f64,
}

pub fn layout_c4(
    diagram: &C4Diagram,
    options: &LayoutOptions,
    fonts: &mut dyn FontMetrics,
) -> Result<Scene, LayoutError> {
    let started = Instant::now();
    if !options.width.is_finite() || options.width < 120.0 {
        return Err(LayoutError(
            "Width must be a finite value of at least 120px".into(),
        ));
    }
    if diagram.elements.is_empty() {
        return Err(LayoutError("C4 diagram has no elements".into()));
    }

    let theme = DiagramTheme::new(options.theme);
    let width = options.width;
    let side = if width < 220.0 { 10.0 } else { SIDE };
    let has_rels = !diagram.relations.is_empty();
    let outer_gutter = if has_rels && width >= 360.0 {
        14.0
    } else {
        0.0
    };
    let content_x = side + outer_gutter;
    let inner_w = (width - 2.0 * content_x).max(72.0);

    // 将顶层单元划分为经典 C4 层次：
    // Band 0: Person / Person_Ext
    // Band 1: 边界与内部系统/容器/组件
    // Band 2: 外部系统/外部容器/外部组件（非 Person）
    let mut children_by_boundary: HashMap<String, Vec<C4Unit>> = HashMap::new();
    let mut band_persons: Vec<C4Unit> = Vec::new();
    let mut band_core: Vec<C4Unit> = Vec::new();
    let mut band_external: Vec<C4Unit> = Vec::new();

    for (i, b) in diagram.boundaries.iter().enumerate() {
        if let Some(parent) = &b.parent {
            children_by_boundary
                .entry(parent.clone())
                .or_default()
                .push(C4Unit::Boundary(i));
        } else {
            band_core.push(C4Unit::Boundary(i));
        }
    }
    for (i, el) in diagram.elements.iter().enumerate() {
        if let Some(b) = &el.boundary {
            children_by_boundary
                .entry(b.clone())
                .or_default()
                .push(C4Unit::Element(i));
        } else if el.kind.is_person() {
            band_persons.push(C4Unit::Element(i));
        } else if el.kind.is_external() {
            band_external.push(C4Unit::Element(i));
        } else {
            band_core.push(C4Unit::Element(i));
        }
    }

    let bands: Vec<Vec<C4Unit>> = [band_persons, band_core, band_external]
        .into_iter()
        .filter(|b| !b.is_empty())
        .collect();

    let mut primitives = Vec::new();
    let mut hit_regions = Vec::new();
    let mut placed_texts: Vec<Rect> = Vec::new();
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut alias_rects: HashMap<String, Rect> = HashMap::new();
    let mut card_obstacles: Vec<Rect> = Vec::new();
    let mut min_font_px = f64::INFINITY;
    let mut y = side;

    if let Some(title) = &diagram.title {
        let title_layout = wrap_multiline(
            title,
            Style {
                size: TITLE_SIZE,
                weight: 600,
                color: theme.text,
            },
            width - 2.0 * side,
            TITLE_LINE_H,
            fonts,
        );
        let h = title_layout.height;
        let start_idx = primitives.len();
        push_centered_multiline(
            &mut primitives,
            title_layout.primitives,
            side,
            y,
            width - 2.0 * side,
        );
        record_text_boxes(&primitives, start_idx, &mut placed_texts);
        min_font_px = min_font_px.min(TITLE_SIZE);
        y += h + 16.0;
    }

    let col_gap = if inner_w < 260.0 { 10.0 } else { 18.0 };
    let row_gap = if has_rels {
        if width < 320.0 { 36.0 } else { 52.0 }
    } else {
        18.0
    };

    let mut all_rows: Vec<MeasuredC4Row> = Vec::new();
    for band in &bands {
        let rows = measure_c4_rows(
            band,
            diagram,
            &children_by_boundary,
            inner_w,
            col_gap,
            0,
            theme,
            fonts,
            &mut min_font_px,
        );
        all_rows.extend(rows);
    }

    let max_cols = all_rows.iter().map(|r| r.units.len()).max().unwrap_or(1);

    let mut ctx = C4RenderCtx {
        diagram,
        theme,
        fonts,
        primitives: &mut primitives,
        hit_regions: &mut hit_regions,
        placed_texts: &mut placed_texts,
        used_ids: &mut used_ids,
        alias_rects: &mut alias_rects,
        card_obstacles: &mut card_obstacles,
        min_font_px: &mut min_font_px,
    };

    let total_rows = all_rows.len();
    for (row_idx, row) in all_rows.into_iter().enumerate() {
        let count = row.units.len();
        let total_w = row.col_w * count as f64 + col_gap * count.saturating_sub(1) as f64;
        let start_x = content_x + ((inner_w - total_w) / 2.0).max(0.0);
        for (i, mu) in row.units.into_iter().enumerate() {
            let ux = start_x + i as f64 * (row.col_w + col_gap);
            let rect = Rect {
                x: ux,
                y,
                width: row.col_w,
                height: row.height,
            };
            render_c4_unit(mu, rect, &mut ctx);
        }
        y += row.height;
        if row_idx + 1 < total_rows {
            y += row_gap;
        }
    }

    let height = y + side;

    render_c4_relations(
        diagram,
        &alias_rects,
        &card_obstacles,
        width,
        height,
        side,
        theme,
        fonts,
        &mut primitives,
        &mut placed_texts,
        &mut min_font_px,
    );

    theme.prepend_canvas(&mut primitives, width, height);

    let horizontal_overflow = primitives_overflow_x(&primitives, width);
    let node_overlaps = count_overlaps(&hit_regions);
    let branch_hues: Vec<f64> = Accent::ALL.iter().map(|a| a.hue()).collect();

    Ok(Scene {
        width,
        height,
        primitives,
        hit_regions,
        metrics: Metrics {
            columns: max_cols,
            diagram_height: height,
            min_font_px: if min_font_px.is_finite() {
                min_font_px
            } else {
                NAME_SIZE
            },
            horizontal_overflow,
            node_overlaps,
            fonts: fonts.used_fonts(),
            layout_ms: started.elapsed().as_secs_f64() * 1000.0,
            root_hue: Some(Accent::Blue.hue()),
            branch_hues,
            diagram_kind: "c4".into(),
        },
    })
}

#[allow(clippy::too_many_arguments)]
fn measure_c4_rows(
    units: &[C4Unit],
    diagram: &C4Diagram,
    children_by_boundary: &HashMap<String, Vec<C4Unit>>,
    avail_w: f64,
    col_gap: f64,
    depth: usize,
    theme: DiagramTheme,
    fonts: &mut dyn FontMetrics,
    min_font_px: &mut f64,
) -> Vec<MeasuredC4Row> {
    if units.is_empty() {
        return Vec::new();
    }
    let has_boundary = units.iter().any(|u| matches!(u, C4Unit::Boundary(_)));
    let min_unit_w = if has_boundary {
        if depth == 0 { 280.0 } else { 180.0 }
    } else if avail_w >= 440.0 {
        175.0
    } else if avail_w >= 260.0 {
        130.0
    } else {
        72.0
    };
    let max_cols = ((avail_w + col_gap) / (min_unit_w + col_gap))
        .floor()
        .max(1.0) as usize;
    let max_cols = if has_boundary && depth == 0 {
        max_cols.min(2)
    } else {
        max_cols.min(3)
    };
    let counts = balanced_rows(units.len(), max_cols);
    let mut rows = Vec::new();
    let mut cursor = 0;

    for count in counts {
        let raw_col_w =
            ((avail_w - col_gap * count.saturating_sub(1) as f64) / count as f64).max(48.0);
        let col_w = if !has_boundary && depth == 0 {
            raw_col_w.min(290.0)
        } else {
            raw_col_w
        };
        let mut measured = Vec::with_capacity(count);
        for unit in &units[cursor..cursor + count] {
            measured.push(measure_c4_unit(
                unit,
                diagram,
                children_by_boundary,
                col_w,
                depth,
                theme,
                fonts,
                min_font_px,
            ));
        }
        let row_h = measured.iter().map(|m| m.height).fold(0.0_f64, f64::max);
        rows.push(MeasuredC4Row {
            units: measured,
            col_w,
            height: row_h,
        });
        cursor += count;
    }
    rows
}

#[allow(clippy::too_many_arguments)]
fn measure_c4_unit(
    unit: &C4Unit,
    diagram: &C4Diagram,
    children_by_boundary: &HashMap<String, Vec<C4Unit>>,
    width: f64,
    depth: usize,
    theme: DiagramTheme,
    fonts: &mut dyn FontMetrics,
    min_font_px: &mut f64,
) -> MeasuredC4Unit {
    match unit {
        C4Unit::Boundary(idx) => {
            let b = &diagram.boundaries[*idx];
            let pad = if width < 200.0 { 10.0 } else { 14.0 };
            let inner_w = (width - pad * 2.0).max(44.0);
            let col_gap = if inner_w < 220.0 { 10.0 } else { 18.0 };
            let row_gap = if inner_w < 220.0 { 18.0 } else { 46.0 };
            let bottom_chan = if !diagram.relations.is_empty() && inner_w >= 260.0 {
                44.0
            } else {
                0.0
            };
            let children = children_by_boundary
                .get(&b.alias)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let rows = measure_c4_rows(
                children,
                diagram,
                children_by_boundary,
                inner_w,
                col_gap,
                depth + 1,
                theme,
                fonts,
                min_font_px,
            );
            let content_h: f64 = if rows.is_empty() {
                36.0
            } else {
                rows.iter().map(|r| r.height).sum::<f64>()
                    + row_gap * rows.len().saturating_sub(1) as f64
            };
            let total_h = BOUNDARY_HEADER_H + pad + content_h + bottom_chan + pad;
            MeasuredC4Unit {
                unit: unit.clone(),
                height: total_h,
                card: None,
                boundary: Some(MeasuredC4Boundary {
                    rows,
                    col_gap,
                    row_gap,
                    pad,
                }),
            }
        }
        C4Unit::Element(idx) => {
            let el = &diagram.elements[*idx];
            let card = measure_c4_card(el, width, theme, fonts, min_font_px);
            let h = card.total_h;
            MeasuredC4Unit {
                unit: unit.clone(),
                height: h,
                card: Some(card),
                boundary: None,
            }
        }
    }
}

fn measure_c4_card(
    el: &C4Element,
    card_w: f64,
    theme: DiagramTheme,
    fonts: &mut dyn FontMetrics,
    min_font_px: &mut f64,
) -> MeasuredC4Card {
    let pad_x = if card_w < 130.0 { 8.0 } else { 12.0 };
    let text_w = (card_w - pad_x * 2.0).max(24.0);
    let display_name = crate::wikilink::display(&el.label);
    let name_size = if card_w < 130.0 { 11.6 } else { NAME_SIZE };
    let name_lh = if card_w < 130.0 { 15.6 } else { NAME_LINE_H };
    let name_layout = wrap_multiline(
        &display_name,
        Style {
            size: name_size,
            weight: 600,
            color: theme.text,
        },
        text_w,
        name_lh,
        fonts,
    );
    *min_font_px = (*min_font_px).min(name_size);

    let icon_band = if el.kind.is_person() && card_w >= 84.0 {
        26.0
    } else {
        0.0
    };
    let header_h = 8.0 + icon_band + 15.0 + 3.0 + name_layout.height + 8.0;

    let tech_pill_w = el.tech.as_ref().map(|t| {
        let label = format!("[{t}]");
        let m = fonts.measure(&label, TECH_SIZE, 500);
        (m.width + 14.0).min(text_w)
    });

    let descr_layout = el.descr.as_ref().map(|d| {
        let size = if card_w < 130.0 { 10.4 } else { DESCR_SIZE };
        let lh = if card_w < 130.0 { 14.2 } else { DESCR_LINE_H };
        *min_font_px = (*min_font_px).min(size);
        wrap_multiline(
            d,
            Style {
                size,
                weight: 400,
                color: theme.text_secondary,
            },
            text_w,
            lh,
            fonts,
        )
    });

    let mut body_h = 8.0;
    if tech_pill_w.is_some() {
        body_h += TECH_H + 6.0;
    }
    if let Some(ref d) = descr_layout {
        body_h += d.height + 8.0;
    } else {
        body_h += 4.0;
    }

    MeasuredC4Card {
        header_h,
        name_layout,
        tech_pill_w,
        descr_layout,
        total_h: header_h + body_h,
    }
}

struct C4RenderCtx<'a> {
    diagram: &'a C4Diagram,
    theme: DiagramTheme,
    fonts: &'a mut dyn FontMetrics,
    primitives: &'a mut Vec<Primitive>,
    hit_regions: &'a mut Vec<HitRegion>,
    placed_texts: &'a mut Vec<Rect>,
    used_ids: &'a mut HashSet<String>,
    alias_rects: &'a mut HashMap<String, Rect>,
    card_obstacles: &'a mut Vec<Rect>,
    min_font_px: &'a mut f64,
}

fn render_c4_unit(mu: MeasuredC4Unit, rect: Rect, ctx: &mut C4RenderCtx<'_>) {
    match mu.unit {
        C4Unit::Boundary(idx) => {
            let b = &ctx.diagram.boundaries[idx];
            render_c4_boundary(b, mu.boundary.unwrap(), rect, ctx);
        }
        C4Unit::Element(idx) => {
            let el = &ctx.diagram.elements[idx];
            render_c4_element(el, mu.card.unwrap(), rect, ctx);
        }
    }
}

fn element_accent(kind: C4ElementKind) -> Accent {
    if kind.is_person() {
        Accent::Blue
    } else if kind.is_database() {
        Accent::Teal
    } else if kind.is_queue() {
        Accent::Amber
    } else {
        match kind {
            C4ElementKind::System | C4ElementKind::SystemExt => Accent::Blue,
            C4ElementKind::Container | C4ElementKind::ContainerExt => Accent::Teal,
            _ => Accent::Indigo,
        }
    }
}

fn render_c4_boundary(
    boundary: &C4Boundary,
    layout: MeasuredC4Boundary,
    rect: Rect,
    ctx: &mut C4RenderCtx<'_>,
) {
    // 柔和圆角容器底板 + 细虚线边界框
    let fill_outline = shape_outline(Shape::Rounded, rect);
    ctx.primitives.push(Primitive::GraphShape {
        rect: bounding_rect(&fill_outline),
        shape: Shape::Rounded,
        outline: fill_outline,
        details: Vec::new(),
        fill: ctx.theme.container_fill,
        stroke: crate::Color::TRANSPARENT,
        stroke_width: 0.0,
    });

    // 闭合虚线外框（合法 source_range，绝不硬编码 0..0）
    let mut border_pts = vec![
        Point {
            x: rect.x,
            y: rect.y,
        },
        Point {
            x: rect.x + rect.width,
            y: rect.y,
        },
        Point {
            x: rect.x + rect.width,
            y: rect.y + rect.height,
        },
        Point {
            x: rect.x,
            y: rect.y + rect.height,
        },
        Point {
            x: rect.x,
            y: rect.y,
        },
    ];
    // 略微内缩确保描边落在边界内
    for pt in &mut border_pts {
        pt.x =
            pt.x.clamp(rect.x + 0.5, (rect.x + rect.width - 0.5).max(rect.x + 0.5));
        pt.y =
            pt.y.clamp(rect.y + 0.5, (rect.y + rect.height - 0.5).max(rect.y + 0.5));
    }
    ctx.primitives.push(Primitive::GraphPath {
        edge_id: 10000 + ctx.hit_regions.len(),
        corner_radius: 10.0,
        points: border_pts,
        source_range: boundary.source_range.clone(),
        label_range: None,
        line: EdgeLine::Dotted,
        start: Marker::None,
        end: Marker::None,
        color: ctx.theme.container_stroke,
        width: CONTAINER_STROKE_WIDTH,
    });

    // 边界顶部左对齐标头
    let b_type = boundary
        .boundary_type
        .as_deref()
        .unwrap_or_else(|| boundary.kind.default_type());
    let display = crate::wikilink::display(&boundary.label);
    let header_label = format!("{display}  [{b_type}]");
    let max_w = (rect.width - 24.0).max(16.0);
    let m = fit_text(&header_label, BOUNDARY_TITLE_SIZE, 600, max_w, ctx.fonts);
    if m.width > 0.0 {
        let start_idx = ctx.primitives.len();
        push_runs(
            ctx.primitives,
            m.runs,
            rect.x + 12.0,
            rect.y + BOUNDARY_HEADER_H * 0.5 + BOUNDARY_TITLE_SIZE * 0.34,
            BOUNDARY_TITLE_SIZE,
            600,
            ctx.theme.container_title,
        );
        record_text_boxes(ctx.primitives, start_idx, ctx.placed_texts);
        *ctx.min_font_px = (*ctx.min_font_px).min(BOUNDARY_TITLE_SIZE);
    }

    // 边界 HitRegion 仅覆盖顶部表头带，确保与内部卡片零重叠
    let header_rect = Rect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: BOUNDARY_HEADER_H,
    };
    let node_id = unique_hit_id(ctx.used_ids, &boundary.alias);
    ctx.hit_regions.push(make_hit_region(
        node_id,
        &boundary.label,
        header_rect,
        boundary.source_range.clone(),
    ));
    ctx.alias_rects.insert(boundary.alias.clone(), rect);

    let mut cy = rect.y + BOUNDARY_HEADER_H + layout.pad;
    let inner_w = (rect.width - layout.pad * 2.0).max(24.0);
    let total_rows = layout.rows.len();
    for (row_idx, row) in layout.rows.into_iter().enumerate() {
        let count = row.units.len();
        let total_w = row.col_w * count as f64 + layout.col_gap * count.saturating_sub(1) as f64;
        let start_x = rect.x + layout.pad + ((inner_w - total_w) / 2.0).max(0.0);
        for (i, child) in row.units.into_iter().enumerate() {
            let ux = start_x + i as f64 * (row.col_w + layout.col_gap);
            let child_rect = Rect {
                x: ux,
                y: cy,
                width: row.col_w,
                height: row.height,
            };
            render_c4_unit(child, child_rect, ctx);
        }
        cy += row.height;
        if row_idx + 1 < total_rows {
            cy += layout.row_gap;
        }
    }
}

fn render_c4_element(
    el: &C4Element,
    mut card: MeasuredC4Card,
    rect: Rect,
    ctx: &mut C4RenderCtx<'_>,
) {
    let external = el.kind.is_external();
    let accent = element_accent(el.kind);
    let style = if external {
        ctx.theme.neutral_card()
    } else {
        ctx.theme.accent_card(accent)
    };
    let ink = if external {
        ctx.theme.text_muted
    } else {
        ctx.theme.accent_ink(accent)
    };

    ctx.theme
        .push_card_shadow(ctx.primitives, rect, Shape::Rounded);
    let outline = shape_outline(Shape::Rounded, rect);
    ctx.primitives.push(Primitive::GraphShape {
        rect: bounding_rect(&outline),
        shape: Shape::Rounded,
        outline,
        details: Vec::new(),
        fill: style.fill,
        stroke: style.stroke,
        stroke_width: CARD_STROKE_WIDTH,
    });
    DiagramTheme::push_card_header_band(
        ctx.primitives,
        rect,
        card.header_h,
        style.header_fill,
        style.divider,
    );

    let pad_x = if rect.width < 130.0 { 8.0 } else { 12.0 };
    let text_w = (rect.width - pad_x * 2.0).max(16.0);
    let mut hy = rect.y + 8.0;

    // Person 人形矢量徽标，或数据库/队列小图标
    if el.kind.is_person() && rect.width >= 84.0 {
        let icon_rect = Rect {
            x: rect.x + (rect.width - 22.0) / 2.0,
            y: hy,
            width: 22.0,
            height: 22.0,
        };
        push_vector_icon(
            ctx.primitives,
            VectorIcon::Person,
            icon_rect,
            ink,
            style.fill,
        );
        hy += 26.0;
    } else if (el.kind.is_database() || el.kind.is_queue()) && rect.width >= 110.0 {
        let icon = if el.kind.is_database() {
            VectorIcon::Database
        } else {
            VectorIcon::Queue
        };
        let icon_rect = Rect {
            x: rect.x + rect.width - pad_x - 16.0,
            y: rect.y + 7.0,
            width: 16.0,
            height: 16.0,
        };
        push_vector_icon(ctx.primitives, icon, icon_rect, ink, style.fill);
    }

    // 构造型标签
    let stereo_text = format!("«{}»", el.kind.stereotype());
    let stereo_max_w = if (el.kind.is_database() || el.kind.is_queue()) && rect.width >= 110.0 {
        (text_w - 22.0).max(12.0)
    } else {
        text_w
    };
    let stereo_m = fit_text(&stereo_text, STEREO_SIZE, 600, stereo_max_w, ctx.fonts);
    if stereo_m.width > 0.0 {
        let start_idx = ctx.primitives.len();
        if el.kind.is_person() {
            push_centered_runs(
                ctx.primitives,
                stereo_m,
                rect.x + rect.width / 2.0,
                hy + STEREO_SIZE * 0.95,
                Style {
                    size: STEREO_SIZE,
                    weight: 600,
                    color: ink,
                },
            );
        } else {
            push_runs(
                ctx.primitives,
                stereo_m.runs,
                rect.x + pad_x,
                hy + STEREO_SIZE * 0.95,
                STEREO_SIZE,
                600,
                ink,
            );
        }
        record_text_boxes(ctx.primitives, start_idx, ctx.placed_texts);
        *ctx.min_font_px = (*ctx.min_font_px).min(STEREO_SIZE);
    }
    hy += 18.0;

    // 卡片名称
    let start_idx = ctx.primitives.len();
    if el.kind.is_person() {
        push_centered_multiline(
            ctx.primitives,
            card.name_layout.primitives,
            rect.x + pad_x,
            hy,
            text_w,
        );
    } else {
        translate(&mut card.name_layout.primitives, rect.x + pad_x, hy);
        ctx.primitives.extend(card.name_layout.primitives);
    }
    record_text_boxes(ctx.primitives, start_idx, ctx.placed_texts);

    // 正文区：[tech] 微胶囊 + 折行描述
    let mut by = rect.y + card.header_h + 8.0;
    if let (Some(tech), Some(pill_w)) = (&el.tech, card.tech_pill_w)
        && pill_w >= 24.0
    {
        let pill_x = if el.kind.is_person() {
            rect.x + (rect.width - pill_w) / 2.0
        } else {
            rect.x + pad_x
        };
        let pill_rect = Rect {
            x: pill_x,
            y: by,
            width: pill_w,
            height: TECH_H,
        };
        let b_style = if external {
            ctx.theme.neutral_badge()
        } else {
            ctx.theme.badge(accent)
        };
        DiagramTheme::push_badge(ctx.primitives, pill_rect, TECH_H / 2.0, b_style);
        let fitted = fit_text(
            &format!("[{tech}]"),
            TECH_SIZE,
            500,
            (pill_w - 8.0).max(10.0),
            ctx.fonts,
        );
        if fitted.width > 0.0 {
            let s_idx = ctx.primitives.len();
            push_centered_runs(
                ctx.primitives,
                fitted,
                pill_rect.x + pill_rect.width / 2.0,
                pill_rect.y + pill_rect.height * 0.5 + TECH_SIZE * 0.34,
                Style {
                    size: TECH_SIZE,
                    weight: 500,
                    color: b_style.text,
                },
            );
            record_text_boxes(ctx.primitives, s_idx, ctx.placed_texts);
            *ctx.min_font_px = (*ctx.min_font_px).min(TECH_SIZE);
        }
        by += TECH_H + 6.0;
    }

    if let Some(mut descr) = card.descr_layout {
        let s_idx = ctx.primitives.len();
        if el.kind.is_person() {
            push_centered_multiline(ctx.primitives, descr.primitives, rect.x + pad_x, by, text_w);
        } else {
            translate(&mut descr.primitives, rect.x + pad_x, by);
            ctx.primitives.extend(descr.primitives);
        }
        record_text_boxes(ctx.primitives, s_idx, ctx.placed_texts);
    }

    let node_id = unique_hit_id(ctx.used_ids, &el.alias);
    ctx.hit_regions.push(make_hit_region(
        node_id,
        &el.label,
        rect,
        el.source_range.clone(),
    ));
    ctx.alias_rects.insert(el.alias.clone(), rect);
    ctx.card_obstacles.push(rect);
}

#[allow(clippy::too_many_arguments)]
fn render_c4_relations(
    diagram: &C4Diagram,
    alias_rects: &HashMap<String, Rect>,
    obstacles: &[Rect],
    canvas_w: f64,
    canvas_h: f64,
    side: f64,
    theme: DiagramTheme,
    fonts: &mut dyn FontMetrics,
    primitives: &mut Vec<Primitive>,
    placed_texts: &mut Vec<Rect>,
    min_font_px: &mut f64,
) {
    let pad = (side * 0.45).max(4.0);
    let mut out_counts: HashMap<&str, usize> = HashMap::new();
    let mut in_counts: HashMap<&str, usize> = HashMap::new();
    for rel in &diagram.relations {
        *out_counts.entry(rel.from.as_str()).or_insert(0) += 1;
        *in_counts.entry(rel.to.as_str()).or_insert(0) += 1;
    }
    let mut out_seen: HashMap<&str, usize> = HashMap::new();
    let mut in_seen: HashMap<&str, usize> = HashMap::new();
    let mut pending_labels: Vec<(usize, String, Point)> = Vec::new();

    for (edge_idx, rel) in diagram.relations.iter().enumerate() {
        let (Some(&r1), Some(&r2)) = (
            alias_rects.get(rel.from.as_str()),
            alias_rects.get(rel.to.as_str()),
        ) else {
            continue;
        };

        let oi = *out_seen.entry(rel.from.as_str()).or_insert(0);
        *out_seen.get_mut(rel.from.as_str()).unwrap() += 1;
        let oc = out_counts[rel.from.as_str()].max(1);

        let ii = *in_seen.entry(rel.to.as_str()).or_insert(0);
        *in_seen.get_mut(rel.to.as_str()).unwrap() += 1;
        let ic = in_counts[rel.to.as_str()].max(1);

        let port_x = |r: Rect, idx: usize, total: usize| {
            let frac = (idx as f64 + 1.0) / (total as f64 + 1.0);
            r.x + r.width * (0.18 + 0.64 * frac)
        };
        let stagger = ((edge_idx % 3) as f64 - 1.0) * 6.0;

        let pill_text = match (&rel.label[..], &rel.tech) {
            ("", Some(t)) => format!("[{t}]"),
            (l, Some(t)) => format!("{l} [{t}]"),
            (l, None) => l.to_owned(),
        };

        let vertical_blocked = |a: Rect, b: Rect| -> bool {
            let y_lo = (a.y + a.height).min(b.y + b.height) + 4.0;
            let y_hi = a.y.max(b.y) - 4.0;
            if y_hi <= y_lo {
                return false;
            }
            let x_lo = a.x.min(b.x);
            let x_hi = (a.x + a.width).max(b.x + b.width);
            obstacles.iter().any(|o| {
                *o != a
                    && *o != b
                    && o.y < y_hi
                    && o.y + o.height > y_lo
                    && o.x < x_hi
                    && o.x + o.width > x_lo
            })
        };

        let (points, anchor) = if (r1.y + r1.height + 6.0 < r2.y || r2.y + r2.height + 6.0 < r1.y)
            && vertical_blocked(r1, r2)
            && canvas_w >= 360.0
        {
            // 跨中间卡片的纵向连线：借外侧通道绕行，绝不穿卡
            let x1 = port_x(r1, oi, oc);
            let x2 = port_x(r2, ii, ic);
            let go_right = (x1 + x2) / 2.0 >= canvas_w / 2.0;
            let gutter_x = if go_right {
                canvas_w - pad - 4.0
            } else {
                pad + 4.0
            };
            let going_down = r1.y < r2.y;
            let (p1, c1_y, c2_y, p2) = if going_down {
                (
                    Point {
                        x: x1,
                        y: r1.y + r1.height,
                    },
                    r1.y + r1.height + 14.0,
                    r2.y - 14.0,
                    Point { x: x2, y: r2.y },
                )
            } else {
                (
                    Point { x: x1, y: r1.y },
                    r1.y - 18.0,
                    r2.y + r2.height + 18.0,
                    Point {
                        x: x2,
                        y: r2.y + r2.height,
                    },
                )
            };
            let pts = vec![
                p1,
                Point { x: p1.x, y: c1_y },
                Point {
                    x: gutter_x,
                    y: c1_y,
                },
                Point {
                    x: gutter_x,
                    y: c2_y,
                },
                Point { x: p2.x, y: c2_y },
                p2,
            ];
            (
                pts,
                Point {
                    x: (p1.x + gutter_x) / 2.0,
                    y: c1_y,
                },
            )
        } else if r1.y + r1.height + 6.0 < r2.y {
            let mut x2 = port_x(r2, ii, ic);
            // 避免垂直落线穿过边界左上角标头文字
            let band = Rect {
                x: r2.x,
                y: r2.y - 36.0,
                width: r2.width,
                height: 34.0,
            };
            let max_text_right = placed_texts
                .iter()
                .filter(|t| t.intersects(band))
                .map(|t| t.x + t.width)
                .fold(f64::NEG_INFINITY, f64::max);
            if max_text_right.is_finite() && x2 <= max_text_right + 8.0 {
                x2 = (max_text_right + 10.0).min(r2.x + r2.width - 10.0);
            }
            let p1 = Point {
                x: port_x(r1, oi, oc),
                y: r1.y + r1.height,
            };
            let p2 = Point { x: x2, y: r2.y };
            let mid_y =
                ((p1.y + p2.y) / 2.0 + stagger).clamp(p1.y + 10.0, (p2.y - 26.0).max(p1.y + 10.0));
            let pts = if (p1.x - p2.x).abs() < 1.5 {
                vec![p1, p2]
            } else {
                vec![
                    p1,
                    Point { x: p1.x, y: mid_y },
                    Point { x: p2.x, y: mid_y },
                    p2,
                ]
            };
            (
                pts,
                Point {
                    x: (p1.x + p2.x) / 2.0,
                    y: mid_y,
                },
            )
        } else if r2.y + r2.height + 6.0 < r1.y {
            let p1 = Point {
                x: port_x(r1, oi, oc),
                y: r1.y,
            };
            let p2 = Point {
                x: port_x(r2, ii, ic),
                y: r2.y + r2.height,
            };
            let mid_y =
                ((p1.y + p2.y) / 2.0 + stagger).clamp(p2.y + 10.0, (p1.y - 10.0).max(p2.y + 10.0));
            let pts = if (p1.x - p2.x).abs() < 1.5 {
                vec![p1, p2]
            } else {
                vec![
                    p1,
                    Point { x: p1.x, y: mid_y },
                    Point { x: p2.x, y: mid_y },
                    p2,
                ]
            };
            (
                pts,
                Point {
                    x: (p1.x + p2.x) / 2.0,
                    y: mid_y,
                },
            )
        } else if !pill_text.is_empty() && canvas_w >= 320.0 {
            // 同行带标签关系：经卡片底部清晰通道连接，使胶囊标签完全落在空白区而不压盖卡片正文
            let x1 = port_x(r1, oi, oc);
            let x2 = port_x(r2, ii, ic);
            let y1 = r1.y + r1.height;
            let y2 = r2.y + r2.height;
            let chan_y = (y1.max(y2) + 18.0 + (edge_idx % 2) as f64 * 16.0).min(canvas_h - pad);
            let pts = vec![
                Point { x: x1, y: y1 },
                Point { x: x1, y: chan_y },
                Point { x: x2, y: chan_y },
                Point { x: x2, y: y2 },
            ];
            (
                pts,
                Point {
                    x: (x1 + x2) / 2.0,
                    y: chan_y,
                },
            )
        } else if r1.x + r1.width + 4.0 < r2.x {
            let y1 = r1.y + r1.height * 0.5 + stagger * 0.6;
            let y2 = r2.y + r2.height * 0.5 + stagger * 0.6;
            let p1 = Point {
                x: r1.x + r1.width,
                y: y1,
            };
            let p2 = Point { x: r2.x, y: y2 };
            let mid_x = (p1.x + p2.x) / 2.0;
            let pts = if (y1 - y2).abs() < 1.5 {
                vec![p1, p2]
            } else {
                vec![p1, Point { x: mid_x, y: y1 }, Point { x: mid_x, y: y2 }, p2]
            };
            (
                pts,
                Point {
                    x: mid_x,
                    y: (y1 + y2) / 2.0 - 12.0,
                },
            )
        } else {
            let y1 = r1.y + r1.height * 0.5 + stagger * 0.6;
            let y2 = r2.y + r2.height * 0.5 + stagger * 0.6;
            let p1 = Point { x: r1.x, y: y1 };
            let p2 = Point {
                x: r2.x + r2.width,
                y: y2,
            };
            let mid_x = (p1.x + p2.x) / 2.0;
            let pts = if (y1 - y2).abs() < 1.5 {
                vec![p1, p2]
            } else {
                vec![p1, Point { x: mid_x, y: y1 }, Point { x: mid_x, y: y2 }, p2]
            };
            (
                pts,
                Point {
                    x: mid_x,
                    y: (y1 + y2) / 2.0 - 12.0,
                },
            )
        };

        let clamped: Vec<Point> = points
            .into_iter()
            .map(|pt| Point {
                x: pt.x.clamp(pad, (canvas_w - pad).max(pad)),
                y: pt.y.clamp(pad, (canvas_h - pad).max(pad)),
            })
            .collect();

        let (start_m, end_m) = match rel.direction {
            C4RelDirection::Bi => (Marker::Arrow, Marker::Arrow),
            C4RelDirection::Back => (Marker::Arrow, Marker::None),
            _ => (Marker::None, Marker::Arrow),
        };

        primitives.push(Primitive::GraphPath {
            edge_id: edge_idx,
            corner_radius: EDGE_CORNER_RADIUS,
            points: clamped,
            source_range: rel.source_range.clone(),
            label_range: (!rel.label.is_empty() || rel.tech.is_some())
                .then(|| rel.source_range.clone()),
            line: EdgeLine::Solid,
            start: start_m,
            end: end_m,
            color: theme.edge,
            width: EDGE_WIDTH,
        });

        if !pill_text.is_empty() {
            pending_labels.push((edge_idx, pill_text, anchor));
        }
    }

    for (edge_idx, pill_text, anchor) in pending_labels {
        push_clamped_edge_label(
            primitives,
            placed_texts,
            obstacles,
            edge_idx,
            &pill_text,
            anchor,
            canvas_w,
            canvas_h,
            pad,
            theme,
            fonts,
            min_font_px,
        );
    }
}
