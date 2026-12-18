//! Phase 5 · 层间正交轨道布线与骑线居中标签。
//!
//! 借鉴 ELK `OrthogonalRoutingGenerator`：
//!
//! 1. 端口按 `FIXED_ORDER` 思想在形状安全跨度内有序分布：同侧端口按对端坐标
//!    单调排序，正向端口围绕边中点对称展开、单端口直接对准对端以拉直，回边与
//!    反馈支路端口按几何就近放在外侧；
//! 2. 每对相邻层之间的走廊内，需要横向拐折的线段构成依赖图：按两种上下次序
//!    各自产生的交叉/叠线数建立次序约束，确定性破环后做拓扑编号，得到离散轨道；
//! 3. 走廊高度由真实轨道数、箭头净空与标签层净空精确撑开，稀疏层保持紧凑；
//! 4. 标签虚拟节点的中心即标签胶囊中心，胶囊天然骑在所属边的直线段上；
//! 5. 自环沿层内轴正向侧（TB/BT 右侧、LR/RL 下侧）闭合，并为标签预留外延。

use super::cycle::greedy_linear_order;
use super::layer::{Kind, Layered};
use super::{Spacing, Transform};
use crate::graph::Shape;
use crate::{Point, Rect};

/// 布线所需的组件内信息。
pub(crate) struct RouteInput<'a> {
    pub graph: &'a Layered,
    pub u: &'a [f64],
    pub shapes: &'a [Shape],
    /// 每个真实节点层间两侧的安全端口半幅。
    pub half_spans: &'a [f64],
    /// 每个真实节点层内轴正向侧（自环侧）的安全端口半幅。
    pub loop_spans: &'a [f64],
    pub edges: &'a [RouteEdgeInfo],
    pub spacing: Spacing,
    pub transform: Transform,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RouteEdgeInfo {
    pub from: usize,
    pub to: usize,
    pub reversed: bool,
    pub visible: bool,
    pub start_marker: bool,
    pub end_marker: bool,
    /// 真实标签胶囊尺寸（宽、高）。
    pub label: Option<(f64, f64)>,
    /// 自环在所属节点上的序号。
    pub loop_index: usize,
}

pub(crate) struct RouteOutput {
    pub rects: Vec<Rect>,
    pub paths: Vec<Vec<Point>>,
    pub labels: Vec<Option<Rect>>,
    pub size: (f64, f64),
}

#[derive(Clone, Copy, Debug)]
struct Segment {
    edge: usize,
    upper: usize,
    lower: usize,
    corridor: usize,
    top: f64,
    bottom: f64,
    track: Option<usize>,
    arrow_top: bool,
    arrow_bottom: bool,
}

impl Segment {
    fn is_jog(&self) -> bool {
        (self.top - self.bottom).abs() > 1e-6
    }
    fn lo(&self) -> f64 {
        self.top.min(self.bottom)
    }
    fn hi(&self) -> f64 {
        self.top.max(self.bottom)
    }
}

/// 自环相对节点层内轴正向边缘的伸出距离与所需外延。
pub(crate) fn loop_reach(index: usize, label: Option<(f64, f64)>, vertical: bool) -> (f64, f64) {
    let base = 18.0 + 14.0 * index as f64;
    match label {
        None => (base, base + 6.0),
        Some((width, height)) => {
            let half = if vertical { width / 2.0 } else { height / 2.0 };
            let reach = base.max(half + 18.0);
            (reach, reach + half + 6.0)
        }
    }
}

