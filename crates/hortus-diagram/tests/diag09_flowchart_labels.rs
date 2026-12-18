//! DIAG-09 专项回归：复杂 TB/BT 流程图边标签防重叠/防遮箭头/归属清晰、
//! 长英文与代码标识符单行展宽与防孤儿尾字智能断词、以及窄宽多端口路由分布。

use hortus_diagram::{
    DeterministicMetrics, Diagram, FontMetrics, LayoutOptions, Marker, Point, Primitive, Rect,
    Scene, SystemFonts, Theme, layout_graph, parse_diagram,
};
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

const DENSE_LABELED: &str =
    include_str!("../../../fixtures/mermaid/flowchart/dense-labeled-identifiers.mmd");
const NARROW_FANOUT: &str =
    include_str!("../../../fixtures/mermaid/flowchart/narrow-port-fanout.mmd");
const RESEARCH: &str = include_str!("../../../fixtures/mermaid/flowchart/research.mmd");

const DIAG09_WIDTHS: [f64; 8] = [160.0, 240.0, 360.0, 480.0, 700.0, 760.0, 900.0, 1100.0];
const THEMES: [Theme; 2] = [Theme::Light, Theme::Dark];

struct EdgeRoute {
    edge: usize,
    points: Vec<Point>,
    start: Marker,
    end: Marker,
}

fn render_flowchart(source: &str, width: f64, theme: Theme, fonts: &mut dyn FontMetrics) -> Scene {
    let Diagram::Graph(graph) =
        parse_diagram(source).unwrap_or_else(|e| panic!("parse failed: {e}"))
    else {
        panic!("expected flowchart Graph");
    };
    layout_graph(
        &graph,
        &LayoutOptions {
            width,
            theme,
            ..LayoutOptions::default()
        },
        fonts,
    )
    .unwrap()
    .scene
}

fn edge_routes(scene: &Scene) -> Vec<EdgeRoute> {
    scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::GraphPath {
                edge_id,
                points,
                start,
                end,
                ..
            } if points.len() >= 2 => Some(EdgeRoute {
                edge: *edge_id,
                points: points.clone(),
                start: *start,
                end: *end,
            }),
            _ => None,
        })
        .collect()
}

fn label_pills(scene: &Scene) -> Vec<(usize, Rect)> {
    scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::LabelBackground { edge_id, rect, .. } => Some((*edge_id, *rect)),
            _ => None,
        })
        .collect()
}

/// 节点卡片内按行聚合后的文本列表（按基线 y 升序排列）。
fn node_text_lines(scene: &Scene, node_id: &str) -> Vec<String> {
    let hit = scene
        .hit_regions
        .iter()
        .find(|h| h.node_id == node_id)
        .unwrap_or_else(|| panic!("missing node {node_id}"));
    let mut spans: Vec<(f64, f64, &str)> = scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Text(t)
                if t.baseline.x >= hit.rect.x - 1.0
                    && t.baseline.x <= hit.rect.x + hit.rect.width + 1.0
                    && t.baseline.y >= hit.rect.y - 1.0
                    && t.baseline.y <= hit.rect.y + hit.rect.height + 2.0 =>
            {
                Some((t.baseline.y, t.baseline.x, t.text.as_str()))
            }
            _ => None,
        })
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut lines: Vec<(f64, String)> = Vec::new();
    for (y, _, text) in spans {
        if let Some((last_y, line)) = lines.last_mut()
            && (y - *last_y).abs() < 2.0
        {
            line.push_str(text);
        } else {
            lines.push((y, text.to_string()));
        }
    }
    lines.into_iter().map(|(_, s)| s).collect()
}

fn rect_distance(a: Rect, b: Rect) -> f64 {
    let dx = (a.x - (b.x + b.width)).max(b.x - (a.x + a.width)).max(0.0);
    let dy = (a.y - (b.y + b.height))
        .max(b.y - (a.y + a.height))
        .max(0.0);
    dx.hypot(dy)
}

