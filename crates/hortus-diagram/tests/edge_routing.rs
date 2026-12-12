//! 带节点连线的 8 类 Mermaid 图型的共享正交布线回归：穿卡、叠线、交叉、标签碰撞、
//! 端口方向、绕远与耗时。全部样本均为公开脱敏文案。

use hortus_diagram::{
    ArchitecturePort, DeterministicMetrics, Diagram, LayoutOptions, Point, Primitive, Rect, Scene,
    Theme, layout_architecture, layout_block, layout_c4, layout_class, layout_er, layout_graph,
    layout_requirement, layout_state, parse_diagram,
};
use std::time::Instant;

const ALL_WIDTHS: [f64; 9] = [
    120.0, 160.0, 240.0, 360.0, 480.0, 700.0, 760.0, 900.0, 1100.0,
];
const THEMES: [Theme; 2] = [Theme::Light, Theme::Dark];

const LR_COMPONENTS: &str =
    include_str!("../../../fixtures/mermaid/flowchart/lr-components-labels.mmd");
const TD_ROADMAP: &str = include_str!("../../../fixtures/mermaid/flowchart/td-lr-roadmap.mmd");
const SUBGRAPHS: &str = include_str!("../../../fixtures/mermaid/flowchart/subgraphs.mmd");
const SUBGRAPHS_TOP: &str =
    include_str!("../../../fixtures/mermaid/flowchart/subgraphs-top-level.mmd");
const STATE: &str = include_str!("../../../fixtures/mermaid/state/parallel-transitions.mmd");
const STATE_COMPOSITE: &str = include_str!("../../../fixtures/mermaid/state/composite.mmd");
const CLASS: &str = include_str!("../../../fixtures/mermaid/class/relations-parallel.mmd");
const CLASS_NAMESPACES: &str = include_str!("../../../fixtures/mermaid/class/namespaces-lr.mmd");
const ER: &str = include_str!("../../../fixtures/mermaid/er/parallel-relations.mmd");
const C4: &str = include_str!("../../../fixtures/mermaid/c4/container-relations.mmd");
const ARCHITECTURE: &str = include_str!("../../../fixtures/mermaid/architecture/ports-groups.mmd");
const BLOCK: &str = include_str!("../../../fixtures/mermaid/block/cross-grid.mmd");
const REQUIREMENT: &str = include_str!("../../../fixtures/mermaid/requirement/multi-layer.mmd");

fn render(source: &str, width: f64, theme: Theme) -> Scene {
    let options = LayoutOptions {
        width,
        theme,
        ..LayoutOptions::default()
    };
    let mut fonts = DeterministicMetrics;
    match parse_diagram(source).unwrap_or_else(|e| panic!("parse failed: {e}")) {
        Diagram::Graph(d) => layout_graph(&d, &options, &mut fonts).unwrap().scene,
        Diagram::State(d) => layout_state(&d, &options, &mut fonts).unwrap(),
        Diagram::Class(d) => layout_class(&d, &options, &mut fonts).unwrap(),
        Diagram::Er(d) => layout_er(&d, &options, &mut fonts).unwrap(),
        Diagram::C4(d) => layout_c4(&d, &options, &mut fonts).unwrap(),
        Diagram::Architecture(d) => layout_architecture(&d, &options, &mut fonts).unwrap(),
        Diagram::Block(d) => layout_block(&d, &options, &mut fonts).unwrap(),
        Diagram::Requirement(d) => layout_requirement(&d, &options, &mut fonts).unwrap(),
        other => panic!("unexpected diagram {other:?}"),
    }
}

struct Path {
    edge: usize,
    points: Vec<Point>,
}