/// 端口分布（`FIXED_ORDER`）：`others` 为按对端坐标排序的 `(对端坐标, 是否弱边)`。
///
/// 正向（强）端口围绕边中点对称分布，间距跟随对端的展开程度，但不小于
/// `min_gap`、不越出安全半幅；只有一个强端口时直接对准对端以拉直。回边与反馈
/// 支路（弱边）端口按对端几何就近放在强端口组外侧；放不下时整体对称均分。
pub(crate) fn distribute(center: f64, half: f64, others: &[(f64, bool)], min_gap: f64) -> Vec<f64> {
    let count = others.len();
    if count == 0 {
        return Vec::new();
    }
    let lo = center - half;
    let hi = center + half;
    let symmetric = |values: &[f64]| -> Vec<f64> {
        let k = values.len();
        if k == 1 {
            return vec![values[0].clamp(lo, hi)];
        }
        let cap = 2.0 * half / (k - 1) as f64;
        let natural = (values[k - 1] - values[0]) / (k - 1) as f64;
        let gap = natural.max(min_gap).min(cap);
        (0..k)
            .map(|i| center + (i as f64 - (k - 1) as f64 / 2.0) * gap)
            .collect()
    };
    let strong: Vec<f64> = others.iter().filter(|o| !o.1).map(|o| o.0).collect();
    if strong.len() == count || strong.is_empty() {
        let values: Vec<f64> = others.iter().map(|o| o.0).collect();
        return symmetric(&values);
    }
    let strong_ports = symmetric(&strong);
    let mut ports = Vec::with_capacity(count);
    let mut next_strong = strong_ports.iter();
    for other in others {
        ports.push(if other.1 {
            other.0.clamp(lo, hi)
        } else {
            *next_strong.next().expect("strong port")
        });
    }
    let gap = min_gap.min(2.0 * half / (count - 1) as f64);
    // 只推弱端口：先自左向右、再自右向左满足最小间距。
    for index in 1..count {
        if others[index].1 && ports[index] < ports[index - 1] + gap {
            ports[index] = ports[index - 1] + gap;
        }
    }
    for index in (0..count - 1).rev() {
        if others[index].1 && ports[index] > ports[index + 1] - gap {
            ports[index] = ports[index + 1] - gap;
        }
    }
    let valid = ports.windows(2).all(|pair| pair[1] - pair[0] >= gap - 1e-6)
        && ports.iter().all(|p| *p >= lo - 1e-6 && *p <= hi + 1e-6);
    if valid {
        ports
    } else {
        let values: Vec<f64> = others.iter().map(|o| o.0).collect();
        symmetric(&values)
    }
}

const PORT_GAP: f64 = 12.0;