fn marker_clearance(point: Option<&Point>, next: Option<&Point>) -> Option<Rect> {
    let (point, next) = (point?, next?);
    let dx = point.x - next.x;
    let dy = point.y - next.y;
    let length = dx.hypot(dy);
    if length < 0.001 {
        return None;
    }
    let back = Point {
        x: point.x - 9.0 * dx / length,
        y: point.y - 9.0 * dy / length,
    };
    let side = Point {
        x: -dy / length * 4.0,
        y: dx / length * 4.0,
    };
    let vertices = [
        *point,
        Point {
            x: back.x + side.x,
            y: back.y + side.y,
        },
        Point {
            x: back.x - side.x,
            y: back.y - side.y,
        },
    ];
    let min_x = vertices.iter().map(|p| p.x).fold(f64::MAX, f64::min);
    let max_x = vertices.iter().map(|p| p.x).fold(f64::MIN, f64::max);
    let min_y = vertices.iter().map(|p| p.y).fold(f64::MAX, f64::min);
    let max_y = vertices.iter().map(|p| p.y).fold(f64::MIN, f64::max);
    Some(Rect {
        x: min_x,
        y: min_y,
        width: max_x - min_x,
        height: max_y - min_y,
    })
}

fn shrink(rect: Rect, by: f64) -> Rect {
    Rect {
        x: rect.x + by,
        y: rect.y + by,
        width: (rect.width - 2.0 * by).max(0.0),
        height: (rect.height - 2.0 * by).max(0.0),
    }
}

fn segment_hits(a: Point, b: Point, rect: Rect) -> bool {
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return false;
    }
    if (a.x - b.x).abs() < 0.01 {
        a.x > rect.x
            && a.x < rect.x + rect.width
            && a.y.min(b.y) < rect.y + rect.height
            && a.y.max(b.y) > rect.y
    } else {
        a.y > rect.y
            && a.y < rect.y + rect.height
            && a.x.min(b.x) < rect.x + rect.width
            && a.x.max(b.x) > rect.x
    }
}

fn shortest_connector(rect: Rect, points: &[Point]) -> Option<(Point, Point, f64)> {
    let mut best: Option<(Point, Point, f64)> = None;
    for pair in points.windows(2) {
        let (sx0, sx1) = (pair[0].x.min(pair[1].x), pair[0].x.max(pair[1].x));
        let (sy0, sy1) = (pair[0].y.min(pair[1].y), pair[0].y.max(pair[1].y));
        let (rx0, rx1) = (rect.x, rect.x + rect.width);
        let (ry0, ry1) = (rect.y, rect.y + rect.height);
        let (px, qx) = if rx1 < sx0 {
            (rx1, sx0)
        } else if sx1 < rx0 {
            (rx0, sx1)
        } else {
            let m = (rx0.max(sx0) + rx1.min(sx1)) * 0.5;
            (m, m)
        };
        let (py, qy) = if ry1 < sy0 {
            (ry1, sy0)
        } else if sy1 < ry0 {
            (ry0, sy1)
        } else {
            let m = (ry0.max(sy0) + ry1.min(sy1)) * 0.5;
            (m, m)
        };
        let p = Point { x: px, y: py };
        let q = Point { x: qx, y: qy };
        let dist = (px - qx).hypot(py - qy);
        if best.is_none_or(|(_, _, old)| dist < old) {
            best = Some((p, q, dist));
        }
    }
    best
}

fn orient(a: Point, b: Point, c: Point) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn on_segment(a: Point, b: Point, p: Point) -> bool {
    p.x >= a.x.min(b.x) - 1e-6
        && p.x <= a.x.max(b.x) + 1e-6
        && p.y >= a.y.min(b.y) - 1e-6
        && p.y <= a.y.max(b.y) + 1e-6
}

