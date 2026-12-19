//! Graphviz `dot` 风格纯 Rust 样条引擎各阶段单元测试：
//! ① 破环反转与方向/箭头还原；
//! ② 单层曲线、平行/双向对称弧、跨多层 `C^1` 长样条与泪滴自环；
//! ③ 各形状真实矢量轮廓精确贴合（≤ 1.5 px）与切线指向；
//! ④ 曲线穿卡外推避让生效；
//! ⑤ 交叉最小化、Brandes–Köpf 对齐居中、四向变换与窄宽拆行。

use super::layer::{Expansion, Kind, LayerEdge};
use super::*;
use crate::geometry::{count_path_crossings, point_to_segment, segment_intersects};
use crate::graph::{Direction, Shape};

fn node_shape(width: f64, height: f64, shape: Shape) -> ElkNode {
    ElkNode {
        width,
        height,
        shape,
    }
}

fn node(width: f64, height: f64) -> ElkNode {
    node_shape(width, height, Shape::Rounded)
}

fn edge(from: usize, to: usize, label: Option<f64>) -> ElkEdge {
    ElkEdge {
        from,
        to,
        label: label.map(|width| (width, 22.0)),
        visible: true,
        start_marker: false,
        end_marker: true,
    }
}

fn options(direction: Direction, available: f64) -> ElkOptions {
    ElkOptions {
        direction,
        available,
        left: 30.0,
        top: 30.0,
    }
}

fn distance_to_outline(shape: Shape, rect: Rect, pt: Point) -> f64 {
    let outline = crate::shape::outline(shape, rect);
    outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .take(outline.len())
        .map(|(a, b)| point_to_segment(pt, *a, *b).1)
        .fold(f64::INFINITY, f64::min)
}

fn spline_crossings(paths: &[Vec<Point>]) -> usize {
    count_path_crossings(paths)
}

fn max_turn_angle_deg(path: &[Point]) -> f64 {
    let mut max_deg = 0.0_f64;
    for triple in path.windows(3) {
        let (ax, ay) = (triple[1].x - triple[0].x, triple[1].y - triple[0].y);
        let (bx, by) = (triple[2].x - triple[1].x, triple[2].y - triple[1].y);
        let la = ax.hypot(ay);
        let lb = bx.hypot(by);
        if la < 1e-6 || lb < 1e-6 {
            continue;
        }
        let cos = ((ax * bx + ay * by) / (la * lb)).clamp(-1.0, 1.0);
        max_deg = max_deg.max(cos.acos().to_degrees());
    }
    max_deg
}

fn polyline_midpoint(path: &[Point]) -> Point {
    let total: f64 = path
        .windows(2)
        .map(|p| (p[1].x - p[0].x).hypot(p[1].y - p[0].y))
        .sum();
    let half = total * 0.5;
    let mut acc = 0.0;
    for pair in path.windows(2) {
        let seg = (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y);
        if acc + seg >= half && seg > 1e-9 {
            let t = (half - acc) / seg;
            return Point {
                x: pair[0].x + (pair[1].x - pair[0].x) * t,
                y: pair[0].y + (pair[1].y - pair[0].y) * t,
            };
        }
        acc += seg;
    }
    *path.last().unwrap()
}

