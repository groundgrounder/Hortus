//! Mermaid `architecture-beta` / `architecture`（云与服务架构图）响应式布局引擎。

use crate::architecture::{
    ArchitectureArrow, ArchitectureDiagram, ArchitectureGroup, ArchitectureIcon,
    ArchitectureJunction, ArchitecturePort, ArchitectureService,
};
use crate::chart_layout::{
    CardEdge, VectorIcon, balanced_rows, bounding_rect, count_overlaps, fit_text, make_hit_region,
    primitives_overflow_x, push_centered_multiline, push_runs, push_vector_icon, record_text_boxes,
    route_card_edges, unique_hit_id, wrap_multiline,
};
use crate::graph_router::engine::{PortRule, PortSide, RouteNode};
use crate::shape::outline as shape_outline;
use crate::text::Style;
use crate::theme::{Accent, CARD_STROKE_WIDTH, CONTAINER_STROKE_WIDTH, DiagramTheme};
use crate::{
    EdgeLine, FontMetrics, HitRegion, LayoutError, LayoutOptions, Marker, Metrics, Primitive, Rect,
    Scene, Shape,
};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

const SIDE: f64 = 24.0;
const TITLE_SIZE: f64 = 16.5;
const TITLE_LINE_H: f64 = 22.0;
const GROUP_TITLE_SIZE: f64 = 12.8;
const GROUP_HEADER_H: f64 = 34.0;
const SVC_LABEL_SIZE: f64 = 12.4;
const SVC_LINE_H: f64 = 16.8;

#[derive(Clone)]
enum ArchUnit {
    Group(usize),
    Service(usize),
    Junction(usize),
}

struct MeasuredUnit {
    unit: ArchUnit,
    height: f64,
    group_layout: Option<MeasuredGroup>,
}

struct MeasuredGroup {
    rows: Vec<MeasuredArchRow>,
    col_gap: f64,
    row_gap: f64,
    pad: f64,
}

struct MeasuredArchRow {
    units: Vec<MeasuredUnit>,
    col_w: f64,
    height: f64,
}