fn segments_intersect(a0: Point, a1: Point, b0: Point, b1: Point) -> bool {
    if a0.x.max(a1.x) < b0.x.min(b1.x) - 1e-6
        || b0.x.max(b1.x) < a0.x.min(a1.x) - 1e-6
        || a0.y.max(a1.y) < b0.y.min(b1.y) - 1e-6
        || b0.y.max(b1.y) < a0.y.min(a1.y) - 1e-6
    {
        return false;
    }
    let o1 = orient(a0, a1, b0);
    let o2 = orient(a0, a1, b1);
    let o3 = orient(b0, b1, a0);
    let o4 = orient(b0, b1, a1);
    let eps = 1e-6;
    if (o1 > eps && o2 < -eps || o1 < -eps && o2 > eps)
        && (o3 > eps && o4 < -eps || o3 < -eps && o4 > eps)
    {
        return true;
    }
    (o1.abs() <= eps && on_segment(a0, a1, b0))
        || (o2.abs() <= eps && on_segment(a0, a1, b1))
        || (o3.abs() <= eps && on_segment(b0, b1, a0))
        || (o4.abs() <= eps && on_segment(b0, b1, a1))
}

fn segment_hits_rect_interior(a: Point, b: Point, rect: Rect) -> bool {
    let x0 = rect.x + 0.5;
    let y0 = rect.y + 0.5;
    let x1 = rect.x + rect.width - 0.5;
    let y1 = rect.y + rect.height - 0.5;
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;
    for (p, q) in [
        (-dx, a.x - x0),
        (dx, x1 - a.x),
        (-dy, a.y - y0),
        (dy, y1 - a.y),
    ] {
        if p.abs() < 1e-9 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return false;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return false;
                }
                t1 = t1.min(t);
            }
        }
    }
    t0 <= t1
}

fn attribution_clear(rect: Rect, owner: usize, routes: &[EdgeRoute], cards: &[Rect]) -> bool {
    let Some((p_rect, p_seg, dist)) = routes
        .iter()
        .filter(|r| r.edge == owner)
        .filter_map(|r| shortest_connector(rect, &r.points))
        .min_by(|a, b| a.2.total_cmp(&b.2))
    else {
        return true;
    };
    if dist <= 0.5 {
        return true;
    }
    let trim = (0.25 / dist).min(0.4);
    let end = Point {
        x: p_seg.x + (p_rect.x - p_seg.x) * trim,
        y: p_seg.y + (p_rect.y - p_seg.y) * trim,
    };
    let start = Point {
        x: p_rect.x + (p_seg.x - p_rect.x) * trim,
        y: p_rect.y + (p_seg.y - p_rect.y) * trim,
    };
    for route in routes {
        if route.edge == owner {
            continue;
        }
        if route
            .points
            .windows(2)
            .any(|pair| segments_intersect(start, end, pair[0], pair[1]))
        {
            return false;
        }
    }
    !cards
        .iter()
        .any(|card| segment_hits_rect_interior(start, end, *card))
}

fn contains_point(rect: Rect, point: Point, tol: f64) -> bool {
    point.x >= rect.x - tol
        && point.x <= rect.x + rect.width + tol
        && point.y >= rect.y - tol
        && point.y <= rect.y + rect.height + tol
}