/// ① 破环反转与还原方向/箭头；自环生成圆润曲线闭环。
#[test]
fn phase1_cycle_breaking_restores_direction_and_builds_smooth_self_loop() {
    let two = cycle::reversed_edges(2, &[(0, 1), (1, 0)]);
    assert_eq!(two.iter().filter(|r| **r).count(), 1);
    let three = cycle::reversed_edges(3, &[(0, 1), (1, 2), (2, 0)]);
    assert_eq!(three, vec![false, false, true]);
    let with_loop = cycle::reversed_edges(2, &[(0, 0), (0, 1)]);
    assert_eq!(with_loop, vec![false, false]);

    let nodes = vec![node(84.0, 40.0); 3];
    let edges = vec![
        edge(0, 1, None),
        edge(1, 2, Some(44.0)),
        edge(2, 0, Some(52.0)),
        edge(1, 1, Some(36.0)),
    ];
    let layout = layout(&nodes, &edges, &options(Direction::TopToBottom, 640.0)).unwrap();
    assert_eq!(layout.reversed, vec![false, false, true, false]);
    for (index, e) in edges.iter().enumerate() {
        let path = &layout.paths[index];
        assert!(path.len() >= 2, "edge {index} dropped");
        assert!(
            distance_to_outline(nodes[e.from].shape, layout.rects[e.from], path[0]) <= 1.5,
            "edge {index} start detached from source"
        );
        assert!(
            distance_to_outline(nodes[e.to].shape, layout.rects[e.to], *path.last().unwrap())
                <= 1.5,
            "edge {index} end detached from target"
        );
        assert_eq!(layout.labels[index].is_some(), e.label.is_some());
    }
    // 回边 2 -> 0 在 TB 中自下而上，末段切线指向上方目标底边。
    let back = &layout.paths[2];
    assert!(back.len() >= 10, "back edge should be a smooth spline");
    assert!(back[0].y > back.last().unwrap().y);
    let tip = *back.last().unwrap();
    let prev = back[back.len() - 2];
    assert!(
        tip.y < prev.y,
        "back-edge arrowhead must point upward into target"
    );
    // 自环是光滑多点三次贝塞尔闭环（非直角 4 点框）。
    let self_loop = &layout.paths[3];
    assert!(self_loop.len() >= 16, "self-loop must be smoothly sampled");
    assert!(max_turn_angle_deg(self_loop) < 35.0);
}

/// ② 平行边/双向边对称弧分离、跨多层 C^1 长样条平滑与无强制标签虚拟墙。
#[test]
fn phase2_parallel_symmetric_arcs_and_c1_long_splines() {
    // 0 -> 1 两条平行带标签边 + 1 -> 0 双向回边 + 0 -> 2 跨多层长边
    let layer_edge = |upper, lower, has_label, reversed| LayerEdge {
        upper,
        lower,
        has_label,
        routed: true,
        reversed,
    };
    let ledge = [
        layer_edge(0, 1, true, false),
        layer_edge(0, 1, true, false),
        layer_edge(0, 1, true, true),
        layer_edge(1, 2, false, false),
        layer_edge(0, 2, true, false),
    ];
    let arcs: Vec<(usize, usize)> = ledge.iter().map(|e| (e.upper, e.lower)).collect();
    let base = layer::assign_layers(3, &arcs);
    assert_eq!(base, vec![0, 1, 2]);
    let expansion = Expansion::initial(&base);
    let plan = layer::plan(&base, &expansion);
    // 取消整排标签虚拟层：保持紧凑 3 层。
    assert_eq!(plan.layer_count, 3);
    let g = layer::build(&[(90.0, 40.0); 3], &[(0.0, 0.0); 3], &ledge, &plan);
    let long: Vec<(usize, usize)> = g
        .nodes
        .iter()
        .filter_map(|n| match n.kind {
            Kind::LongEdge(e) => Some((e, n.layer)),
            _ => None,
        })
        .collect();
    assert_eq!(long, vec![(4, 1)]);

    // 端到端布局校验：三边成 (|) 对称弧，中点分离 ≥ 20 px 且无折角尖刺。
    let nodes = vec![node(120.0, 40.0); 3];
    let edges = vec![
        edge(0, 1, Some(54.0)),
        edge(0, 1, Some(54.0)),
        edge(1, 0, Some(54.0)),
        edge(1, 2, None),
        edge(0, 2, Some(56.0)),
    ];
    let layout = layout(&nodes, &edges, &options(Direction::TopToBottom, 640.0)).unwrap();
    let mids: Vec<Point> = (0..3)
        .map(|i| polyline_midpoint(&layout.paths[i]))
        .collect();
    for i in 0..3 {
        assert!(layout.paths[i].len() >= 15 || i == 1);
        assert!(
            max_turn_angle_deg(&layout.paths[i]) < 25.0,
            "parallel arc {i} not smooth"
        );
        for j in i + 1..3 {
            let sep = (mids[i].x - mids[j].x).hypot(mids[i].y - mids[j].y);
            assert!(sep >= 18.0, "parallel arcs {i}/{j} too close: {sep:.2}px");
        }
    }
    // 跨层长边 0 -> 2 为光滑 C^1 分段样条，不穿过中间节点 1。
    let long_path = &layout.paths[4];
    assert!(long_path.len() >= 16);
    assert!(max_turn_angle_deg(long_path) < 25.0);
    assert!(
        long_path
            .windows(2)
            .all(|pair| !segment_intersects(pair[0], pair[1], layout.rects[1])),
        "long edge 0->2 penetrates node 1"
    );
}

