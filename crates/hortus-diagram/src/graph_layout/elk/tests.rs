//! ELK Layered 五阶段单元测试：破环、虚拟节点注入、交叉最小化、Brandes–Köpf
//! 对齐与层间正交轨道分配。全部用合成小图断言结构与几何性质。

use super::layer::{Expansion, Kind, LayerEdge};
use super::*;
use crate::graph::{Direction, Shape};

fn node(width: f64, height: f64) -> ElkNode {
    ElkNode {
        width,
        height,
        shape: Shape::Rounded,
    }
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

fn on_boundary(rect: Rect, point: Point) -> bool {
    let inside_x = point.x >= rect.x - 0.5 && point.x <= rect.x + rect.width + 0.5;
    let inside_y = point.y >= rect.y - 0.5 && point.y <= rect.y + rect.height + 0.5;
    let near_edge = (point.x - rect.x).abs() < 0.5
        || (point.x - rect.x - rect.width).abs() < 0.5
        || (point.y - rect.y).abs() < 0.5
        || (point.y - rect.y - rect.height).abs() < 0.5;
    inside_x && inside_y && near_edge
}

fn orthogonal(path: &[Point]) -> bool {
    path.windows(2)
        .all(|pair| (pair[0].x - pair[1].x).abs() < 1e-6 || (pair[0].y - pair[1].y).abs() < 1e-6)
}

fn crossings(paths: &[Vec<Point>]) -> usize {
    let mut count = 0;
    for i in 0..paths.len() {
        for j in i + 1..paths.len() {
            for a in paths[i].windows(2) {
                for b in paths[j].windows(2) {
                    let ah = (a[0].y - a[1].y).abs() < 1e-6;
                    let bh = (b[0].y - b[1].y).abs() < 1e-6;
                    if ah == bh {
                        continue;
                    }
                    let (h, v) = if ah { (a, b) } else { (b, a) };
                    if v[0].x > h[0].x.min(h[1].x) + 1e-3
                        && v[0].x < h[0].x.max(h[1].x) - 1e-3
                        && h[0].y > v[0].y.min(v[1].y) + 1e-3
                        && h[0].y < v[0].y.max(v[1].y) - 1e-3
                    {
                        count += 1;
                    }
                }
            }
        }
    }
    count
}

/// ① 破环：2/3 环各只反转一条边，回边保留并在输出时还原方向与端点；自环单独闭合。
#[test]
fn phase1_greedy_cycle_breaking_reverses_without_dropping() {
    let two = cycle::reversed_edges(2, &[(0, 1), (1, 0)]);
    assert_eq!(two.iter().filter(|r| **r).count(), 1);
    let three = cycle::reversed_edges(3, &[(0, 1), (1, 2), (2, 0)]);
    assert_eq!(three, vec![false, false, true]);
    let with_loop = cycle::reversed_edges(2, &[(0, 0), (0, 1)]);
    assert_eq!(with_loop, vec![false, false]);

    let nodes = vec![node(80.0, 40.0); 3];
    let edges = vec![
        edge(0, 1, None),
        edge(1, 2, Some(40.0)),
        edge(2, 0, Some(52.0)),
        edge(1, 1, Some(30.0)),
    ];
    let layout = layout(&nodes, &edges, &options(Direction::TopToBottom, 640.0)).unwrap();
    assert_eq!(layout.reversed, vec![false, false, true, false]);
    for (index, edge) in edges.iter().enumerate() {
        let path = &layout.paths[index];
        assert!(path.len() >= 2, "edge {index} dropped");
        assert!(orthogonal(path), "edge {index} not orthogonal: {path:?}");
        assert!(
            on_boundary(layout.rects[edge.from], path[0]),
            "edge {index} must start at its source {path:?}"
        );
        assert!(
            on_boundary(layout.rects[edge.to], *path.last().unwrap()),
            "edge {index} must end at its target {path:?}"
        );
        assert_eq!(layout.labels[index].is_some(), edge.label.is_some());
    }
    // 回边在 TB 中自下而上：起点在源节点顶边，箭头指向目标底边。
    let back = &layout.paths[2];
    assert!((back[0].y - layout.rects[2].y).abs() < 0.5);
    let target = layout.rects[0];
    assert!((back.last().unwrap().y - (target.y + target.height)).abs() < 0.5);
    // 自环沿右侧闭合且首尾都在同一节点。
    let self_loop = &layout.paths[3];
    assert_eq!(self_loop.len(), 4);
    assert!(self_loop[1].x > layout.rects[1].x + layout.rects[1].width);
}

/// ② 长边虚拟节点与标签虚拟节点：短标签边获得专属标签层，长边逐层插入虚拟节点，
/// 平行与双向带标签边各占独立标签槽。
#[test]
fn phase2_long_edge_and_label_dummies_are_injected() {
    let layer_edge = |upper, lower, label: Option<f64>, reversed| LayerEdge {
        upper,
        lower,
        label: label.map(|width| (width, 22.0)),
        routed: true,
        reversed,
    };
    // 0 -> 1 两条平行带标签边、1 -> 0 带标签回边、0 -> 2 跨两层的无标签长边。
    let edges = [
        layer_edge(0, 1, Some(50.0), false),
        layer_edge(0, 1, Some(60.0), false),
        layer_edge(0, 1, Some(44.0), true),
        layer_edge(1, 2, None, false),
        layer_edge(0, 2, None, false),
    ];
    let arcs: Vec<(usize, usize)> = edges.iter().map(|e| (e.upper, e.lower)).collect();
    let base = layer::assign_layers(3, &arcs);
    assert_eq!(base, vec![0, 1, 2]);
    let expansion = Expansion::initial(&base, &edges);
    assert_eq!(expansion.label_rows, vec![1, 0]);
    let plan = layer::plan(&base, &edges, &expansion);
    assert_eq!(plan.layer_count, 4);
    assert!(plan.is_label_layer[1]);
    let sizes = vec![(80.0, 40.0); 3];
    let margins = vec![(0.0, 0.0); 3];
    let graph = layer::build(&sizes, &margins, &edges, &plan);
    let mut labels: Vec<usize> = graph
        .nodes
        .iter()
        .filter_map(|n| match n.kind {
            Kind::Label(edge) => Some(edge),
            _ => None,
        })
        .collect();
    labels.sort_unstable();
    assert_eq!(labels, vec![0, 1, 2], "每条带标签边各有独立标签节点");
    let mut long: Vec<(usize, usize)> = graph
        .nodes
        .iter()
        .filter_map(|n| match n.kind {
            Kind::LongEdge(edge) => Some((edge, n.layer)),
            _ => None,
        })
        .collect();
    long.sort_unstable();
    // 0 -> 2 跨越标签层与节点 1 所在层，各插入一个长边虚拟节点。
    assert_eq!(long, vec![(4, 1), (4, 2)]);
    for (index, chain) in graph.chains.iter().enumerate() {
        let chain = chain.as_ref().unwrap();
        for pair in chain.windows(2) {
            assert_eq!(
                graph.nodes[pair[0]].layer + 1,
                graph.nodes[pair[1]].layer,
                "edge {index} chain must advance one layer per segment"
            );
        }
    }
    // 标签节点以真实宽度参与层内间距；回边标签节点同样就位。
    assert!(
        graph
            .nodes
            .iter()
            .any(|n| n.kind == Kind::Label(1) && n.size_u == 60.0)
    );
    assert!(graph.edge_weak[2], "回边是弱对齐边");
}

/// ③ 含虚拟节点的交叉最小化：相对插入序严格下降。
#[test]
fn phase3_crossing_minimization_strictly_improves_initial_order() {
    // 上层 0、1、2 分别连到下层 5、4、3：按源码插入序三条边两两交叉，
    // 另有跨层长边 0 -> 6 一并参与排序。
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
    assert_eq!(crossings(&layout.paths), 0);
    assert!(layout.stats.long_edge_dummies >= 1);
}

/// ④ Brandes–Köpf：长边虚拟链被拉直，主链竖直对齐，整体不超出可用宽度。
#[test]
fn phase4_brandes_koepf_straightens_long_edges_within_width() {
    // 0 -> 1 -> 2 -> 3 主链，0 -> 3 长边跨两个中间层。
    let nodes = vec![node(90.0, 40.0); 4];
    let edges = vec![
        edge(0, 1, None),
        edge(1, 2, None),
        edge(2, 3, None),
        edge(0, 3, None),
    ];
    for available in [640.0, 300.0] {
        let layout = layout(&nodes, &edges, &options(Direction::TopToBottom, available)).unwrap();
        // 长边在中间层保持一条竖直通道：存在一段竖线完整穿越两个中间层。
        let long = &layout.paths[3];
        let spanned = layout.rects[2].y + layout.rects[2].height - layout.rects[1].y;
        assert!(
            long.windows(2)
                .any(|pair| (pair[0].x - pair[1].x).abs() < 1e-6
                    && (pair[0].y - pair[1].y).abs() >= spanned - 0.5),
            "long edge not straight through the middle layers: {long:?}"
        );
        // 主链节点中心对齐成一条竖轴。
        let center = |i: usize| layout.rects[i].x + layout.rects[i].width / 2.0;
        assert!((center(1) - center(2)).abs() < 0.5);
        assert!((center(0) - center(1)).abs() < 0.5);
        for rect in &layout.rects {
            assert!(rect.x >= 30.0 - 1e-6 && rect.x + rect.width <= 30.0 + available + 1e-6);
        }
        for point in layout.paths.iter().flatten() {
            assert!(point.x >= 30.0 - 1e-6 && point.x <= 30.0 + available + 1e-6);
        }
    }
}

/// ⑤ 层间正交轨道：同一走廊的多条横段按依赖图分配互不重叠的离散轨道，
/// 轨道间距 ≥ 10px 且无无谓交叉；端口在源节点底边有序分离。
#[test]
fn phase5_orthogonal_tracks_are_distinct_and_cross_free() {
    let nodes = vec![
        node(300.0, 40.0),
        node(80.0, 40.0),
        node(80.0, 40.0),
        node(80.0, 40.0),
        node(80.0, 40.0),
    ];
    let edges = vec![
        edge(0, 1, None),
        edge(0, 2, None),
        edge(0, 3, None),
        edge(0, 4, None),
    ];
    let layout = layout(&nodes, &edges, &options(Direction::TopToBottom, 640.0)).unwrap();
    assert_eq!(crossings(&layout.paths), 0);
    let mut horizontals: Vec<(f64, f64, f64)> = Vec::new();
    for path in &layout.paths {
        assert!(orthogonal(path));
        for pair in path.windows(2) {
            if (pair[0].y - pair[1].y).abs() < 1e-6 && (pair[0].x - pair[1].x).abs() > 1e-6 {
                horizontals.push((
                    pair[0].y,
                    pair[0].x.min(pair[1].x),
                    pair[0].x.max(pair[1].x),
                ));
            }
        }
    }
    assert!(horizontals.len() >= 2, "fan-out must need jogs");
    for (i, a) in horizontals.iter().enumerate() {
        for b in &horizontals[i + 1..] {
            if a.1.max(b.1) < a.2.min(b.2) {
                assert!(
                    (a.0 - b.0).abs() >= 10.0 - 1e-6,
                    "overlapping jogs share a track: {a:?} {b:?}"
                );
            }
        }
    }
    let mut ports: Vec<f64> = layout.paths.iter().map(|p| p[0].x).collect();
    ports.sort_by(f64::total_cmp);
    assert!(ports.windows(2).all(|pair| pair[1] - pair[0] >= 6.0));
}

/// 端口分布：强端口围绕中点对称、间距跟随对端展开；弱边（回边）端口按对端几何
/// 放在强端口组外侧，单个强端口直接对准对端以拉直。
#[test]
fn ports_follow_straight_targets_and_spread_symmetrically() {
    let straight = routing::distribute(100.0, 30.0, &[(100.0, false), (140.0, true)], 12.0);
    assert_eq!(straight, vec![100.0, 130.0]);
    let compact = routing::distribute(100.0, 30.0, &[(100.0, false), (104.0, false)], 12.0);
    assert_eq!(compact, vec![94.0, 106.0]);
    let spread = routing::distribute(
        0.0,
        40.0,
        &[
            (-300.0, false),
            (-100.0, false),
            (0.0, false),
            (100.0, false),
            (300.0, false),
        ],
        12.0,
    );
    assert_eq!(spread, vec![-40.0, -20.0, 0.0, 20.0, 40.0]);
}

/// 四个方向共用同一管线：坐标变换后层序方向正确，标签胶囊中心骑在所属边线上。
#[test]
fn directions_transform_and_labels_ride_their_edges() {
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
            let center = Point {
                x: rect.x + rect.width / 2.0,
                y: rect.y + rect.height / 2.0,
            };
            let on_line = path.windows(2).any(|pair| {
                let (lo_x, hi_x) = (pair[0].x.min(pair[1].x), pair[0].x.max(pair[1].x));
                let (lo_y, hi_y) = (pair[0].y.min(pair[1].y), pair[0].y.max(pair[1].y));
                center.x >= lo_x - 1.0
                    && center.x <= hi_x + 1.0
                    && center.y >= lo_y - 1.0
                    && center.y <= hi_y + 1.0
            });
            assert!(
                on_line,
                "{direction:?}: label {index} {rect:?} off {path:?}"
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

/// 窄宽自适应：同层放不下时交错拆行，全部节点仍落在可用宽度内。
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
    assert_eq!(crossings(&layout.paths), 0);
}