fn check_dense_scene_geometry(scene: &Scene, context: &str, check_strict_labels: bool) {
    assert!(!scene.metrics.horizontal_overflow, "{context}: overflow");
    assert_eq!(scene.metrics.node_overlaps, 0, "{context}: node overlaps");
    let routes = edge_routes(scene);
    let pills = label_pills(scene);
    let cards: Vec<Rect> = scene.hit_regions.iter().map(|h| h.rect).collect();

    // 画布边界与零穿卡检查。
    for route in &routes {
        for pt in &route.points {
            assert!(
                pt.x.is_finite()
                    && pt.y.is_finite()
                    && pt.x >= -0.5
                    && pt.y >= -0.5
                    && pt.x <= scene.width + 0.5
                    && pt.y <= scene.height + 0.5,
                "{context}: edge {} out of canvas: {pt:?}",
                route.edge
            );
        }
        let first = route.points[0];
        let last = *route.points.last().unwrap();
        for card in &cards {
            if contains_point(*card, first, 1.5) || contains_point(*card, last, 1.5) {
                continue;
            }
            assert!(
                !route.points.windows(2).any(|pair| segment_hits(
                    pair[0],
                    pair[1],
                    shrink(*card, 1.0)
                )),
                "{context}: edge {} crosses card {card:?}",
                route.edge
            );
        }
    }

    if !check_strict_labels {
        return;
    }

    // 收集全部箭头三角形外接矩形。
    let mut markers: Vec<(usize, Rect)> = Vec::new();
    for route in &routes {
        if route.start != Marker::None
            && let Some(m) = marker_clearance(route.points.first(), route.points.get(1))
        {
            markers.push((route.edge, m));
        }
        if route.end != Marker::None
            && let Some(m) = marker_clearance(
                route.points.last(),
                route
                    .points
                    .len()
                    .checked_sub(2)
                    .and_then(|i| route.points.get(i)),
            )
        {
            markers.push((route.edge, m));
        }
    }

    // 1. 零标签重叠 & 任意两标签最小外框间距 >= 6.0 px。
    let mut min_gap = f64::INFINITY;
    for (i, (edge_a, rect_a)) in pills.iter().enumerate() {
        for (edge_b, rect_b) in &pills[i + 1..] {
            assert!(
                !shrink(*rect_a, 0.25).intersects(*rect_b),
                "{context}: labels of edges {edge_a} ({rect_a:?}) and {edge_b} ({rect_b:?}) overlap"
            );
            let gap = rect_distance(*rect_a, *rect_b);
            min_gap = min_gap.min(gap);
            assert!(
                gap >= 6.0 - 0.01,
                "{context}: labels of edges {edge_a} ({rect_a:?}) and {edge_b} ({rect_b:?}) too close: {gap:.2}px < 6.0px"
            );
        }
    }

    // 2. 零标签压节点、零压盖任意箭头、零压盖他边、零归属视线穿他边或卡片。
    for (edge_id, rect) in &pills {
        let inner = shrink(*rect, 0.5);
        assert!(
            cards.iter().all(|c| !inner.intersects(*c)),
            "{context}: label of edge {edge_id} {rect:?} hits a card"
        );
        for (marker_edge, marker) in &markers {
            assert!(
                !shrink(*rect, 0.25).intersects(*marker),
                "{context}: label of edge {edge_id} {rect:?} covers marker of edge {marker_edge} {marker:?}"
            );
        }
        for other in &routes {
            if other.edge == *edge_id {
                continue;
            }
            assert!(
                !other.points.windows(2).any(|pair| segment_hits(
                    pair[0],
                    pair[1],
                    shrink(*rect, 1.0)
                )),
                "{context}: label of edge {edge_id} {rect:?} covers path of edge {}",
                other.edge
            );
        }
        assert!(
            attribution_clear(*rect, *edge_id, &routes, &cards),
            "{context}: label of edge {edge_id} {rect:?} has obstructed attribution sightline"
        );
    }

    println!(
        "{context}: {}x{}, {} pills, min_label_gap={min_gap:.2}px",
        scene.width,
        scene.height,
        pills.len()
    );
}