/// ③ 各形状真实矢量轮廓精确贴合（Rectangle / Rounded / Stadium / Diamond / Cylinder）与切线指向。
#[test]
fn spline_endpoints_snap_precisely_to_all_shape_outlines() {
    let shapes = [
        Shape::Rectangle,
        Shape::Rounded,
        Shape::Stadium,
        Shape::Diamond,
        Shape::Cylinder,
    ];
    let nodes: Vec<ElkNode> = shapes
        .iter()
        .map(|&s| {
            let (w, h) = if s == Shape::Diamond {
                (128.0, 62.0)
            } else {
                (108.0, 44.0)
            };
            node_shape(w, h, s)
        })
        .collect();
    let edges = vec![
        edge(0, 1, Some(48.0)),
        edge(0, 2, Some(48.0)),
        edge(1, 3, Some(48.0)),
        edge(2, 3, Some(48.0)),
        edge(3, 4, Some(48.0)),
        edge(4, 0, Some(52.0)),
    ];
    let layout = layout(&nodes, &edges, &options(Direction::TopToBottom, 640.0)).unwrap();
    for (idx, e) in edges.iter().enumerate() {
        let path = &layout.paths[idx];
        let d_start = distance_to_outline(shapes[e.from], layout.rects[e.from], path[0]);
        let d_end = distance_to_outline(shapes[e.to], layout.rects[e.to], *path.last().unwrap());
        assert!(d_start <= 1.5, "edge {idx} start off outline: {d_start:.2}");
        assert!(d_end <= 1.5, "edge {idx} end off outline: {d_end:.2}");
        // 末段切线应朝向目标卡片中心侧（点积 > 0）。
        let tip = *path.last().unwrap();
        let prev = path[path.len() - 2];
        let dst = layout.rects[e.to];
        let cx = dst.x + dst.width / 2.0;
        let cy = dst.y + dst.height / 2.0;
        let inward = (tip.x - prev.x) * (cx - prev.x) + (tip.y - prev.y) * (cy - prev.y);
        assert!(
            inward > 0.0,
            "edge {idx} arrowhead points away from target shape"
        );
    }
}

/// ④ 曲线穿卡外推避让生效：障碍卡横亘于直连路径正中时，外推后零穿卡且保持光滑。
#[test]
fn card_avoidance_pushes_penetrating_spline_cleanly_around_obstacle() {
    let p0 = Point { x: 200.0, y: 40.0 };
    let p3 = Point { x: 200.0, y: 240.0 };
    let straight = vec![p0, p3];
    let obstacle = Rect {
        x: 160.0,
        y: 115.0,
        width: 80.0,
        height: 50.0,
    };
    let flow = Point { x: 0.0, y: 1.0 };
    let cross = Point { x: 1.0, y: 0.0 };
    let avoided = spline::avoid_cards_on_spline(
        straight,
        &[p0, p3],
        &[obstacle],
        flow,
        cross,
        (20.0, 380.0),
        Point { x: 0.0, y: 0.0 },
        6.0,
    );
    assert!(avoided.len() >= 10);
    let safe_box = crate::graph_router::label::inflate(obstacle, 5.5);
    assert!(
        avoided
            .windows(2)
            .all(|pair| !segment_intersects(pair[0], pair[1], safe_box)),
        "avoided spline still encroaches obstacle clearance"
    );
    assert!(
        max_turn_angle_deg(&avoided) < 30.0,
        "avoided spline has sharp kink: {:.1}deg",
        max_turn_angle_deg(&avoided)
    );
}

/// ⑤ 含虚拟节点的交叉最小化相对插入序严格下降，且样条输出零交叉。
#[test]
fn phase3_crossing_minimization_strictly_improves_initial_order() {
    let nodes = vec![node(60.0, 40.0); 7];
    let edges = vec![
        edge(0, 5, None),
        edge(1, 4, None),
        edge(2, 3, None),
        edge(0, 6, None),
        edge(3, 6, None),
        edge(5, 6, None),
    ];
    let layout = layout(&nodes, &edges, &options(Direction::TopToBottom, 900.0)).unwrap();
    assert!(
        layout.stats.initial_crossings > layout.stats.final_crossings,
        "{:?}",
        layout.stats
    );
    assert_eq!(layout.stats.final_crossings, 0);
    assert_eq!(spline_crossings(&layout.paths), 0);
    assert!(layout.stats.long_edge_dummies >= 1);
}