fn paths(scene: &Scene) -> Vec<Path> {
    scene
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            // 首尾相接的虚线外框（如 C4 边界）不是连线。
            Primitive::GraphPath {
                edge_id, points, ..
            } if points.len() >= 2 && !same(points[0], points[points.len() - 1]) => Some(Path {
                edge: *edge_id,
                points: points.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// 命中区：排除状态图连线自身的标签/点击区；只覆盖标题栏的容器命中区展开为
/// 完整容器矩形（祖先容器整体豁免，非祖先容器整体避让）。
fn obstacles(scene: &Scene) -> Vec<(Rect, Rect)> {
    let mut frames: Vec<Rect> = Vec::new();
    for primitive in &scene.primitives {
        match primitive {
            Primitive::GraphShape { rect, .. } | Primitive::RoundedRect { rect, .. } => {
                frames.push(*rect)
            }
            Primitive::GraphPath { points, .. }
                if points.len() > 2 && same(points[0], points[points.len() - 1]) =>
            {
                let x0 = points.iter().map(|p| p.x).fold(f64::MAX, f64::min);
                let x1 = points.iter().map(|p| p.x).fold(f64::MIN, f64::max);
                let y0 = points.iter().map(|p| p.y).fold(f64::MAX, f64::min);
                let y1 = points.iter().map(|p| p.y).fold(f64::MIN, f64::max);
                frames.push(Rect {
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                });
            }
            _ => {}
        }
    }
    scene
        .hit_regions
        .iter()
        .filter(|hit| {
            !hit.node_id.rsplit('/').next().is_some_and(|leaf| {
                leaf.starts_with("transition-") || leaf.starts_with("relation-")
            })
        })
        .map(|hit| {
            let header = hit.rect;
            let frame = frames
                .iter()
                .filter(|frame| {
                    (frame.x - header.x).abs() < 1.5
                        && (frame.y - header.y).abs() < 2.0
                        && (frame.width - header.width).abs() < 1.5
                        && frame.height > header.height + 1.0
                })
                .fold(header, |best, frame| {
                    if frame.height > best.height {
                        *frame
                    } else {
                        best
                    }
                });
            (header, frame)
        })
        .collect()
}

fn labels(scene: &Scene) -> Vec<(usize, Rect)> {
    scene
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            Primitive::LabelBackground { edge_id, rect, .. } => Some((*edge_id, *rect)),
            _ => None,
        })
        .collect()
}

fn contains_point(rect: Rect, point: Point, tolerance: f64) -> bool {
    point.x >= rect.x - tolerance
        && point.x <= rect.x + rect.width + tolerance
        && point.y >= rect.y - tolerance
        && point.y <= rect.y + rect.height + tolerance
}

fn contains_rect(outer: Rect, inner: Rect) -> bool {
    outer != inner
        && inner.x >= outer.x - 0.5
        && inner.y >= outer.y - 0.5
        && inner.x + inner.width <= outer.x + outer.width + 0.5
        && inner.y + inner.height <= outer.y + outer.height + 0.5
}

fn shrink(rect: Rect, by: f64) -> Rect {
    Rect {
        x: rect.x + by,
        y: rect.y + by,
        width: (rect.width - 2.0 * by).max(0.0),
        height: (rect.height - 2.0 * by).max(0.0),
    }
}

/// 正交线段是否穿过矩形内部（贴边不算）。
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

fn length(points: &[Point]) -> f64 {
    points
        .windows(2)
        .map(|p| (p[1].x - p[0].x).abs() + (p[1].y - p[0].y).abs())
        .sum()
}

fn distance_to_segment(rect: Rect, a: Point, b: Point) -> f64 {
    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
    let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
    let dx = (rect.x - x1).max(x0 - (rect.x + rect.width)).max(0.0);
    let dy = (rect.y - y1).max(y0 - (rect.y + rect.height)).max(0.0);
    dx.max(dy)
}

#[derive(Default, Debug)]
struct Report {
    through_cards: usize,
    overlaps: usize,
    crossings: usize,
    label_collisions: usize,
    label_far: usize,
    detours: usize,
    out_of_canvas: usize,
    details: Vec<String>,
}

/// 统一几何核验：端点所在节点与包含端点的祖先容器豁免，其余命中区一律不得穿越；
/// 非共干线边零线段重合；标签不压节点、其它标签与其它边，且紧邻所属边。
fn inspect(scene: &Scene) -> Report {
    let mut report = Report::default();
    let routes = paths(scene);
    let pills = labels(scene);
    let regions = obstacles(scene);
    let nodes: Vec<Rect> = regions.iter().map(|(hit, _)| *hit).collect();
    let frames: Vec<Rect> = regions.iter().map(|(_, frame)| *frame).collect();
    let containers: Vec<bool> = frames
        .iter()
        .map(|rect| frames.iter().any(|other| contains_rect(*rect, *other)))
        .collect();
    for path in &routes {
        for point in &path.points {
            if !(point.x.is_finite()
                && point.y.is_finite()
                && point.x >= -0.5
                && point.y >= -0.5
                && point.x <= scene.width + 0.5
                && point.y <= scene.height + 0.5)
            {
                report.out_of_canvas += 1;
            }
        }
        let (Some(first), Some(last)) = (path.points.first(), path.points.last()) else {
            continue;
        };
        for rect in &frames {
            if contains_point(*rect, *first, 1.5) || contains_point(*rect, *last, 1.5) {
                continue;
            }
            if path
                .points
                .windows(2)
                .any(|pair| segment_hits(pair[0], pair[1], shrink(*rect, 1.0)))
            {
                report.through_cards += 1;
                report
                    .details
                    .push(format!("edge {} crosses {rect:?}", path.edge));
            }
        }
        let manhattan = (first.x - last.x).abs() + (first.y - last.y).abs();
        if length(&path.points) > manhattan * 3.0 + 200.0 {
            report.detours += 1;
            report.details.push(format!("edge {} detours", path.edge));
        }
    }
    let labelled = |edge: usize| pills.iter().any(|(id, _)| *id == edge);
    // 共干线：两条无标签边同源（起点落在同一节点）或同汇（终点落在同一节点）。
    let cards: Vec<Rect> = frames
        .iter()
        .zip(&containers)
        .filter(|(_, container)| !**container)
        .map(|(rect, _)| *rect)
        .collect();
    let same_node = |a: Point, b: Point| {
        same(a, b)
            || cards
                .iter()
                .any(|rect| contains_point(*rect, a, 1.5) && contains_point(*rect, b, 1.5))
    };
    for (i, a) in routes.iter().enumerate() {
        for b in &routes[i + 1..] {
            let trunk = !labelled(a.edge)
                && !labelled(b.edge)
                && (same_node(a.points[0], b.points[0])
                    || same_node(*a.points.last().unwrap(), *b.points.last().unwrap()));
            for sa in a.points.windows(2) {
                for sb in b.points.windows(2) {
                    let ah = (sa[0].y - sa[1].y).abs() < 0.01;
                    let bh = (sb[0].y - sb[1].y).abs() < 0.01;
                    if ah == bh {
                        let shared = if ah {
                            (sa[0].y - sb[0].y).abs() < 0.5
                                && overlap(sa[0].x, sa[1].x, sb[0].x, sb[1].x) > 1.0
                        } else {
                            (sa[0].x - sb[0].x).abs() < 0.5
                                && overlap(sa[0].y, sa[1].y, sb[0].y, sb[1].y) > 1.0
                        };
                        if shared && !trunk {
                            report.overlaps += 1;
                            report
                                .details
                                .push(format!("edges {} and {} overlap", a.edge, b.edge));
                        }
                        continue;
                    }
                    let (h, v) = if ah { (sa, sb) } else { (sb, sa) };
                    if v[0].x > h[0].x.min(h[1].x) + 0.01
                        && v[0].x < h[0].x.max(h[1].x) - 0.01
                        && h[0].y > v[0].y.min(v[1].y) + 0.01
                        && h[0].y < v[0].y.max(v[1].y) - 0.01
                    {
                        report.crossings += 1;
                    }
                }
            }
        }
    }
    for (index, (edge, rect)) in pills.iter().enumerate() {
        let inner = shrink(*rect, 0.5);
        let hits_node = nodes
            .iter()
            .zip(&containers)
            .any(|(node, container)| !container && inner.intersects(*node));
        let hits_label = pills
            .iter()
            .enumerate()
            .any(|(other, (_, r))| other != index && inner.intersects(*r));
        let hits_path = routes.iter().filter(|p| p.edge != *edge).any(|p| {
            p.points
                .windows(2)
                .any(|pair| segment_hits(pair[0], pair[1], shrink(*rect, 1.0)))
        });
        if hits_node || hits_label || hits_path {
            report.label_collisions += 1;
            report.details.push(format!(
                "label of edge {edge} {rect:?} node={hits_node} label={hits_label} path={hits_path}"
            ));
        }
        let near = routes
            .iter()
            .filter(|p| p.edge == *edge)
            .flat_map(|p| {
                p.points
                    .windows(2)
                    .map(|pair| distance_to_segment(*rect, pair[0], pair[1]))
            })
            .fold(f64::INFINITY, f64::min);
        if near > 30.0 {
            report.label_far += 1;
            report
                .details
                .push(format!("label of edge {edge} is {near:.1}px away"));
        }
    }
    report
}

fn same(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 0.5 && (a.y - b.y).abs() < 0.5
}

fn overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    a0.max(a1).min(b0.max(b1)) - a0.min(a1).max(b0.min(b1))
}

