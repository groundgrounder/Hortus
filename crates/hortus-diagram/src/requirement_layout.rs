//! Mermaid `requirementDiagram`（需求追踪图）响应式布局引擎。

use crate::chart_layout::{
    balanced_rows, bounding_rect, count_overlaps, fit_text, make_hit_region, primitives_overflow_x,
    push_centered_multiline, push_centered_runs, push_clamped_edge_label, push_runs,
    record_text_boxes, unique_hit_id, wrap_multiline,
};
use crate::requirement::{
    RequirementDiagram, RequirementElement, RequirementItem, RequirementKind, RequirementRelKind,
    RequirementRisk,
};
use crate::shape::outline as shape_outline;
use crate::text::{Style, TextLayout, translate};
use crate::theme::{Accent, CARD_STROKE_WIDTH, DiagramTheme, EDGE_CORNER_RADIUS, EDGE_WIDTH};
use crate::{
    EdgeLine, FontMetrics, LayoutError, LayoutOptions, Marker, Metrics, Point, Primitive, Rect,
    Scene, Shape,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::time::Instant;

const SIDE: f64 = 24.0;
const TITLE_SIZE: f64 = 16.5;
const TITLE_LINE_H: f64 = 22.0;
const STEREO_SIZE: f64 = 10.4;
const NAME_SIZE: f64 = 13.4;
const NAME_LINE_H: f64 = 18.0;
const BODY_SIZE: f64 = 11.6;
const BODY_LINE_H: f64 = 16.2;
const BADGE_SIZE: f64 = 10.0;
const BADGE_H: f64 = 18.0;
const MIN_CARD_W: f64 = 200.0;
const COL_GAP: f64 = 18.0;

enum ReqNode<'a> {
    Req(&'a RequirementItem),
    Elem(&'a RequirementElement),
}

impl<'a> ReqNode<'a> {
    fn name(&self) -> &'a str {
        match self {
            Self::Req(r) => &r.name,
            Self::Elem(e) => &e.name,
        }
    }

    fn source_range(&self) -> Range<usize> {
        match self {
            Self::Req(r) => r.source_range.clone(),
            Self::Elem(e) => e.source_range.clone(),
        }
    }

    fn accent(&self) -> Accent {
        match self {
            Self::Req(r) => match r.kind {
                RequirementKind::DesignConstraint => Accent::Indigo,
                RequirementKind::PerformanceRequirement => Accent::Amber,
                _ => Accent::Blue,
            },
            Self::Elem(_) => Accent::Teal,
        }
    }

    fn stereotype(&self) -> &'static str {
        match self {
            Self::Req(r) => r.kind.stereotype(),
            Self::Elem(_) => "«Element»",
        }
    }
}

struct PreparedCard<'a> {
    node: ReqNode<'a>,
    accent: Accent,
    header_h: f64,
    name_layout: TextLayout,
    risk_badge: Option<(RequirementRisk, f64)>,
    body_lines: Vec<TextLayout>,
    total_h: f64,
}