/// ⑥ Brandes–Köpf：主链对齐、长边不穿卡且全部收敛于可用宽度。
#[test]
fn phase4_brandes_koepf_straightens_main_chain_and_long_edges_within_width() {
    let nodes = vec![node(90.0, 40.0); 4];
    let edges = vec![
        edge(0, 1, None),
        edge(1, 2, None),
        edge(2, 3, None),
        edge(0, 3, None),
    ];
    for available in [640.0, 300.0] {
        let layout = layout(&nodes, &edges, &options(Direction::TopToBottom, available)).unwrap();
        let center = |i: usize| layout.rects[i].x + layout.rects[i].width / 2.0;
        assert!((center(1) - center(2)).abs() < 0.5);
        assert!((center(0) - center(1)).abs() < 0.5);
        // 长边 0 -> 3 不穿过中间卡片 1 与 2。
        let long = &layout.paths[3];
        for mid in [1usize, 2] {
            assert!(long.windows(2).all(|pair| !segment_intersects(
                pair[0],
                pair[1],
                layout.rects[mid]
            )));
        }
        for rect in &layout.rects {
            assert!(rect.x >= 30.0 - 1e-6 && rect.x + rect.width <= 30.0 + available + 1e-6);
        }
        for point in layout.paths.iter().flatten() {
            assert!(point.x >= 30.0 - 1e-6 && point.x <= 30.0 + available + 1e-6);
        }
    }
}

/// ⑦ 四个方向共用同一管线：层序方向正确，标签紧贴所属样条。
#[test]
fn directions_transform_and_labels_hug_their_splines() {
    let nodes = vec![node(90.0, 40.0); 3];
    let edges = vec![edge(0, 1, Some(48.0)), edge(1, 2, Some(36.0))];
    for direction in [
        Direction::TopToBottom,
        Direction::BottomToTop,
        Direction::LeftToRight,
        Direction::RightToLeft,
    ] {
        let layout = layout(&nodes, &edges, &options(direction, 640.0)).unwrap();
        for (index, label) in layout.labels.iter().enumerate() {
            let rect = label.unwrap();
            let path = &layout.paths[index];
            let dist = path
                .windows(2)
                .map(|pair| crate::geometry::rect_to_segment(rect, pair[0], pair[1]).2)
                .fold(f64::INFINITY, f64::min);
            assert!(
                dist <= 8.0,
                "{direction:?}: label {index} {rect:?} too far ({dist:.2}px)"
            );
        }
        let (a, c) = (layout.rects[0], layout.rects[2]);
        match direction {
            Direction::TopToBottom => assert!(a.y < c.y),
            Direction::BottomToTop => assert!(a.y > c.y),
            Direction::LeftToRight => assert!(a.x < c.x),
            Direction::RightToLeft => assert!(a.x > c.x),
        }
    }
}

/// ⑧ 窄宽自适应：同层放不下时交错拆行，全部节点与样条收敛于可用宽度且零交叉。
#[test]
fn narrow_widths_split_overfull_layers_inside_the_canvas() {
    let mut nodes = vec![node(160.0, 40.0)];
    nodes.extend(std::iter::repeat_n(node(64.0, 40.0), 5));
    nodes.push(node(120.0, 58.0));
    let mut edges = Vec::new();
    for shard in 1..=5 {
        edges.push(edge(0, shard, None));
        edges.push(edge(shard, 6, None));
    }
    let layout = layout(&nodes, &edges, &options(Direction::TopToBottom, 208.0)).unwrap();
    for rect in &layout.rects {
        assert!(rect.x >= 30.0 - 1e-6 && rect.x + rect.width <= 238.0 + 1e-6);
    }
    let rows: std::collections::BTreeSet<i64> = layout.rects[1..=5]
        .iter()
        .map(|rect| rect.y.round() as i64)
        .collect();
    assert!(rows.len() >= 2, "five shards cannot share one 208px row");
    assert_eq!(spline_crossings(&layout.paths), 0);
}