fn assert_clean(scene: &Scene, context: &str, allow_crossings: bool) -> Report {
    let report = inspect(scene);
    println!(
        "{context}: {report:?} size={}x{}",
        scene.width, scene.height
    );
    assert_eq!(report.out_of_canvas, 0, "{context}: {report:?}");
    assert_eq!(report.through_cards, 0, "{context}: {report:?}");
    assert_eq!(report.overlaps, 0, "{context}: {report:?}");
    assert_eq!(report.label_collisions, 0, "{context}: {report:?}");
    assert_eq!(report.label_far, 0, "{context}: {report:?}");
    assert_eq!(report.detours, 0, "{context}: {report:?}");
    if !allow_crossings {
        assert_eq!(report.crossings, 0, "{context}: {report:?}");
    }
    assert!(!scene.metrics.horizontal_overflow, "{context}: overflow");
    assert_eq!(scene.metrics.node_overlaps, 0, "{context}: node overlaps");
    report
}

/// 全宽安全不变量：坐标有限、非负且落在画布内。
fn assert_safe(scene: &Scene, width: f64, context: &str) {
    assert_eq!(scene.width, width, "{context}");
    assert!(scene.height.is_finite() && scene.height > 0.0, "{context}");
    let inside = |p: Point| {
        p.x.is_finite()
            && p.y.is_finite()
            && p.x >= -0.5
            && p.y >= -0.5
            && p.x <= scene.width + 0.5
            && p.y <= scene.height + 0.5
    };
    for primitive in &scene.primitives {
        match primitive {
            Primitive::GraphPath { points, .. } => {
                assert!(points.len() >= 2, "{context}: degenerate path");
                for point in points {
                    assert!(inside(*point), "{context}: path point {point:?}");
                }
            }
            Primitive::LabelBackground { rect, .. } => {
                assert!(
                    rect.width > 0. && rect.height > 0.,
                    "{context}: empty label"
                );
                assert!(
                    inside(Point {
                        x: rect.x,
                        y: rect.y
                    }) && inside(Point {
                        x: rect.x + rect.width,
                        y: rect.y + rect.height
                    }),
                    "{context}: label {rect:?}"
                );
            }
            _ => {}
        }
    }
}