fn check_identifier_wrapping(scene: &Scene, width: f64, context: &str) {
    let identifiers = [
        ("S", "OfflineSampleBufferSource", true),
        ("D", "OfflineFeatureStreamManager", true),
        ("A", "StreamMetricsAggregatorService", true),
        ("C", "checkpoint_shard_manifest_registry", false),
    ];
    for (id, full, is_camel) in identifiers {
        let lines = node_text_lines(scene, id);
        assert!(!lines.is_empty(), "{context}: node {id} missing text");
        assert_eq!(
            lines.concat(),
            full,
            "{context}: node {id} text corrupted: {lines:?}"
        );
        if width >= 480.0 {
            assert_eq!(
                lines.len(),
                1,
                "{context}: node {id} ({full}) must stay single-line at width={width}: {lines:?}"
            );
        } else if lines.len() > 1 {
            let last = lines.last().unwrap();
            let last_alnum = last.chars().filter(|c| c.is_ascii_alphanumeric()).count();
            assert!(
                last_alnum >= 3,
                "{context}: node {id} ({full}) produced orphan tail `{last}`: {lines:?}"
            );
            // 校验词边界断开：CamelCase 不得在单词内部折断，snake_case 优先在 `_` 后断开。
            for pair in lines.windows(2) {
                let prev_last = pair[0].chars().last().unwrap();
                let next_first = pair[1].chars().next().unwrap();
                if is_camel {
                    assert!(
                        !(prev_last.is_ascii_lowercase() && next_first.is_ascii_lowercase()),
                        "{context}: CamelCase {id} split mid-word `{}` | `{}`",
                        pair[0],
                        pair[1]
                    );
                } else {
                    assert!(
                        prev_last == '_',
                        "{context}: snake_case {id} did not break after `_`: `{}` | `{}`",
                        pair[0],
                        pair[1]
                    );
                }
            }
        }
    }
}

/// 校验多入/多出节点同侧端口：全部落在节点轮廓内且按对端坐标有序无反转。
fn check_same_side_ports(scene: &Scene, source: &str, context: &str) {
    let Diagram::Graph(graph) = parse_diagram(source).unwrap() else {
        panic!("expected graph");
    };
    let routes = edge_routes(scene);
    let route_by_id: HashMap<usize, &EdgeRoute> = routes.iter().map(|r| (r.edge, r)).collect();
    let hit_by_id: HashMap<&str, Rect> = scene
        .hit_regions
        .iter()
        .map(|h| (h.node_id.as_str(), h.rect))
        .collect();
    let shape_outline: HashMap<&str, (Rect, Vec<Point>)> = scene
        .hit_regions
        .iter()
        .filter_map(|hit| {
            let outline = scene.primitives.iter().find_map(|p| match p {
                Primitive::GraphShape { rect, outline, .. }
                    if (*rect == hit.rect) && !outline.is_empty() =>
                {
                    Some(outline.clone())
                }
                _ => None,
            })?;
            Some((hit.node_id.as_str(), (hit.rect, outline)))
        })
        .collect();

    // (node_id, side, outgoing) -> Vec<(port_axis_coord, other_center_coord, edge_id, stub_a, stub_b)>
    type PortEntry = (f64, f64, usize, Point, Point);
    let mut side_ports: BTreeMap<(&str, u8, bool), Vec<PortEntry>> = BTreeMap::new();
    for edge in &graph.edges {
        if !edge.visible {
            continue;
        }
        let route = route_by_id[&edge.id];
        let n = route.points.len();
        let from_id = graph.nodes[edge.from].id.as_str();
        let to_id = graph.nodes[edge.to].id.as_str();
        let from_rect = hit_by_id[from_id];
        let to_rect = hit_by_id[to_id];
        for (outgoing, node_id, node_rect, other_rect, port, adj) in [
            (
                true,
                from_id,
                from_rect,
                to_rect,
                route.points[0],
                route.points[1],
            ),
            (
                false,
                to_id,
                to_rect,
                from_rect,
                route.points[n - 1],
                route.points[n - 2],
            ),
        ] {
            // 1. 端口必须落在节点边界包络与真实矢量轮廓上（不越轮廓）。
            assert!(
                contains_point(node_rect, port, 1.0),
                "{context}: port {port:?} of edge {} outside node {node_id} rect {node_rect:?}",
                edge.id
            );
            if let Some((_, outline)) = shape_outline.get(node_id) {
                let min_dist = outline
                    .iter()
                    .zip(outline.iter().cycle().skip(1))
                    .take(outline.len())
                    .map(|(a, b)| point_to_segment_distance(port, *a, *b))
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    min_dist <= 1.5,
                    "{context}: port {port:?} of edge {} detached from {node_id} outline (dist={min_dist:.2})",
                    edge.id
                );
            }
            let dx = adj.x - port.x;
            let dy = adj.y - port.y;
            let side = if dy.abs() > dx.abs() {
                if dy < 0.0 { 0u8 } else { 1u8 } // Top / Bottom
            } else if dx < 0.0 {
                2u8 // Left
            } else {
                3u8 // Right
            };
            let (port_coord, other_coord) = if side < 2 {
                (port.x, other_rect.x + other_rect.width * 0.5)
            } else {
                (port.y, other_rect.y + other_rect.height * 0.5)
            };
            side_ports
                .entry((node_id, side, outgoing))
                .or_default()
                .push((port_coord, other_coord, edge.id, port, adj));
        }
    }

    // 2. 同侧同向多端口：顶/底面按对端 X 单调有序；左/右面首段短段无交叉且端口不重合堆叠。
    for ((node_id, side, outgoing), mut list) in side_ports {
        if list.len() < 2 {
            continue;
        }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        if side < 2 {
            for pair in list.windows(2) {
                if (pair[1].0 - pair[0].0).abs() > 0.5 && (pair[1].1 - pair[0].1).abs() > 1.0 {
                    assert!(
                        pair[0].1 <= pair[1].1 + 1.0,
                        "{context}: inverted top/bottom ports on {node_id} side={side} out={outgoing}: {list:?}"
                    );
                }
            }
        }
        for i in 0..list.len() {
            for j in i + 1..list.len() {
                let (_, _, e1, a0, a1) = list[i];
                let (_, _, e2, b0, b1) = list[j];
                // 不同端口的引出短段不得在端点外交叉。
                if (a0.x - b0.x).hypot(a0.y - b0.y) > 0.5 {
                    assert!(
                        !segments_intersect(a0, a1, b0, b1),
                        "{context}: crossing stubs on {node_id} side={side}: edge {e1} ({a0:?}->{a1:?}) vs edge {e2} ({b0:?}->{b1:?})"
                    );
                }
            }
        }
    }
}