pub fn layout_architecture(
    diagram: &ArchitectureDiagram,
    options: &LayoutOptions,
    fonts: &mut dyn FontMetrics,
) -> Result<Scene, LayoutError> {
    let started = Instant::now();
    if !options.width.is_finite() || options.width < 120.0 {
        return Err(LayoutError(
            "Width must be a finite value of at least 120px".into(),
        ));
    }
    if diagram.groups.is_empty() && diagram.services.is_empty() && diagram.junctions.is_empty() {
        return Err(LayoutError("Architecture diagram has no elements".into()));
    }

    let theme = DiagramTheme::new(options.theme);
    let width = options.width;
    let side = if width < 220.0 { 10.0 } else { SIDE };
    let has_edges = !diagram.edges.is_empty();
    let outer_gutter = if has_edges && width >= 360.0 {
        12.0
    } else {
        0.0
    };
    let content_x = side + outer_gutter;
    let inner_w = (width - 2.0 * content_x).max(72.0);

    // 整理层级索引
    let mut top_units: Vec<ArchUnit> = Vec::new();
    let mut group_children: HashMap<String, Vec<ArchUnit>> = HashMap::new();

    for (i, g) in diagram.groups.iter().enumerate() {
        if let Some(p) = &g.parent {
            group_children
                .entry(p.clone())
                .or_default()
                .push(ArchUnit::Group(i));
        } else {
            top_units.push(ArchUnit::Group(i));
        }
    }
    for (i, s) in diagram.services.iter().enumerate() {
        if let Some(g) = &s.group {
            group_children
                .entry(g.clone())
                .or_default()
                .push(ArchUnit::Service(i));
        } else {
            top_units.push(ArchUnit::Service(i));
        }
    }
    for (i, j) in diagram.junctions.iter().enumerate() {
        if let Some(g) = &j.group {
            group_children
                .entry(g.clone())
                .or_default()
                .push(ArchUnit::Junction(i));
        } else {
            top_units.push(ArchUnit::Junction(i));
        }
    }

    let mut primitives = Vec::new();
    let mut hit_regions = Vec::new();
    let mut placed_texts: Vec<Rect> = Vec::new();
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut node_rects: HashMap<String, Rect> = HashMap::new();
    let mut node_group_map: HashMap<String, String> = HashMap::new();
    for s in &diagram.services {
        if let Some(g) = &s.group {
            node_group_map.insert(s.id.clone(), g.clone());
        }
    }
    for j in &diagram.junctions {
        if let Some(g) = &j.group {
            node_group_map.insert(j.id.clone(), g.clone());
        }
    }
    for g in &diagram.groups {
        if let Some(p) = &g.parent {
            node_group_map.insert(g.id.clone(), p.clone());
        }
    }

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

    let top_col_gap = if inner_w < 260.0 {
        10.0
    } else if has_edges {
        28.0
    } else {
        16.0
    };
    let top_row_gap = if inner_w < 260.0 {
        14.0
    } else if has_edges {
        32.0
    } else {
        18.0
    };
    let top_rows = measure_unit_rows(
        &top_units,
        diagram,
        &group_children,
        inner_w,
        top_col_gap,
        0,
        theme,
        fonts,
    );

    let max_cols = top_rows.iter().map(|r| r.units.len()).max().unwrap_or(1);

    let mut group_color_idx = 0usize;
    let mut ctx = ArchRenderCtx {
        diagram,
        theme,
        fonts,
        primitives: &mut primitives,
        hit_regions: &mut hit_regions,
        placed_texts: &mut placed_texts,
        used_ids: &mut used_ids,
        node_rects: &mut node_rects,
        min_font_px: &mut min_font_px,
        group_color_idx: &mut group_color_idx,
    };

    for (row_idx, row) in top_rows.iter().enumerate() {
        let count = row.units.len();
        let total_w = row.col_w * count as f64 + top_col_gap * count.saturating_sub(1) as f64;
        let start_x = content_x + ((inner_w - total_w) / 2.0).max(0.0);
        for (i, mu) in row.units.iter().enumerate() {
            let ux = start_x + i as f64 * (row.col_w + top_col_gap);
            let rect = Rect {
                x: ux,
                y,
                width: row.col_w,
                height: row.height,
            };
            render_unit(mu, rect, &mut ctx);
        }
        y += row.height;
        if row_idx + 1 < top_rows.len() {
            y += top_row_gap;
        }
    }

    let height = y + side;

    // 端口正交路由连线
    render_arch_edges(
        diagram,
        &node_rects,
        &node_group_map,
        width,
        height,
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
                SVC_LABEL_SIZE
            },
            horizontal_overflow,
            node_overlaps,
            fonts: fonts.used_fonts(),
            layout_ms: started.elapsed().as_secs_f64() * 1000.0,
            root_hue: Some(Accent::Blue.hue()),
            branch_hues,
            diagram_kind: "architecture".into(),
        },
    })
}

#[allow(clippy::too_many_arguments)]
fn measure_unit_rows(
    units: &[ArchUnit],
    diagram: &ArchitectureDiagram,
    group_children: &HashMap<String, Vec<ArchUnit>>,
    avail_w: f64,
    col_gap: f64,
    depth: usize,
    theme: DiagramTheme,
    fonts: &mut dyn FontMetrics,
) -> Vec<MeasuredArchRow> {
    if units.is_empty() {
        return Vec::new();
    }
    let has_group = units.iter().any(|u| matches!(u, ArchUnit::Group(_)));
    let min_unit_w = if has_group {
        if depth == 0 { 220.0 } else { 150.0 }
    } else if depth > 0 {
        128.0
    } else if avail_w >= 420.0 {
        118.0
    } else if avail_w >= 220.0 {
        92.0
    } else {
        64.0
    };
    let max_cols = ((avail_w + col_gap) / (min_unit_w + col_gap))
        .floor()
        .max(1.0) as usize;
    let max_cols = if has_group && depth == 0 || depth > 0 {
        max_cols.min(2)
    } else {
        max_cols.min(3)
    };
    let counts = balanced_rows(units.len(), max_cols);
    let mut rows = Vec::new();
    let mut cursor = 0;

    for count in counts {
        let col_w = ((avail_w - col_gap * count.saturating_sub(1) as f64) / count as f64).max(36.0);
        let mut measured = Vec::with_capacity(count);
        for unit in &units[cursor..cursor + count] {
            measured.push(measure_unit(
                unit,
                diagram,
                group_children,
                col_w,
                depth,
                theme,
                fonts,
            ));
        }
        let row_h = measured.iter().map(|m| m.height).fold(0.0_f64, f64::max);
        rows.push(MeasuredArchRow {
            units: measured,
            col_w,
            height: row_h,
        });
        cursor += count;
    }
    rows
}