#[test]
fn lr_components_with_long_labels_route_without_detours() {
    let Diagram::Graph(graph) = parse_diagram(LR_COMPONENTS).unwrap() else {
        panic!("expected graph");
    };
    assert_eq!(graph.nodes.len(), 13);
    assert_eq!(graph.edges.len(), 10);
    assert!(graph.edges.iter().all(|edge| edge.label.is_some()));
    for theme in THEMES {
        for width in [700.0, 900.0] {
            let mut fonts = DeterministicMetrics;
            let options = LayoutOptions {
                width,
                theme,
                ..LayoutOptions::default()
            };
            let started = Instant::now();
            let result = layout_graph(&graph, &options, &mut fonts).unwrap();
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            let context = format!("lr-components w={width} {theme:?}");
            println!("{context}: layout {elapsed:.1}ms");
            assert!(elapsed < 250.0, "{context}: layout took {elapsed:.1}ms");
            assert_eq!(result.metrics.edge_crossings, 0, "{context}");
            assert_clean(&result.scene, &context, false);
            // 互不相连的分量纵向分块：任意两个分量的节点纵向区间互不交错。
            let rect = |id: &str| {
                result
                    .scene
                    .hit_regions
                    .iter()
                    .find(|hit| hit.node_id == id)
                    .unwrap()
                    .rect
            };
            let span = |ids: &[&str]| {
                let top = ids.iter().map(|id| rect(id).y).fold(f64::MAX, f64::min);
                let bottom = ids
                    .iter()
                    .map(|id| rect(id).y + rect(id).height)
                    .fold(f64::MIN, f64::max);
                (top, bottom)
            };
            let blocks = [
                span(&["A", "B", "C", "D"]),
                span(&["E", "F", "G"]),
                span(&["H", "I", "J"]),
                span(&["K", "L", "M"]),
            ];
            for pair in blocks.windows(2) {
                assert!(
                    pair[0].1 < pair[1].0,
                    "{context}: blocks interleave {blocks:?}"
                );
            }
            // 汇点居中于两条上游支路之间。
            let center = |id: &str| rect(id).y + rect(id).height / 2.0;
            assert!((center("D") - (center("B") + center("C")) / 2.0).abs() < 1.0);
        }
    }
}