fn point_to_segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len2 = dx * dx + dy * dy;
    if len2 < 1e-9 {
        return (p.x - a.x).hypot(p.y - a.y);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    let proj = Point {
        x: a.x + t * dx,
        y: a.y + t * dy,
    };
    (p.x - proj.x).hypot(p.y - proj.y)
}

#[test]
fn dense_labeled_identifiers_meets_a1_across_all_widths_and_themes() {
    let run_suite = |font_tag: &str, fonts: &mut dyn FontMetrics| {
        for &width in &DIAG09_WIDTHS {
            for theme in THEMES {
                let context = format!("dense-labeled ({font_tag}) w={width} {theme:?}");
                let scene = render_flowchart(DENSE_LABELED, width, theme, fonts);
                check_identifier_wrapping(&scene, width, &context);
                check_dense_scene_geometry(&scene, &context, width >= 360.0);
                if matches!(width as i32, 240 | 360) {
                    check_same_side_ports(&scene, DENSE_LABELED, &context);
                }
            }
        }
    };

    let mut det = DeterministicMetrics;
    run_suite("deterministic", &mut det);
    if let Ok(mut sys) = SystemFonts::new() {
        run_suite("system-fonts", &mut sys);
    }
}

#[test]
fn narrow_port_fanout_and_unbreakable_identifiers_stay_clean() {
    let run_suite = |font_tag: &str, fonts: &mut dyn FontMetrics| {
        for width in [120.0, 160.0, 240.0, 360.0, 480.0, 700.0] {
            for theme in THEMES {
                let context = format!("narrow-fanout ({font_tag}) w={width} {theme:?}");
                let scene = render_flowchart(NARROW_FANOUT, width, theme, fonts);
                check_dense_scene_geometry(&scene, &context, width >= 360.0);
                if matches!(width as i32, 240 | 360) {
                    check_same_side_ports(&scene, NARROW_FANOUT, &context);
                }
                // 校验分隔符路径标识与无分隔符纯小写长词均无 1–2 字符孤儿尾行。
                for (id, full) in [
                    ("Root", "pipeline/batch-scheduler:sync"),
                    ("Retry", "unbreakablelowercasetokenvalue"),
                ] {
                    let lines = node_text_lines(&scene, id);
                    assert_eq!(lines.concat(), full, "{context}: {id} text corrupted");
                    if width >= 480.0 {
                        assert_eq!(
                            lines.len(),
                            1,
                            "{context}: {id} wrapped at {width}: {lines:?}"
                        );
                    } else if lines.len() > 1 {
                        let last_alnum = lines
                            .last()
                            .unwrap()
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric())
                            .count();
                        assert!(
                            last_alnum >= 3,
                            "{context}: {id} produced orphan tail: {lines:?}"
                        );
                    }
                }
            }
        }
    };

    let mut det = DeterministicMetrics;
    run_suite("deterministic", &mut det);
    if let Ok(mut sys) = SystemFonts::new() {
        run_suite("system-fonts", &mut sys);
    }
}