fn measure_unit(
    unit: &ArchUnit,
    diagram: &ArchitectureDiagram,
    group_children: &HashMap<String, Vec<ArchUnit>>,
    width: f64,
    depth: usize,
    theme: DiagramTheme,
    fonts: &mut dyn FontMetrics,
) -> MeasuredUnit {
    match unit {
        ArchUnit::Group(idx) => {
            let group = &diagram.groups[*idx];
            let pad = if width < 180.0 { 10.0 } else { 14.0 };
            let inner_w = (width - pad * 2.0).max(40.0);
            let col_gap = if inner_w < 200.0 { 10.0 } else { 20.0 };
            let row_gap = if inner_w < 200.0 { 14.0 } else { 24.0 };
            let children = group_children
                .get(&group.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let rows = measure_unit_rows(
                children,
                diagram,
                group_children,
                inner_w,
                col_gap,
                depth + 1,
                theme,
                fonts,
            );
            let content_h: f64 = if rows.is_empty() {
                34.0
            } else {
                rows.iter().map(|r| r.height).sum::<f64>()
                    + row_gap * rows.len().saturating_sub(1) as f64
            };
            let total_h = GROUP_HEADER_H + pad + content_h + pad;
            MeasuredUnit {
                unit: unit.clone(),
                height: total_h,
                group_layout: Some(MeasuredGroup {
                    rows,
                    col_gap,
                    row_gap,
                    pad,
                }),
            }
        }
        ArchUnit::Service(idx) => {
            let svc = &diagram.services[*idx];
            let display = crate::wikilink::display(&svc.label);
            let pad_x = if width < 110.0 { 8.0 } else { 12.0 };
            let text_w = (width - pad_x * 2.0).max(20.0);
            let size = if width < 100.0 { 10.8 } else { SVC_LABEL_SIZE };
            let lh = if width < 100.0 { 14.5 } else { SVC_LINE_H };
            let laid = wrap_multiline(
                &display,
                Style {
                    size,
                    weight: 500,
                    color: theme.text,
                },
                text_w,
                lh,
                fonts,
            );
            let icon_h = if width >= 84.0 { 26.0 } else { 0.0 };
            let h = (12.0 + icon_h + laid.height + 12.0).max(58.0);
            MeasuredUnit {
                unit: unit.clone(),
                height: h,
                group_layout: None,
            }
        }
        ArchUnit::Junction(_) => MeasuredUnit {
            unit: unit.clone(),
            height: 44.0,
            group_layout: None,
        },
    }
}

struct ArchRenderCtx<'a> {
    diagram: &'a ArchitectureDiagram,
    theme: DiagramTheme,
    fonts: &'a mut dyn FontMetrics,
    primitives: &'a mut Vec<Primitive>,
    hit_regions: &'a mut Vec<HitRegion>,
    placed_texts: &'a mut Vec<Rect>,
    used_ids: &'a mut HashSet<String>,
    node_rects: &'a mut HashMap<String, Rect>,
    min_font_px: &'a mut f64,
    group_color_idx: &'a mut usize,
}

fn render_unit(mu: &MeasuredUnit, rect: Rect, ctx: &mut ArchRenderCtx<'_>) {
    match &mu.unit {
        ArchUnit::Group(idx) => {
            let group = &ctx.diagram.groups[*idx];
            let layout = mu.group_layout.as_ref().unwrap();
            render_group(group, layout, rect, ctx);
        }
        ArchUnit::Service(idx) => {
            let svc = &ctx.diagram.services[*idx];
            render_service(svc, rect, ctx);
        }
        ArchUnit::Junction(idx) => {
            let junc = &ctx.diagram.junctions[*idx];
            render_junction(junc, rect, ctx);
        }
    }
}