#[test]
fn td_roadmap_lr_subgraphs_keep_cross_band_edges_in_corridors() {
    let Diagram::Graph(graph) = parse_diagram(TD_ROADMAP).unwrap() else {
        panic!("expected graph");
    };
    for theme in THEMES {
        for width in [700.0, 900.0] {
            let mut fonts = DeterministicMetrics;
            let options = LayoutOptions {
                width,
                theme,
                ..LayoutOptions::default()
            };
            let started = Instant::now();
            let result = layout_graph(&graph, &options, &mut fonts).unwrap();
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            let context = format!("td-roadmap w={width} {theme:?}");
            println!("{context}: layout {elapsed:.1}ms");
            assert!(elapsed < 250.0, "{context}: layout took {elapsed:.1}ms");
            assert_clean(&result.scene, &context, true);
            let rect = |id: &str| {
                result
                    .scene
                    .hit_regions
                    .iter()
                    .find(|hit| hit.node_id == id)
                    .unwrap()
                    .rect
            };
            // 卡片按折行后的列数分配宽度：不再压成细长竖条。
            for hit in &result.scene.hit_regions {
                if hit.node_id.starts_with('S') {
                    continue;
                }
                assert!(
                    hit.rect.width >= 80.0 && hit.rect.width >= hit.rect.height,
                    "{context}: squeezed card {} {:?}",
                    hit.node_id,
                    hit.rect
                );
            }
            // 子图内的连线不得越过所在子图首带顶缘。
            for (prefix, members) in [("P", 1..=14), ("Q", 1..=7)] {
                let ids: Vec<String> = members.map(|i| format!("{prefix}{i}")).collect();
                let top = ids.iter().map(|id| rect(id).y).fold(f64::MAX, f64::min);
                for edge in &graph.edges {
                    let (from, to) = (&graph.nodes[edge.from].id, &graph.nodes[edge.to].id);
                    if !(from.starts_with(prefix) && to.starts_with(prefix)) {
                        continue;
                    }
                    let path = paths(&result.scene)
                        .into_iter()
                        .find(|path| path.edge == edge.id)
                        .unwrap();
                    let highest = path.points.iter().map(|p| p.y).fold(f64::MAX, f64::min);
                    assert!(
                        highest >= top - 0.5,
                        "{context}: {from}->{to} climbs over the first band ({highest} < {top})"
                    );
                }
            }
        }
    }
}