pub fn layout_requirement(
    diagram: &RequirementDiagram,
    options: &LayoutOptions,
    fonts: &mut dyn FontMetrics,
) -> Result<Scene, LayoutError> {
    let started = Instant::now();
    if !options.width.is_finite() || options.width < 120.0 {
        return Err(LayoutError(
            "Width must be a finite value of at least 120px".into(),
        ));
    }
    if diagram.requirements.is_empty() && diagram.elements.is_empty() {
        return Err(LayoutError(
            "Requirement diagram has no requirements or elements".into(),
        ));
    }

    let theme = DiagramTheme::new(options.theme);
    let width = options.width;
    let side = if width < 220.0 { 10.0 } else { SIDE };
    let has_rels = !diagram.relations.is_empty();
    let side_gutter = if has_rels && width >= 360.0 {
        14.0
    } else {
        0.0
    };
    let content_x = side + side_gutter;
    let inner_w = (width - 2.0 * content_x).max(72.0);

    // 1. 汇总全部节点并按关系做迭代拓扑分层（自动破环）
    let mut nodes: Vec<ReqNode<'_>> = Vec::new();
    for req in &diagram.requirements {
        nodes.push(ReqNode::Req(req));
    }
    for el in &diagram.elements {
        nodes.push(ReqNode::Elem(el));
    }
    let name_to_idx: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.name(), i))
        .collect();

    let layers = assign_layers(&nodes, diagram, &name_to_idx);

    let mut primitives = Vec::new();
    let mut hit_regions = Vec::new();
    let mut placed_texts: Vec<Rect> = Vec::new();
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut card_rects: HashMap<String, (Rect, usize)> = HashMap::new(); // name -> (rect, visual_row)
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

    let col_gap = if inner_w < 260.0 { 8.0 } else { COL_GAP };
    let max_cols = ((inner_w + col_gap) / (MIN_CARD_W + col_gap))
        .floor()
        .max(1.0) as usize;
    let row_gap = if has_rels {
        if width < 320.0 { 40.0 } else { 70.0 }
    } else {
        16.0
    };

    // 将每一拓扑层拆分为适配宽度的视觉行
    let mut visual_rows: Vec<Vec<usize>> = Vec::new();
    for layer in layers {
        let counts = balanced_rows(layer.len(), max_cols);
        let mut cursor = 0;
        for c in counts {
            visual_rows.push(layer[cursor..cursor + c].to_vec());
            cursor += c;
        }
    }

    let mut max_row_cols = 1usize;
    for (row_idx, row_nodes) in visual_rows.iter().enumerate() {
        let count = row_nodes.len();
        max_row_cols = max_row_cols.max(count);
        let card_w = ((inner_w - col_gap * count.saturating_sub(1) as f64) / count as f64)
            .clamp(60.0, 340.0);
        let total_row_w = card_w * count as f64 + col_gap * count.saturating_sub(1) as f64;
        let row_x = content_x + ((inner_w - total_row_w) / 2.0).max(0.0);

        let prepared: Vec<PreparedCard<'_>> = row_nodes
            .iter()
            .map(|&idx| prepare_card(&nodes[idx], card_w, theme, fonts, &mut min_font_px))
            .collect();
        let row_h = prepared.iter().map(|c| c.total_h).fold(0.0_f64, f64::max);

        for (local_i, card) in prepared.into_iter().enumerate() {
            let cx = row_x + local_i as f64 * (card_w + col_gap);
            let rect = Rect {
                x: cx,
                y,
                width: card_w,
                height: row_h,
            };
            let name = card.node.name().to_owned();
            render_card(
                card,
                rect,
                theme,
                fonts,
                &mut primitives,
                &mut hit_regions,
                &mut placed_texts,
                &mut used_ids,
                &mut min_font_px,
            );
            card_rects.insert(name, (rect, row_idx));
            card_obstacles.push(rect);
        }

        y += row_h;
        if row_idx + 1 < visual_rows.len() {
            y += row_gap;
        }
    }

    let height = y + side;

    // 绘制需求追踪关系与圆角胶囊标签
    render_relations(
        diagram,
        &card_rects,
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
            columns: max_row_cols,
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
            diagram_kind: "requirement".into(),
        },
    })
}