#[test]
fn emergency_grapheme_rebalance_and_cjk_kinsoku_prevent_orphan_tails() {
    // 专门覆盖会触发 1 字符与 2 字符孤儿尾行的无分隔符词长以及 CJK 行首尾禁则。
    let source = concat!(
        "flowchart TB\n",
        "  A[abcdefghijklmnopqrstuvwx] --> B[abcdefghijklmnopqrstuvw]\n",
        "  B --> C[配置校验（示例）与状态检查？]\n",
        "  A --> C\n",
    );
    let mut det = DeterministicMetrics;
    for width in [160.0, 240.0] {
        let scene = render_flowchart(source, width, Theme::Light, &mut det);
        assert!(!scene.metrics.horizontal_overflow, "w={width}: overflow");
        for id in ["A", "B"] {
            let lines = node_text_lines(&scene, id);
            if lines.len() > 1 {
                let tail = lines.last().unwrap();
                let count = tail.chars().filter(|c| c.is_ascii_alphanumeric()).count();
                assert!(
                    count >= 3,
                    "w={width}: {id} emergency wrap produced orphan `{tail}`: {lines:?}"
                );
            }
        }
        let c_lines = node_text_lines(&scene, "C");
        for line in &c_lines {
            assert!(
                !line.starts_with(['？', '）', '，', '。']),
                "w={width}: CJK forbidden start in {c_lines:?}"
            );
            assert!(
                !line.ends_with(['（', '「']),
                "w={width}: CJK forbidden end in {c_lines:?}"
            );
        }
    }
}