#[test]
fn subgraph_cross_boundary_edges_avoid_unrelated_cards() {
    let parallel = concat!(
        "flowchart LR\n",
        "  subgraph In [输入区]\n",
        "    a1[采集甲] --> a2[整理甲]\n",
        "    b1[采集乙] --> b2[整理乙]\n",
        "  end\n",
        "  subgraph Out [输出区]\n",
        "    c1[发布甲]\n",
        "    c2[发布乙]\n",
        "    c3[归档]\n",
        "  end\n",
        "  a2 --> c1\n",
        "  b2 --> c2\n",
        "  a2 -->|同步| c3\n",
        "  b2 -->|备份| c3\n",
    );
    for source in [SUBGRAPHS, SUBGRAPHS_TOP, parallel] {
        for width in [480.0, 760.0, 1100.0] {
            let scene = render(source, width, Theme::Light);
            assert_clean(&scene, &format!("subgraphs w={width}"), true);
        }
        for width in ALL_WIDTHS {
            for theme in THEMES {
                let scene = render(source, width, theme);
                assert_safe(&scene, width, &format!("subgraphs w={width} {theme:?}"));
            }
        }
    }
}

#[test]
fn state_class_er_parallel_relations_stay_separated() {
    for (name, source) in [
        ("state", STATE),
        ("state-composite", STATE_COMPOSITE),
        ("class", CLASS),
        ("class-namespaces", CLASS_NAMESPACES),
        ("er", ER),
    ] {
        for width in [480.0, 760.0, 1100.0] {
            let scene = render(source, width, Theme::Light);
            assert_clean(&scene, &format!("{name} w={width}"), true);
        }
        for width in ALL_WIDTHS {
            for theme in THEMES {
                let scene = render(source, width, theme);
                assert_safe(&scene, width, &format!("{name} w={width} {theme:?}"));
            }
        }
    }
}

#[test]
fn card_diagrams_route_through_shared_corridors() {
    for (name, source) in [
        ("c4", C4),
        ("architecture", ARCHITECTURE),
        ("block", BLOCK),
        ("requirement", REQUIREMENT),
    ] {
        for width in [480.0, 760.0, 1100.0] {
            let scene = render(source, width, Theme::Light);
            assert_clean(&scene, &format!("{name} w={width}"), true);
        }
        for width in ALL_WIDTHS {
            for theme in THEMES {
                let scene = render(source, width, theme);
                assert_safe(&scene, width, &format!("{name} w={width} {theme:?}"));
            }
        }
    }
}

#[test]
fn architecture_paths_follow_declared_ports() {
    let Diagram::Architecture(diagram) = parse_diagram(ARCHITECTURE).unwrap() else {
        panic!("expected architecture");
    };
    for width in ALL_WIDTHS {
        for theme in THEMES {
            let scene = render(ARCHITECTURE, width, theme);
            let routes = paths(&scene);
            assert_eq!(routes.len(), diagram.edges.len());
            for path in routes {
                let edge = &diagram.edges[path.edge];
                let n = path.points.len();
                let (start, next) = (path.points[0], path.points[1]);
                let (end, before) = (path.points[n - 1], path.points[n - 2]);
                let leaves = |port: ArchitecturePort, from: Point, to: Point| match port {
                    ArchitecturePort::Left => to.x < from.x && (to.y - from.y).abs() < 0.01,
                    ArchitecturePort::Right => to.x > from.x && (to.y - from.y).abs() < 0.01,
                    ArchitecturePort::Top => to.y < from.y && (to.x - from.x).abs() < 0.01,
                    ArchitecturePort::Bottom => to.y > from.y && (to.x - from.x).abs() < 0.01,
                };
                assert!(
                    leaves(edge.from_port, start, next),
                    "w={width} {theme:?} edge {} leaves {:?} wrongly: {:?}",
                    path.edge,
                    edge.from_port,
                    path.points
                );
                assert!(
                    leaves(edge.to_port, end, before),
                    "w={width} {theme:?} edge {} enters {:?} wrongly: {:?}",
                    path.edge,
                    edge.to_port,
                    path.points
                );
            }
        }
    }
}