fn assign_layers(
    nodes: &[ReqNode<'_>],
    diagram: &RequirementDiagram,
    name_to_idx: &HashMap<&str, usize>,
) -> Vec<Vec<usize>> {
    let n = nodes.len();
    let mut adj = vec![Vec::new(); n];
    let mut indeg = vec![0usize; n];
    for rel in &diagram.relations {
        let (Some(&a), Some(&b)) = (
            name_to_idx.get(rel.from.as_str()),
            name_to_idx.get(rel.to.as_str()),
        ) else {
            continue;
        };
        if a == b {
            continue;
        }
        let (u, v) = if rel.reversed { (b, a) } else { (a, b) };
        adj[u].push(v);
        indeg[v] += 1;
    }

    let mut layer = vec![0usize; n];
    let mut queue: VecDeque<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
    let mut visited = vec![false; n];
    let mut order = Vec::with_capacity(n);

    while order.len() < n {
        if queue.is_empty() {
            // 破环：选取最小未访问节点
            if let Some(next) = (0..n).find(|&i| !visited[i]) {
                queue.push_back(next);
            } else {
                break;
            }
        }
        while let Some(u) = queue.pop_front() {
            if visited[u] {
                continue;
            }
            visited[u] = true;
            order.push(u);
            for &v in &adj[u] {
                if !visited[v] {
                    layer[v] = layer[v].max(layer[u] + 1);
                    indeg[v] = indeg[v].saturating_sub(1);
                    if indeg[v] == 0 {
                        queue.push_back(v);
                    }
                }
            }
        }
    }

    // 无关系时，需求置上层、元素置下层以保持工程规范层次感
    if diagram.relations.is_empty()
        && !diagram.requirements.is_empty()
        && !diagram.elements.is_empty()
    {
        for (i, node) in nodes.iter().enumerate() {
            if matches!(node, ReqNode::Elem(_)) {
                layer[i] = 1;
            }
        }
    }

    let max_layer = layer.iter().copied().max().unwrap_or(0);
    let mut buckets = vec![Vec::new(); max_layer + 1];
    for (i, &l) in layer.iter().enumerate() {
        buckets[l].push(i);
    }
    buckets.into_iter().filter(|b| !b.is_empty()).collect()
}

fn prepare_card<'a>(
    node: &ReqNode<'a>,
    card_w: f64,
    theme: DiagramTheme,
    fonts: &mut dyn FontMetrics,
    min_font_px: &mut f64,
) -> PreparedCard<'a> {
    let accent = node.accent();
    let pad_x = if card_w < 140.0 { 8.0 } else { 12.0 };
    let text_w = (card_w - pad_x * 2.0).max(24.0);

    let risk_badge = match node {
        ReqNode::Req(r) => r.risk.map(|risk| {
            let m = fonts.measure(risk.label(), BADGE_SIZE, 600);
            (risk, (m.width + 12.0).min(text_w * 0.48))
        }),
        ReqNode::Elem(_) => None,
    };

    let display_name = crate::wikilink::display(node.name());
    let name_size = if card_w < 140.0 { 11.8 } else { NAME_SIZE };
    let name_line_h = if card_w < 140.0 { 15.8 } else { NAME_LINE_H };
    let name_layout = wrap_multiline(
        &display_name,
        Style {
            size: name_size,
            weight: 600,
            color: theme.text,
        },
        text_w,
        name_line_h,
        fonts,
    );
    *min_font_px = (*min_font_px).min(name_size);

    let header_h = 8.0 + 16.0 + 4.0 + name_layout.height + 8.0;

    let mut body_lines = Vec::new();
    let body_size = if card_w < 140.0 { 10.6 } else { BODY_SIZE };
    let body_line_h = if card_w < 140.0 { 14.4 } else { BODY_LINE_H };
    let mut push_field = |prefix: &str, val: &str, color: crate::Color| {
        let content = format!("{prefix}: {val}");
        let laid = wrap_multiline(
            &content,
            Style {
                size: body_size,
                weight: 400,
                color,
            },
            text_w,
            body_line_h,
            fonts,
        );
        body_lines.push(laid);
        *min_font_px = (*min_font_px).min(body_size);
    };

    match node {
        ReqNode::Req(r) => {
            if let Some(id) = &r.id {
                push_field("ID", id, theme.text_secondary);
            }
            if let Some(text) = &r.text {
                push_field("Text", text, theme.text);
            }
            if let Some(vm) = r.verify_method {
                push_field("Verify", vm.label(), theme.text_secondary);
            }
        }
        ReqNode::Elem(e) => {
            if let Some(ty) = &e.element_type {
                push_field("Type", ty, theme.text_secondary);
            }
            if let Some(doc) = &e.doc_ref {
                push_field("DocRef", doc, theme.text_muted);
            }
        }
    }

    let body_h: f64 = if body_lines.is_empty() {
        10.0
    } else {
        10.0 + body_lines.iter().map(|l| l.height).sum::<f64>()
            + 5.0 * body_lines.len().saturating_sub(1) as f64
            + 10.0
    };

    PreparedCard {
        node: match node {
            ReqNode::Req(r) => ReqNode::Req(r),
            ReqNode::Elem(e) => ReqNode::Elem(e),
        },
        accent,
        header_h,
        name_layout,
        risk_badge,
        body_lines,
        total_h: header_h + body_h,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_card(
    mut card: PreparedCard<'_>,
    rect: Rect,
    theme: DiagramTheme,
    fonts: &mut dyn FontMetrics,
    primitives: &mut Vec<Primitive>,
    hit_regions: &mut Vec<crate::HitRegion>,
    placed_texts: &mut Vec<Rect>,
    used_ids: &mut HashSet<String>,
    min_font_px: &mut f64,
) {
    let style = theme.accent_card(card.accent);
    theme.push_card_shadow(primitives, rect, Shape::Rounded);
    let outline = shape_outline(Shape::Rounded, rect);
    primitives.push(Primitive::GraphShape {
        rect: bounding_rect(&outline),
        shape: Shape::Rounded,
        outline,
        details: Vec::new(),
        fill: style.fill,
        stroke: style.stroke,
        stroke_width: CARD_STROKE_WIDTH,
    });
    DiagramTheme::push_card_header_band(
        primitives,
        rect,
        card.header_h,
        style.header_fill,
        style.divider,
    );

    let pad_x = if rect.width < 140.0 { 8.0 } else { 12.0 };
    let mut stereo_max_w = (rect.width - pad_x * 2.0).max(16.0);

    // 风险语义微徽章（右对齐在表头首行）
    if let Some((risk, badge_w)) = card.risk_badge
        && rect.width >= 110.0
        && badge_w >= 26.0
    {
        let badge_accent = match risk {
            RequirementRisk::High => Accent::Rose,
            RequirementRisk::Medium => Accent::Amber,
            RequirementRisk::Low => Accent::Emerald,
        };
        let b_style = theme.badge(badge_accent);
        let badge_rect = Rect {
            x: rect.x + rect.width - pad_x - badge_w,
            y: rect.y + 7.0,
            width: badge_w,
            height: BADGE_H,
        };
        DiagramTheme::push_badge(primitives, badge_rect, BADGE_H / 2.0, b_style);
        let fitted = fit_text(
            risk.label(),
            BADGE_SIZE,
            600,
            (badge_w - 8.0).max(10.0),
            fonts,
        );
        if fitted.width > 0.0 {
            let start_idx = primitives.len();
            push_centered_runs(
                primitives,
                fitted,
                badge_rect.x + badge_rect.width / 2.0,
                badge_rect.y + badge_rect.height * 0.5 + BADGE_SIZE * 0.34,
                Style {
                    size: BADGE_SIZE,
                    weight: 600,
                    color: b_style.text,
                },
            );
            record_text_boxes(primitives, start_idx, placed_texts);
            *min_font_px = (*min_font_px).min(BADGE_SIZE);
        }
        stereo_max_w = (stereo_max_w - badge_w - 6.0).max(12.0);
    }

    // 表头构造型
    let stereo_m = fit_text(
        card.node.stereotype(),
        STEREO_SIZE,
        600,
        stereo_max_w,
        fonts,
    );
    if stereo_m.width > 0.0 {
        let start_idx = primitives.len();
        push_runs(
            primitives,
            stereo_m.runs,
            rect.x + pad_x,
            rect.y + 8.0 + STEREO_SIZE * 0.95,
            STEREO_SIZE,
            600,
            theme.accent_ink(card.accent),
        );
        record_text_boxes(primitives, start_idx, placed_texts);
        *min_font_px = (*min_font_px).min(STEREO_SIZE);
    }

    // 表头名称
    let start_idx = primitives.len();
    translate(
        &mut card.name_layout.primitives,
        rect.x + pad_x,
        rect.y + 28.0,
    );
    primitives.extend(card.name_layout.primitives);
    record_text_boxes(primitives, start_idx, placed_texts);

    // 正文字段
    let mut by = rect.y + card.header_h + 10.0;
    for mut line_layout in card.body_lines {
        let h = line_layout.height;
        let s_idx = primitives.len();
        translate(&mut line_layout.primitives, rect.x + pad_x, by);
        primitives.extend(line_layout.primitives);
        record_text_boxes(primitives, s_idx, placed_texts);
        by += h + 5.0;
    }

    let node_id = unique_hit_id(used_ids, card.node.name());
    hit_regions.push(make_hit_region(
        node_id,
        card.node.name(),
        rect,
        card.node.source_range(),
    ));
}

#[allow(clippy::too_many_arguments)]
fn render_relations(
    diagram: &RequirementDiagram,
    card_rects: &HashMap<String, (Rect, usize)>,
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
    // 统计各卡片的出入边数量以均分连接端口 X
    let mut out_counts: HashMap<&str, usize> = HashMap::new();
    let mut in_counts: HashMap<&str, usize> = HashMap::new();
    for rel in &diagram.relations {
        *out_counts.entry(rel.from.as_str()).or_insert(0) += 1;
        *in_counts.entry(rel.to.as_str()).or_insert(0) += 1;
    }
    let mut out_seen: HashMap<&str, usize> = HashMap::new();
    let mut in_seen: HashMap<&str, usize> = HashMap::new();
    let mut pending_labels: Vec<(usize, &'static str, Point)> = Vec::new();

    for (edge_idx, rel) in diagram.relations.iter().enumerate() {
        let (Some(&(r1, row1)), Some(&(r2, row2))) = (
            card_rects.get(rel.from.as_str()),
            card_rects.get(rel.to.as_str()),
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

        let x1 = port_x(r1, oi, oc);
        let x2 = port_x(r2, ii, ic);
        let stagger = ((edge_idx % 3) as f64 - 1.0) * 14.0;

        let (points, anchor) = if row1 == row2 {
            let y1 = r1.y + r1.height;
            let y2 = r2.y + r2.height;
            let chan_y = (y1.max(y2) + 18.0 + (edge_idx % 2) as f64 * 12.0).min(canvas_h - pad);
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
        } else if row1.abs_diff(row2) > 1 && canvas_w >= 360.0 {
            // 跨多层连线：先垂直步入清晰行间通道，再沿外侧安全通道绕行，绝不横穿同行或中间行卡片
            let go_right = x1 >= canvas_w / 2.0;
            let gutter_x = if go_right {
                canvas_w - pad - 4.0 - (edge_idx % 2) as f64 * 5.0
            } else {
                pad + 4.0 + (edge_idx % 2) as f64 * 5.0
            };
            let going_down = r1.y < r2.y;
            let (p1, c1_y, c2_y, p2) = if going_down {
                (
                    Point {
                        x: x1,
                        y: r1.y + r1.height,
                    },
                    r1.y + r1.height + 14.0 + (edge_idx % 2) as f64 * 6.0,
                    r2.y - 14.0 - (edge_idx % 2) as f64 * 6.0,
                    Point { x: x2, y: r2.y },
                )
            } else {
                (
                    Point { x: x1, y: r1.y },
                    r1.y - 14.0 - (edge_idx % 2) as f64 * 6.0,
                    r2.y + r2.height + 14.0 + (edge_idx % 2) as f64 * 6.0,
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
                    x: gutter_x,
                    y: (c1_y + c2_y) / 2.0,
                },
            )
        } else if r1.y + r1.height < r2.y {
            let p1 = Point {
                x: x1,
                y: r1.y + r1.height,
            };
            let p2 = Point { x: x2, y: r2.y };
            let mid_y =
                ((p1.y + p2.y) / 2.0 + stagger).clamp(p1.y + 14.0, (p2.y - 14.0).max(p1.y + 14.0));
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
        } else {
            let p1 = Point { x: x1, y: r1.y };
            let p2 = Point {
                x: x2,
                y: r2.y + r2.height,
            };
            let mid_y =
                ((p1.y + p2.y) / 2.0 + stagger).clamp(p2.y + 14.0, (p1.y - 14.0).max(p2.y + 14.0));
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
        };

        let clamped: Vec<Point> = points
            .into_iter()
            .map(|pt| Point {
                x: pt.x.clamp(pad, (canvas_w - pad).max(pad)),
                y: pt.y.clamp(pad, (canvas_h - pad).max(pad)),
            })
            .collect();

        let line = match rel.kind {
            RequirementRelKind::Traces
            | RequirementRelKind::Derives
            | RequirementRelKind::Verifies => EdgeLine::Dotted,
            _ => EdgeLine::Solid,
        };
        let (start_m, end_m) = if rel.reversed {
            (Marker::Arrow, Marker::None)
        } else {
            (Marker::None, Marker::Arrow)
        };

        primitives.push(Primitive::GraphPath {
            edge_id: edge_idx,
            corner_radius: EDGE_CORNER_RADIUS,
            points: clamped,
            source_range: rel.source_range.clone(),
            label_range: Some(rel.source_range.clone()),
            line,
            start: start_m,
            end: end_m,
            color: theme.edge,
            width: EDGE_WIDTH,
        });

        pending_labels.push((edge_idx, rel.kind.label(), anchor));
    }

    // 所有连线绘完后再统一绘制胶囊标签，防止后画连线压盖前画胶囊。
    for (edge_idx, label, anchor) in pending_labels {
        push_clamped_edge_label(
            primitives,
            placed_texts,
            obstacles,
            edge_idx,
            label,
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