pub(crate) fn route(input: &RouteInput<'_>) -> RouteOutput {
    let graph = input.graph;
    let u = input.u;
    let spacing = input.spacing;
    let layer_count = graph.layers.len();

    // ---- 1. 线段与端口 ----
    let mut segments: Vec<Segment> = Vec::new();
    let mut edge_segments: Vec<Vec<usize>> = vec![Vec::new(); input.edges.len()];
    for (edge_index, chain) in graph.chains.iter().enumerate() {
        let Some(chain) = chain else { continue };
        let info = input.edges[edge_index];
        // 原始方向下的起点符号与终点符号映射到分层上下端。
        let (marker_upper, marker_lower) = if info.reversed {
            (info.end_marker, info.start_marker)
        } else {
            (info.start_marker, info.end_marker)
        };
        let last = chain.len() - 2;
        for (index, pair) in chain.windows(2).enumerate() {
            let id = segments.len();
            segments.push(Segment {
                edge: edge_index,
                upper: pair[0],
                lower: pair[1],
                corridor: graph.nodes[pair[0]].layer,
                top: u[pair[0]],
                bottom: u[pair[1]],
                track: None,
                arrow_top: index == 0 && marker_upper,
                arrow_bottom: index == last && marker_lower,
            });
            edge_segments[edge_index].push(id);
        }
    }
    let real_count = input.shapes.len();
    let mut lower_side: Vec<Vec<usize>> = vec![Vec::new(); real_count];
    let mut upper_side: Vec<Vec<usize>> = vec![Vec::new(); real_count];
    for (id, segment) in segments.iter().enumerate() {
        if let Kind::Real(node) = graph.nodes[segment.upper].kind {
            lower_side[node].push(id);
        }
        if let Kind::Real(node) = graph.nodes[segment.lower].kind {
            upper_side[node].push(id);
        }
    }
    for node in 0..real_count {
        for (is_lower, side) in [(true, &lower_side[node]), (false, &upper_side[node])] {
            if side.len() < 2 {
                continue;
            }
            let mut entries: Vec<(f64, usize, usize)> = side
                .iter()
                .map(|&id| {
                    let segment = &segments[id];
                    let other = if is_lower {
                        segment.lower
                    } else {
                        segment.upper
                    };
                    (u[other], segment.edge, id)
                })
                .collect();
            entries.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
            let others: Vec<(f64, bool)> = entries
                .iter()
                .map(|entry| (entry.0, graph.edge_weak[entry.1]))
                .collect();
            let ports = distribute(u[node], input.half_spans[node], &others, PORT_GAP);
            for ((_, _, id), port) in entries.iter().zip(ports) {
                if is_lower {
                    segments[*id].top = port;
                } else {
                    segments[*id].bottom = port;
                }
            }
        }
    }
    let span = |node: usize| {
        let half = input.half_spans[node];
        (u[node] - half, u[node] + half)
    };
    for id in 0..segments.len() {
        let segment = segments[id];
        let upper_real = match graph.nodes[segment.upper].kind {
            Kind::Real(node) if lower_side[node].len() == 1 => Some(node),
            _ => None,
        };
        let lower_real = match graph.nodes[segment.lower].kind {
            Kind::Real(node) if upper_side[node].len() == 1 => Some(node),
            _ => None,
        };
        match (upper_real, lower_real) {
            (Some(a), Some(b)) => {
                let (a_lo, a_hi) = span(a);
                let (b_lo, b_hi) = span(b);
                let (lo, hi) = (a_lo.max(b_lo), a_hi.min(b_hi));
                if lo <= hi {
                    let value = ((u[a] + u[b]) / 2.0).clamp(lo, hi);
                    segments[id].top = value;
                    segments[id].bottom = value;
                } else {
                    segments[id].top = u[b].clamp(a_lo, a_hi);
                    segments[id].bottom = u[a].clamp(b_lo, b_hi);
                }
            }
            (Some(a), None) => {
                let (lo, hi) = span(a);
                segments[id].top = segment.bottom.clamp(lo, hi);
            }
            (None, Some(b)) => {
                let (lo, hi) = span(b);
                segments[id].bottom = segment.top.clamp(lo, hi);
            }
            (None, None) => {}
        }
    }

    // ---- 2. 走廊轨道分配 ----
    let mut tracks_per_corridor = vec![0usize; layer_count.saturating_sub(1)];
    for corridor in 0..layer_count.saturating_sub(1) {
        let jogs: Vec<usize> = (0..segments.len())
            .filter(|&id| segments[id].corridor == corridor && segments[id].is_jog())
            .collect();
        if jogs.is_empty() {
            continue;
        }
        let inside = |x: f64, lo: f64, hi: f64| x > lo + 0.5 && x < hi - 0.5;
        let mut arcs: Vec<(usize, usize, f64)> = Vec::new();
        for i in 0..jogs.len() {
            for j in i + 1..jogs.len() {
                let a = segments[jogs[i]];
                let b = segments[jogs[j]];
                let margin = spacing.track * 0.6;
                if !(a.lo() < b.hi() + margin && b.lo() < a.hi() + margin) {
                    continue;
                }
                let above = |x: &Segment, y: &Segment| -> f64 {
                    let mut cost = 0.0;
                    if inside(x.bottom, y.lo(), y.hi()) {
                        cost += 1.0;
                    }
                    if inside(y.top, x.lo(), x.hi()) {
                        cost += 1.0;
                    }
                    if (x.bottom - y.top).abs() < 0.5 {
                        cost += 4.0;
                    }
                    cost
                };
                let ab = above(&a, &b);
                let ba = above(&b, &a);
                if ab < ba {
                    arcs.push((i, j, ba - ab));
                } else if ba < ab {
                    arcs.push((j, i, ab - ba));
                } else if (a.top, a.edge) <= (b.top, b.edge) {
                    arcs.push((i, j, 0.001));
                } else {
                    arcs.push((j, i, 0.001));
                }
            }
        }
        let order = greedy_linear_order(jogs.len(), &arcs);
        let mut by_order: Vec<usize> = (0..jogs.len()).collect();
        by_order.sort_by_key(|index| order[*index]);
        let mut slot = vec![0usize; jogs.len()];
        for &index in &by_order {
            for &(a, b, _) in &arcs {
                let (first, second) = if order[a] < order[b] { (a, b) } else { (b, a) };
                if second == index {
                    slot[index] = slot[index].max(slot[first] + 1);
                }
            }
        }
        for (index, id) in jogs.iter().enumerate() {
            segments[*id].track = Some(slot[index]);
        }
        tracks_per_corridor[corridor] = slot.iter().copied().max().unwrap_or(0) + 1;
    }

    // ---- 3. 层厚与走廊尺寸 ----
    let thickness: Vec<f64> = graph
        .layers
        .iter()
        .map(|layer| {
            layer
                .iter()
                .map(|node| graph.nodes[*node].size_v)
                .fold(0.0, f64::max)
        })
        .collect();
    let mut corridor_size = vec![0.0; layer_count.saturating_sub(1)];
    let mut corridor_lead = vec![0.0; layer_count.saturating_sub(1)];
    for corridor in 0..layer_count.saturating_sub(1) {
        let in_corridor: Vec<&Segment> = segments
            .iter()
            .filter(|segment| segment.corridor == corridor)
            .collect();
        let jog_arrow_top = in_corridor
            .iter()
            .any(|segment| segment.is_jog() && segment.arrow_top);
        let jog_arrow_bottom = in_corridor
            .iter()
            .any(|segment| segment.is_jog() && segment.arrow_bottom);
        let any_arrow = in_corridor
            .iter()
            .any(|segment| segment.arrow_top || segment.arrow_bottom);
        let label_adjacent = graph.label_layer[corridor] || graph.label_layer[corridor + 1];
        let top_clear = if jog_arrow_top {
            spacing.arrow_stub
        } else if graph.label_layer[corridor] {
            spacing.label_stub
        } else {
            spacing.stub
        };
        let bottom_clear = if jog_arrow_bottom {
            spacing.arrow_stub
        } else if graph.label_layer[corridor + 1] {
            spacing.label_stub
        } else {
            spacing.stub
        };
        let tracks = tracks_per_corridor[corridor];
        let needed = if tracks > 0 {
            top_clear + (tracks - 1) as f64 * spacing.track + bottom_clear
        } else {
            0.0
        };
        let minimum = if label_adjacent {
            if any_arrow {
                spacing.label_arrow_gap
            } else {
                spacing.label_gap
            }
        } else {
            spacing.layer
        };
        let size = needed.max(minimum);
        corridor_size[corridor] = size;
        corridor_lead[corridor] = top_clear + (size - needed).max(0.0) / 2.0;
    }
    let mut v_top = vec![0.0; layer_count];
    for layer in 1..layer_count {
        v_top[layer] = v_top[layer - 1] + thickness[layer - 1] + corridor_size[layer - 1];
    }
    let v_total = if layer_count == 0 {
        0.0
    } else {
        v_top[layer_count - 1] + thickness[layer_count - 1]
    };
    let v_center = |node: usize| {
        let layer = graph.nodes[node].layer;
        v_top[layer] + thickness[layer] / 2.0
    };
    let track_v = |segment: &Segment| {
        let corridor = segment.corridor;
        let start = v_top[corridor] + thickness[corridor];
        start + corridor_lead[corridor] + segment.track.unwrap_or(0) as f64 * spacing.track
    };

    // ---- 4. 坐标变换 ----
    let mut u_min = f64::INFINITY;
    let mut u_max = f64::NEG_INFINITY;
    for (index, node) in graph.nodes.iter().enumerate() {
        u_min = u_min.min(u[index] - node.size_u / 2.0 - node.margin_lo);
        u_max = u_max.max(u[index] + node.size_u / 2.0 + node.margin_hi);
    }
    if !u_min.is_finite() {
        u_min = 0.0;
        u_max = 0.0;
    }
    let transform = input.transform;
    let to_xy = |uu: f64, vv: f64| transform.point(uu - u_min, vv, v_total);
    let mut rects = Vec::with_capacity(real_count);
    for node in 0..real_count {
        let layered = &graph.nodes[node];
        let center = to_xy(u[node], v_center(node));
        let (width, height) = transform.real_size(layered.size_u, layered.size_v);
        rects.push(Rect {
            x: center.x - width / 2.0,
            y: center.y - height / 2.0,
            width,
            height,
        });
    }
    let port_point = |node: usize, port_u: f64, lower: bool| -> Point {
        let (vertical, positive) = transform.side(lower);
        let probe = to_xy(port_u, 0.0);
        let fixed = if vertical { probe.x } else { probe.y };
        crate::shape::port(input.shapes[node], rects[node], vertical, fixed, positive)
    };

    // ---- 5. 路径与标签 ----
    let mut paths = vec![Vec::new(); input.edges.len()];
    let mut labels = vec![None; input.edges.len()];
    for (edge_index, chain) in graph.chains.iter().enumerate() {
        let Some(chain) = chain else { continue };
        let ids = &edge_segments[edge_index];
        let Kind::Real(first) = graph.nodes[chain[0]].kind else {
            continue;
        };
        let Kind::Real(last) = graph.nodes[*chain.last().unwrap()].kind else {
            continue;
        };
        let mut points = vec![port_point(first, segments[ids[0]].top, true)];
        for id in ids {
            let segment = &segments[*id];
            if segment.is_jog() {
                let v = track_v(segment);
                points.push(to_xy(segment.top, v));
                points.push(to_xy(segment.bottom, v));
            }
        }
        points.push(port_point(
            last,
            segments[*ids.last().unwrap()].bottom,
            false,
        ));
        let mut points = simplify(points);
        if input.edges[edge_index].reversed {
            points.reverse();
        }
        paths[edge_index] = points;
        if let Some((width, height)) = input.edges[edge_index].label
            && let Some(&label_node) = chain
                .iter()
                .find(|node| matches!(graph.nodes[**node].kind, Kind::Label(_)))
        {
            let center = to_xy(u[label_node], v_center(label_node));
            labels[edge_index] = Some(Rect {
                x: center.x - width / 2.0,
                y: center.y - height / 2.0,
                width,
                height,
            });
        }
    }
    // 自环：层内轴正向侧闭合。
    for (edge_index, info) in input.edges.iter().enumerate() {
        if !info.visible || info.from != info.to || info.from >= real_count {
            continue;
        }
        let node = info.from;
        let layered = &graph.nodes[node];
        let (reach, _) = loop_reach(info.loop_index, info.label, transform.vertical());
        let d = (PORT_GAP)
            .min(layered.size_v * 0.3)
            .min(input.loop_spans[node]);
        let edge_u = u[node] + layered.size_u / 2.0;
        let vc = v_center(node);
        let (vertical, positive) = transform.loop_side();
        let side_point = |vv: f64| {
            let probe = to_xy(edge_u, vv);
            let fixed = if vertical { probe.x } else { probe.y };
            crate::shape::port(input.shapes[node], rects[node], vertical, fixed, positive)
        };
        let out_port = side_point(vc + d);
        let in_port = side_point(vc - d);
        let points = vec![
            out_port,
            to_xy(edge_u + reach, vc + d),
            to_xy(edge_u + reach, vc - d),
            in_port,
        ];
        paths[edge_index] = points;
        if let Some((width, height)) = info.label {
            let center = to_xy(edge_u + reach, vc);
            labels[edge_index] = Some(Rect {
                x: center.x - width / 2.0,
                y: center.y - height / 2.0,
                width,
                height,
            });
        }
    }
    RouteOutput {
        rects,
        paths,
        labels,
        size: transform.real_size(u_max - u_min, v_total),
    }
}

fn simplify(points: Vec<Point>) -> Vec<Point> {
    let mut result: Vec<Point> = Vec::with_capacity(points.len());
    for point in points {
        if result
            .last()
            .is_some_and(|last| (last.x - point.x).abs() < 1e-6 && (last.y - point.y).abs() < 1e-6)
        {
            continue;
        }
        while result.len() >= 2 {
            let a = result[result.len() - 2];
            let b = result[result.len() - 1];
            let collinear = ((a.x - b.x).abs() < 1e-6 && (b.x - point.x).abs() < 1e-6)
                || ((a.y - b.y).abs() < 1e-6 && (b.y - point.y).abs() < 1e-6);
            if collinear {
                result.pop();
            } else {
                break;
            }
        }
        result.push(point);
    }
    result
}