#[test]
fn repeated_layout_keeps_paths_ports_and_labels() {
    for source in [
        LR_COMPONENTS,
        TD_ROADMAP,
        STATE,
        STATE_COMPOSITE,
        CLASS,
        CLASS_NAMESPACES,
        ER,
        C4,
        ARCHITECTURE,
        BLOCK,
        REQUIREMENT,
        include_str!("../../../fixtures/mermaid/flowchart/subgraph-lr-edge-cases.mmd"),
    ] {
        let geometry = || {
            let scene = render(source, 700., Theme::Light);
            let routes = paths(&scene)
                .into_iter()
                .map(|p| (p.edge, p.points))
                .collect::<Vec<_>>();
            assert!(!routes.is_empty());
            (routes, labels(&scene))
        };
        let initial = geometry();
        for _ in 1..3 {
            assert_eq!(geometry(), initial);
        }
    }
}

fn assert_symbols(scene: &Scene, gap: f64, loop_edge: Option<usize>, context: &str) {
    let routes = paths(scene);
    let mut ports: Vec<(&str, (bool, bool), Point)> = Vec::new();
    let mut stub = f64::INFINITY;
    let mut spacing = f64::INFINITY;
    for path in &routes {
        let p = &path.points;
        let last = p.len() - 1;
        let mut cards = Vec::new();
        for (a, b) in [(p[0], p[1]), (p[last], p[last - 1])] {
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            stub = stub.min(dx.hypot(dy));
            assert!(
                dx.abs() < 0.01 || dy.abs() < 0.01,
                "{context}: diagonal stub"
            );
            let vertical = dy.abs() > dx.abs();
            let hit = scene
                .hit_regions
                .iter()
                .filter(|hit| {
                    !hit.node_id.contains("transition-")
                        && !hit.node_id.contains("relation-")
                        && contains_point(hit.rect, a, 0.5)
                })
                .min_by(|a, b| {
                    (a.rect.width * a.rect.height).total_cmp(&(b.rect.width * b.rect.height))
                })
                .unwrap_or_else(|| panic!("{context}: detached {a:?}"));
            let side = (vertical, if vertical { dy > 0. } else { dx > 0. });
            for &(id, s, q) in &ports {
                if id == hit.node_id && s == side {
                    spacing = spacing.min((a.x - q.x).hypot(a.y - q.y));
                }
            }
            cards.push(&hit.node_id);
            ports.push((hit.node_id.as_str(), side, a));
            let clearance = if vertical {
                Rect {
                    x: a.x - 6.,
                    y: if dy > 0. { a.y } else { a.y - gap },
                    width: 12.,
                    height: gap,
                }
            } else {
                Rect {
                    x: if dx > 0. { a.x } else { a.x - gap },
                    y: a.y - 6.,
                    width: gap,
                    height: 12.,
                }
            };
            assert!(
                labels(scene).iter().all(|(_, r)| !r.intersects(clearance)),
                "{context}: symbol {a:?} covered"
            );
        }
        if Some(path.edge) == loop_edge {
            assert_eq!(cards[0], cards[1], "{context}: open loop");
            assert!(
                p.len() >= 4 && !same(p[0], p[last]),
                "{context}: degenerate loop"
            );
        }
    }
    println!("{context} min_stub={stub:.2} min_spacing={spacing:.2} loop={loop_edge:?}");
    assert!(
        stub >= gap - 0.01 && spacing >= gap - 0.01,
        "{context}: stub {stub}, spacing {spacing}"
    );
}