fn map_arch_icon(icon: Option<&ArchitectureIcon>) -> VectorIcon {
    match icon {
        Some(ArchitectureIcon::Cloud) => VectorIcon::Cloud,
        Some(ArchitectureIcon::Server) => VectorIcon::Server,
        Some(ArchitectureIcon::Database) => VectorIcon::Database,
        Some(ArchitectureIcon::Disk) => VectorIcon::Disk,
        Some(ArchitectureIcon::Internet) => VectorIcon::Internet,
        _ => VectorIcon::Cube,
    }
}

fn render_group(
    group: &ArchitectureGroup,
    layout: &MeasuredGroup,
    rect: Rect,
    ctx: &mut ArchRenderCtx<'_>,
) {
    let accent = Accent::ALL[*ctx.group_color_idx % Accent::ALL.len()];
    *ctx.group_color_idx += 1;
    let (fill, header_fill, stroke) = ctx.theme.accent_container(accent);
    let ink = ctx.theme.accent_ink(accent);

    let outline = shape_outline(Shape::Rounded, rect);
    ctx.primitives.push(Primitive::GraphShape {
        rect: bounding_rect(&outline),
        shape: Shape::Rounded,
        outline,
        details: Vec::new(),
        fill,
        stroke,
        stroke_width: CONTAINER_STROKE_WIDTH,
    });
    DiagramTheme::push_card_header_band(ctx.primitives, rect, GROUP_HEADER_H, header_fill, stroke);

    let mut title_x = rect.x + 12.0;
    if rect.width >= 100.0 {
        let icon_rect = Rect {
            x: rect.x + 10.0,
            y: rect.y + (GROUP_HEADER_H - 18.0) / 2.0,
            width: 18.0,
            height: 18.0,
        };
        push_vector_icon(
            ctx.primitives,
            map_arch_icon(group.icon.as_ref()),
            icon_rect,
            ink,
            fill,
        );
        title_x = icon_rect.x + icon_rect.width + 8.0;
    }

    let display = crate::wikilink::display(&group.label);
    let max_title_w = (rect.x + rect.width - 10.0 - title_x).max(16.0);
    let m = fit_text(&display, GROUP_TITLE_SIZE, 600, max_title_w, ctx.fonts);
    if m.width > 0.0 {
        let start_idx = ctx.primitives.len();
        push_runs(
            ctx.primitives,
            m.runs,
            title_x,
            rect.y + GROUP_HEADER_H * 0.5 + GROUP_TITLE_SIZE * 0.34,
            GROUP_TITLE_SIZE,
            600,
            ink,
        );
        record_text_boxes(ctx.primitives, start_idx, ctx.placed_texts);
        *ctx.min_font_px = (*ctx.min_font_px).min(GROUP_TITLE_SIZE);
    }

    // 分组 HitRegion 仅覆盖表头带，确保与内部服务卡零重叠
    let header_rect = Rect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: GROUP_HEADER_H,
    };
    let node_id = unique_hit_id(ctx.used_ids, &group.id);
    ctx.hit_regions.push(make_hit_region(
        node_id,
        &group.label,
        header_rect,
        group.source_range.clone(),
    ));
    ctx.node_rects.insert(group.id.clone(), rect);

    let mut cy = rect.y + GROUP_HEADER_H + layout.pad;
    let inner_w = (rect.width - layout.pad * 2.0).max(24.0);
    for (row_idx, row) in layout.rows.iter().enumerate() {
        let count = row.units.len();
        let total_w = row.col_w * count as f64 + layout.col_gap * count.saturating_sub(1) as f64;
        let start_x = rect.x + layout.pad + ((inner_w - total_w) / 2.0).max(0.0);
        for (i, child) in row.units.iter().enumerate() {
            let ux = start_x + i as f64 * (row.col_w + layout.col_gap);
            let child_rect = Rect {
                x: ux,
                y: cy,
                width: row.col_w,
                height: row.height,
            };
            render_unit(child, child_rect, ctx);
        }
        cy += row.height;
        if row_idx + 1 < layout.rows.len() {
            cy += layout.row_gap;
        }
    }
}