#[test]
fn sparse_rank_gaps_stay_compact_and_research_contract_holds() {
    let mut det = DeterministicMetrics;
    // research.mmd 每对相邻层至多 1 条带标签边，必须维持原紧凑层距与侧置标签契约。
    let research = render_flowchart(RESEARCH, 700.0, Theme::Light, &mut det);
    assert_eq!((research.width, research.height), (700.0, 644.0));
    let by_id: HashMap<&str, Rect> = research
        .hit_regions
        .iter()
        .map(|h| (h.node_id.as_str(), h.rect))
        .collect();
    for pair in ["A", "B", "C", "D", "E", "F", "G", "H", "J"].windows(2) {
        let gap = by_id[pair[1]].y - (by_id[pair[0]].y + by_id[pair[0]].height);
        assert!(
            (gap - 28.0).abs() < 0.01,
            "research gap {}->{} changed to {gap:.2} (expected 28.0)",
            pair[0],
            pair[1]
        );
    }

    // dense-labeled-identifiers.mmd 尾部单标签稀疏层隙 A -> O 保持紧凑，
    // 而中段 6 标签密集层隙（P/C -> W/D）按需显著增高。
    let dense = render_flowchart(DENSE_LABELED, 700.0, Theme::Light, &mut det);
    let dense_by_id: HashMap<&str, Rect> = dense
        .hit_regions
        .iter()
        .map(|h| (h.node_id.as_str(), h.rect))
        .collect();
    let sparse_gap = dense_by_id["O"].y - (dense_by_id["A"].y + dense_by_id["A"].height);
    let dense_gap = dense_by_id["W"].y.min(dense_by_id["D"].y)
        - (dense_by_id["P"].y + dense_by_id["P"].height)
            .max(dense_by_id["C"].y + dense_by_id["C"].height);
    assert!(
        sparse_gap <= 44.5,
        "sparse tail gap A->O unexpectedly inflated: {sparse_gap:.2}"
    );
    assert!(
        dense_gap > sparse_gap + 40.0,
        "dense 6-label gap ({dense_gap:.2}) did not expand over sparse gap ({sparse_gap:.2})"
    );
}

#[test]
fn dense_labeled_identifiers_determinism_and_performance_a4() {
    let Diagram::Graph(graph) = parse_diagram(DENSE_LABELED).unwrap() else {
        panic!("expected graph");
    };
    let options = LayoutOptions {
        width: 700.0,
        theme: Theme::Light,
        ..LayoutOptions::default()
    };

    // 连续 3 次确定性字节级一致（含路径、端口、标签与最终 SVG）。
    let mut det = DeterministicMetrics;
    let first = layout_graph(&graph, &options, &mut det).unwrap();
    let first_svg = first.scene.to_svg();
    let first_paths: Vec<_> = edge_routes(&first.scene)
        .into_iter()
        .map(|r| (r.edge, r.points))
        .collect();
    let first_labels = label_pills(&first.scene);
    for run in 1..3 {
        let next = layout_graph(&graph, &options, &mut det).unwrap();
        let next_paths: Vec<_> = edge_routes(&next.scene)
            .into_iter()
            .map(|r| (r.edge, r.points))
            .collect();
        assert_eq!(next_paths, first_paths, "run {run} path drift");
        assert_eq!(
            label_pills(&next.scene),
            first_labels,
            "run {run} label drift"
        );
        assert_eq!(next.scene.to_svg(), first_svg, "run {run} SVG drift");
    }

    // 5 次纯布局耗时中位数 < 100ms（确定性与系统字体双口径）。
    let mut det_times = Vec::with_capacity(5);
    for _ in 0..5 {
        let started = Instant::now();
        let _ = layout_graph(&graph, &options, &mut det).unwrap();
        det_times.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    det_times.sort_by(f64::total_cmp);
    let det_median = det_times[2];
    println!(
        "dense-labeled 700px deterministic 5 runs (ms): {det_times:?}, median={det_median:.2}ms"
    );
    assert!(
        det_median < 100.0,
        "deterministic median {det_median:.2}ms >= 100ms"
    );

    if let Ok(mut sys) = SystemFonts::new() {
        // 预热字体发现后测 5 次纯布局耗时。
        let _ = layout_graph(&graph, &options, &mut sys).unwrap();
        let mut sys_times = Vec::with_capacity(5);
        for _ in 0..5 {
            let started = Instant::now();
            let _ = layout_graph(&graph, &options, &mut sys).unwrap();
            sys_times.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        sys_times.sort_by(f64::total_cmp);
        let sys_median = sys_times[2];
        println!(
            "dense-labeled 700px system-fonts 5 runs (ms): {sys_times:?}, median={sys_median:.2}ms"
        );
        assert!(
            sys_median < 100.0,
            "system-fonts median {sys_median:.2}ms >= 100ms"
        );
    }
}