#[test]
fn all_widths_preserve_every_path_label_and_symbol() {
    // 公开输入中按边编号列出每个胶囊的归属，基数各算一个，便签虚线也计入路径。
    for (name, source, count, expected, gap, self_loop) in [
        (
            "lr",
            LR_COMPONENTS,
            10,
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9][..],
            0.,
            None,
        ),
        ("roadmap", TD_ROADMAP, 27, &[], 0., None),
        ("subgraph", SUBGRAPHS, 6, &[], 0., None),
        ("state", STATE, 8, &[1, 2, 3, 4, 5, 6], 12., Some(4)),
        ("composite", STATE_COMPOSITE, 16, &[1, 2, 14], 12., None),
        (
            "class",
            CLASS,
            7,
            &[0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 5, 6],
            20.,
            Some(6),
        ),
        (
            "namespace",
            CLASS_NAMESPACES,
            5,
            &[1, 2, 3, 4],
            20.,
            Some(4),
        ),
        ("er", ER, 6, &[0, 1, 2, 3, 4, 5], 20., Some(5)),
        ("c4", C4, 9, &[0, 1, 2, 3, 4, 5, 6, 7, 8], 0., None),
        ("architecture", ARCHITECTURE, 10, &[], 0., None),
        ("block", BLOCK, 10, &[1, 3, 6, 8], 0., None),
        (
            "requirement",
            REQUIREMENT,
            9,
            &[0, 1, 2, 3, 4, 5, 6, 7, 8],
            0.,
            None,
        ),
    ] {
        // 流程图使用稳定 ID，其余公开样本按绘制序号编号。
        let mut expected_ids: Vec<_> = match parse_diagram(source).unwrap() {
            Diagram::Graph(g) => g.edges.iter().filter(|e| e.visible).map(|e| e.id).collect(),
            _ => (0..count).collect(),
        };
        assert_eq!(expected_ids.len(), count);
        let mut expected_owners: Vec<_> = expected.iter().map(|&i| expected_ids[i]).collect();
        expected_ids.sort_unstable();
        expected_owners.sort_unstable();
        for width in ALL_WIDTHS {
            for theme in THEMES {
                let scene = render(source, width, theme);
                let context = format!("matrix {name} {width} {theme:?}");
                assert_safe(&scene, width, &context);
                assert_clean(&scene, &context, true);
                let mut ids: Vec<_> = paths(&scene).iter().map(|p| p.edge).collect();
                ids.sort_unstable();
                assert_eq!(ids, expected_ids, "{context}");
                let mut owners: Vec<_> = labels(&scene).iter().map(|(e, _)| *e).collect();
                owners.sort_unstable();
                assert_eq!(owners, expected_owners, "{context}");
                for (header, frame) in obstacles(&scene) {
                    if header != frame {
                        assert!(
                            labels(&scene).iter().all(|(_, r)| !header.intersects(*r)),
                            "{context}: container title"
                        );
                    }
                }
                if gap > 0. {
                    assert_symbols(&scene, gap, self_loop, &context);
                }
            }
        }
    }
}

#[test]
fn narrow_relation_keeps_all_wrapped_text() {
    let source =
        "block-beta\ncolumns 1\na[\"输入\"]\nb[\"输出\"]\na -- \"处理完成后再提交\" --> b\n";
    let scene = render(source, 136., Theme::Light);
    assert_clean(&scene, "wrapped block", true);
    assert_safe(&scene, 136., "wrapped block");
    let pills = labels(&scene);
    assert_eq!(pills.len(), 1);
    let rect = pills[0].1;
    let content: String = scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Text(t) if rect.contains(t.baseline) => Some(t.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(content, "处理完成后再提交");
}