fn render_service(svc: &ArchitectureService, rect: Rect, ctx: &mut ArchRenderCtx<'_>) {
    let icon_accent = match svc.icon {
        Some(ArchitectureIcon::Database) => Accent::Teal,
        Some(ArchitectureIcon::Cloud) => Accent::Blue,
        Some(ArchitectureIcon::Disk) => Accent::Amber,
        Some(ArchitectureIcon::Internet) => Accent::Indigo,
        _ => Accent::Blue,
    };
    let (tint_fill, _) = ctx.theme.semantic_tint(icon_accent);
    let ink = ctx.theme.accent_ink(icon_accent);

    ctx.theme
        .push_card_shadow(ctx.primitives, rect, Shape::Rounded);
    let outline = shape_outline(Shape::Rounded, rect);
    ctx.primitives.push(Primitive::GraphShape {
        rect: bounding_rect(&outline),
        shape: Shape::Rounded,
        outline,
        details: Vec::new(),
        fill: ctx.theme.card_fill,
        stroke: ctx.theme.card_stroke,
        stroke_width: CARD_STROKE_WIDTH,
    });

    let pad_x = if rect.width < 110.0 { 8.0 } else { 12.0 };
    let text_w = (rect.width - pad_x * 2.0).max(16.0);
    let size = if rect.width < 100.0 {
        10.8
    } else {
        SVC_LABEL_SIZE
    };
    let lh = if rect.width < 100.0 { 14.5 } else { SVC_LINE_H };
    let display = crate::wikilink::display(&svc.label);
    let laid = wrap_multiline(
        &display,
        Style {
            size,
            weight: 500,
            color: ctx.theme.text,
        },
        text_w,
        lh,
        ctx.fonts,
    );

    let show_icon = rect.width >= 84.0 && rect.height >= 48.0;
    let block_h = if show_icon {
        22.0 + 6.0 + laid.height
    } else {
        laid.height
    };
    let top_y = rect.y + ((rect.height - block_h) / 2.0).max(6.0);

    let text_y = if show_icon {
        let icon_rect = Rect {
            x: rect.x + (rect.width - 22.0) / 2.0,
            y: top_y,
            width: 22.0,
            height: 22.0,
        };
        push_vector_icon(
            ctx.primitives,
            map_arch_icon(svc.icon.as_ref()),
            icon_rect,
            ink,
            tint_fill,
        );
        top_y + 28.0
    } else {
        top_y
    };

    if laid.height <= rect.y + rect.height - text_y + 2.0 && text_w >= 18.0 {
        let start_idx = ctx.primitives.len();
        push_centered_multiline(
            ctx.primitives,
            laid.primitives,
            rect.x + pad_x,
            text_y,
            text_w,
        );
        record_text_boxes(ctx.primitives, start_idx, ctx.placed_texts);
        *ctx.min_font_px = (*ctx.min_font_px).min(size);
    } else if text_w >= 14.0 {
        let single = fit_text(&display, size, 500, text_w, ctx.fonts);
        if single.width > 0.0 {
            let start_idx = ctx.primitives.len();
            crate::chart_layout::push_centered_runs(
                ctx.primitives,
                single,
                rect.x + rect.width / 2.0,
                rect.y + rect.height * 0.5 + size * 0.34,
                Style {
                    size,
                    weight: 500,
                    color: ctx.theme.text,
                },
            );
            record_text_boxes(ctx.primitives, start_idx, ctx.placed_texts);
            *ctx.min_font_px = (*ctx.min_font_px).min(size);
        }
    }

    let node_id = unique_hit_id(ctx.used_ids, &svc.id);
    ctx.hit_regions.push(make_hit_region(
        node_id,
        &svc.label,
        rect,
        svc.source_range.clone(),
    ));
    ctx.node_rects.insert(svc.id.clone(), rect);
}

fn render_junction(junc: &ArchitectureJunction, rect: Rect, ctx: &mut ArchRenderCtx<'_>) {
    let r = 8.0_f64.min(rect.width / 2.0).min(rect.height / 2.0);
    let cx = rect.x + rect.width / 2.0;
    let cy = rect.y + rect.height / 2.0;
    let dot_rect = Rect {
        x: cx - r,
        y: cy - r,
        width: r * 2.0,
        height: r * 2.0,
    };
    let outline = crate::chart_layout::circle_outline(cx, cy, r, 24);
    ctx.primitives.push(Primitive::GraphShape {
        rect: bounding_rect(&outline),
        shape: Shape::Circle,
        outline,
        details: Vec::new(),
        fill: ctx.theme.card_header_fill,
        stroke: ctx.theme.edge,
        stroke_width: 1.5,
    });
    let node_id = unique_hit_id(ctx.used_ids, &junc.id);
    ctx.hit_regions.push(make_hit_region(
        node_id,
        &junc.id,
        dot_rect,
        junc.source_range.clone(),
    ));
    ctx.node_rects.insert(junc.id.clone(), dot_rect);
}

/// 架构连线交给共享正交布线引擎：源码声明的 `L/R/T/B` 作为硬端口约束，分组
/// 作为容器（只对端点祖先开放），服务与汇接点作为硬障碍。
#[allow(clippy::too_many_arguments)]
fn render_arch_edges(
    diagram: &ArchitectureDiagram,
    node_rects: &HashMap<String, Rect>,
    node_group_map: &HashMap<String, String>,
    canvas_w: f64,
    canvas_h: f64,
    theme: DiagramTheme,
    fonts: &mut dyn FontMetrics,
    primitives: &mut Vec<Primitive>,
    placed_texts: &mut Vec<Rect>,
    min_font_px: &mut f64,
) {
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut nodes: Vec<RouteNode> = Vec::new();
    let ids = diagram
        .groups
        .iter()
        .map(|g| (g.id.as_str(), true))
        .chain(diagram.services.iter().map(|s| (s.id.as_str(), false)))
        .chain(diagram.junctions.iter().map(|j| (j.id.as_str(), false)));
    for (id, container) in ids {
        if index.contains_key(id) {
            continue;
        }
        if let Some(&rect) = node_rects.get(id) {
            index.insert(id, nodes.len());
            nodes.push(RouteNode {
                rect,
                shape: Shape::Rounded,
                container,
                header: if container { GROUP_HEADER_H } else { 0.0 },
            });
        }
    }
    let resolve = |id: &str, use_group: bool| -> Option<usize> {
        if use_group
            && let Some(group) = node_group_map.get(id)
            && let Some(&node) = index.get(group.as_str())
        {
            return Some(node);
        }
        index.get(id).copied()
    };
    let side = |port: ArchitecturePort| match port {
        ArchitecturePort::Left => PortSide::Left,
        ArchitecturePort::Right => PortSide::Right,
        ArchitecturePort::Top => PortSide::Top,
        ArchitecturePort::Bottom => PortSide::Bottom,
    };
    let edges: Vec<CardEdge> = diagram
        .edges
        .iter()
        .enumerate()
        .filter_map(|(edge_idx, edge)| {
            let from = resolve(&edge.from, edge.from_group)?;
            let to = resolve(&edge.to, edge.to_group)?;
            let (start, end) = match edge.arrow {
                ArchitectureArrow::None => (Marker::None, Marker::None),
                ArchitectureArrow::Forward => (Marker::None, Marker::Arrow),
                ArchitectureArrow::Backward => (Marker::Arrow, Marker::None),
                ArchitectureArrow::Both => (Marker::Arrow, Marker::Arrow),
            };
            Some(CardEdge {
                id: edge_idx,
                from,
                to,
                from_port: PortRule::Fixed(side(edge.from_port)),
                to_port: PortRule::Fixed(side(edge.to_port)),
                label: None,
                source_range: edge.source_range.clone(),
                label_range: None,
                line: EdgeLine::Solid,
                start,
                end,
            })
        })
        .collect();
    route_card_edges(
        primitives,
        placed_texts,
        &nodes,
        &edges,
        (canvas_w, canvas_h),
        10.0,
        theme,
        fonts,
        min_font_px,
    );
}
