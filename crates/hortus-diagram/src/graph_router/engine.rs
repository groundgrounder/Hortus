//! 几何级共享正交布线引擎。
//!
//! 输入与具体图型解耦：画布、节点矩形（卡片或容器）、软障碍、已有连线、边与端口
//! 约束。容器只对两端点的祖先（几何包含端点）与端点自身开放，其余容器与全部卡片
//! 都是硬障碍。走廊按经过边数生成平行泳道，A* 代价为长度 + 转折 + 软障碍 +
//! 交叉/叠线惩罚；有界的拆线重布只针对仍有冲突的边。标签由共享放置器按真实
//! 折线放置。

use super::label::{LabelQuery, place_label_relaxed};
use super::simplify;
use crate::geometry::segment_intersects;
use crate::{Point, Rect, Shape};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

const TURN: f64 = 24.0;
const SOFT: f64 = 300.0;
const CROSS: f64 = 900.0;
const OVERLAP: f64 = 20_000.0;
const HARD: f64 = 200_000.0;
/// 非首选端口组合的固定代价，避免为局部小阻塞轻易换侧。
const ALTERNATE_SIDE: f64 = 60.0;
/// 单次 A* 的最大出堆次数；超出视为无路，转入回退。
const MAX_POPS: usize = 250_000;
/// 网格单元上限；超过时只保留走廊中线。
const MAX_CELLS: usize = 240_000;
/// 拆线重布的轮数与每轮边数上限。
const REROUTE_ROUNDS: usize = 2;
const REROUTE_EDGES: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PortSide {
    Top,
    Bottom,
    Left,
    Right,
}

impl PortSide {
    fn vertical(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    fn positive(self) -> bool {
        matches!(self, Self::Bottom | Self::Right)
    }

    fn index(self) -> usize {
        match self {
            Self::Top => 0,
            Self::Bottom => 1,
            Self::Left => 2,
            Self::Right => 3,
        }
    }
}

/// 端口约束分层：`Fixed` 为源码声明的硬端口；`Auto` 按相对位置推荐出入口，
/// 被阻塞时只尝试面向对端的相邻侧，不做 180° 反向绕行。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PortRule {
    Fixed(PortSide),
    Auto,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RouteNode {
    pub rect: Rect,
    pub shape: Shape,
    /// 容器只对祖先/端点边开放，对其余边为硬障碍。
    pub container: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RouteEdge {
    pub from: usize,
    pub to: usize,
    pub from_port: PortRule,
    pub to_port: PortRule,
    /// 标签文字宽度与胶囊高度。
    pub label: Option<(f64, f64)>,
}

pub(crate) struct GeometricRequest<'a> {
    pub canvas: (f64, f64),
    pub nodes: &'a [RouteNode],
    /// 标题栏等软障碍：可穿越但计入代价，标签不可压盖。
    pub soft: &'a [Rect],
    /// 已绘制的连线，视为不可共用的通道。
    pub existing_paths: &'a [Vec<Point>],
    pub existing_labels: &'a [Rect],
    pub edges: &'a [RouteEdge],
    /// 同侧相邻端口的最大中心间距。
    pub port_gap: f64,
    /// 标签胶囊按优先级尝试的水平内边距。
    pub label_pads: &'a [f64],
}

pub(crate) struct GeometricRoutes {
    pub paths: Vec<Vec<Point>>,
    pub labels: Vec<Option<Rect>>,
}

#[derive(Clone, Copy)]
struct Metrics {
    margin: f64,
    stub: f64,
    gap: f64,
    lane: f64,
}

#[derive(Clone, Copy)]
struct Port {
    side: PortSide,
    point: Point,
    stub: Point,
}

pub(crate) fn route_geometric(request: &GeometricRequest<'_>) -> GeometricRoutes {
    let (width, height) = request.canvas;
    let narrow = width < 220.0;
    let metrics = Metrics {
        margin: if narrow { 3.0 } else { 6.0 },
        stub: if narrow { 4.0 } else { 10.0 },
        gap: if narrow { 4.0 } else { 8.0 },
        lane: if narrow { 4.0 } else { 7.0 },
    };
    let edges = request.edges;
    let candidates: Vec<Vec<(PortSide, PortSide)>> = edges
        .iter()
        .map(|edge| side_candidates(request.nodes, edge))
        .collect();
    let ports = plan_ports(request, &candidates, metrics);
    let mut grid = Grid::new(request, &ports, metrics);
    for path in request.existing_paths {
        let cells = grid.cells_of(path);
        grid.occupy(&cells, Owner::FOREIGN, 1);
    }
    let mut order: Vec<usize> = (0..edges.len()).collect();
    order.sort_by(|a, b| {
        let fixed = |i: usize| {
            matches!(edges[i].from_port, PortRule::Fixed(_))
                || matches!(edges[i].to_port, PortRule::Fixed(_))
        };
        let distance = |i: usize| {
            let (from, to) = (
                request.nodes[edges[i].from].rect,
                request.nodes[edges[i].to].rect,
            );
            let (a, b) = (center(from), center(to));
            (a.x - b.x).abs() + (a.y - b.y).abs()
        };
        fixed(*b)
            .cmp(&fixed(*a))
            .then(distance(*a).total_cmp(&distance(*b)))
            .then(a.cmp(b))
    });
    let mut routes: Vec<Routed> = vec![Routed::default(); edges.len()];
    for &index in &order {
        let routed = route_edge(request, &grid, &ports, index, false);
        grid.occupy(&routed.cells, owner(index), 1);
        routes[index] = routed;
    }
    // 有界拆线重布：只针对仍有交叉、叠线或软障碍代价的边，逐条重搜并只接受改进。
    for _ in 0..REROUTE_ROUNDS {
        let mut conflicted: Vec<usize> = (0..edges.len())
            .filter(|i| routes[*i].penalty > 0.5)
            .collect();
        if conflicted.is_empty() {
            break;
        }
        conflicted.sort_by(|a, b| {
            routes[*b]
                .penalty
                .total_cmp(&routes[*a].penalty)
                .then(a.cmp(b))
        });
        let mut improved = false;
        for &index in conflicted.iter().take(REROUTE_EDGES) {
            grid.occupy(&routes[index].cells, owner(index), -1);
            let current = grid.path_penalty(&routes[index].cells, owner(index));
            let candidate = route_edge(request, &grid, &ports, index, true);
            if candidate.penalty + 0.5 < current {
                routes[index] = candidate;
                improved = true;
            } else {
                routes[index].penalty = current;
            }
            grid.occupy(&routes[index].cells, owner(index), 1);
        }
        if !improved {
            break;
        }
        // 其它边的代价随占用变化，重新评估以决定下一轮对象。
        for index in 0..edges.len() {
            grid.occupy(&routes[index].cells, owner(index), -1);
            routes[index].penalty = grid.path_penalty(&routes[index].cells, owner(index));
            grid.occupy(&routes[index].cells, owner(index), 1);
        }
    }
    let paths: Vec<Vec<Point>> = routes.into_iter().map(|routed| routed.points).collect();
    let paths: Vec<Vec<Point>> = paths
        .into_iter()
        .map(|path| clamp_points(simplify(path), width, height))
        .collect();
    let labels = place_labels(request, &paths);
    GeometricRoutes { paths, labels }
}

fn center(rect: Rect) -> Point {
    Point {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    }
}

fn contains(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x - 0.5
        && inner.y >= outer.y - 0.5
        && inner.x + inner.width <= outer.x + outer.width + 0.5
        && inner.y + inner.height <= outer.y + outer.height + 0.5
}

fn owner(index: usize) -> Owner {
    Owner { edge: index as u64 }
}

/// 按两端相对位置给出候选端口组合；首项为首选。硬端口只保留声明侧。
fn side_candidates(nodes: &[RouteNode], edge: &RouteEdge) -> Vec<(PortSide, PortSide)> {
    use PortSide::*;
    let from = nodes[edge.from].rect;
    let to = nodes[edge.to].rect;
    let (a, b) = (center(from), center(to));
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let below = to.y >= from.y + from.height + 4.0;
    let above = to.y + to.height + 4.0 <= from.y;
    let right = to.x >= from.x + from.width + 4.0;
    let left = to.x + to.width + 4.0 <= from.x;
    let pairs: Vec<(PortSide, PortSide)> = if edge.from == edge.to {
        vec![(Right, Top), (Right, Bottom), (Left, Top), (Bottom, Right)]
    } else if below || above {
        let (out, inn) = if below { (Bottom, Top) } else { (Top, Bottom) };
        let toward = if dx >= 0.0 { Right } else { Left };
        let away_in = if dx >= 0.0 { Left } else { Right };
        let mut list = vec![(out, inn), (toward, inn), (out, away_in)];
        if right || left {
            list.push((toward, away_in));
        }
        // 同侧 U 形外绕作为最后备选。
        list.push((toward, toward));
        list
    } else if right || left {
        let (out, inn) = if right { (Right, Left) } else { (Left, Right) };
        let vertical = if dy >= 0.0 { Bottom } else { Top };
        let vertical_in = if dy >= 0.0 { Top } else { Bottom };
        vec![
            (out, inn),
            (vertical, vertical),
            (out, vertical_in),
            (vertical, inn),
        ]
    } else if dy.abs() >= dx.abs() {
        // 嵌套或贴合：沿较远轴的外侧通道连接。
        if dy >= 0.0 {
            vec![
                (Bottom, Bottom),
                (Right, Right),
                (Left, Left),
                (Bottom, Top),
            ]
        } else {
            vec![(Top, Top), (Right, Right), (Left, Left), (Top, Bottom)]
        }
    } else if dx >= 0.0 {
        vec![(Right, Right), (Bottom, Bottom), (Top, Top), (Right, Left)]
    } else {
        vec![(Left, Left), (Bottom, Bottom), (Top, Top), (Left, Right)]
    };
    let mut result: Vec<(PortSide, PortSide)> = Vec::new();
    let fixed_from = match edge.from_port {
        PortRule::Fixed(side) => Some(side),
        PortRule::Auto => None,
    };
    let fixed_to = match edge.to_port {
        PortRule::Fixed(side) => Some(side),
        PortRule::Auto => None,
    };
    let mut push = |pair: (PortSide, PortSide)| {
        if !result.contains(&pair) {
            result.push(pair);
        }
    };
    match (fixed_from, fixed_to) {
        (Some(f), Some(t)) => push((f, t)),
        (Some(f), None) => {
            for (_, t) in &pairs {
                push((f, *t));
            }
        }
        (None, Some(t)) => {
            for (f, _) in &pairs {
                push((*f, t));
            }
        }
        (None, None) => {
            for pair in pairs {
                push(pair);
            }
        }
    }
    result.truncate(4);
    result
}

/// 端口规划：首选侧按对端坐标排序后均分偏移；备选侧插在首选端口之间的空隙，
/// 预先写入网格坐标，保证换侧时端口互不重合。
fn plan_ports(
    request: &GeometricRequest<'_>,
    candidates: &[Vec<(PortSide, PortSide)>],
    metrics: Metrics,
) -> Vec<Vec<(Port, Port)>> {
    let nodes = request.nodes;
    let edges = request.edges;
    // (node, side) -> [(edge, outgoing)]
    let mut primary = BTreeMap::<(usize, usize), Vec<(usize, bool)>>::new();
    for (index, edge) in edges.iter().enumerate() {
        let (from_side, to_side) = candidates[index][0];
        primary
            .entry((edge.from, from_side.index()))
            .or_default()
            .push((index, true));
        primary
            .entry((edge.to, to_side.index()))
            .or_default()
            .push((index, false));
    }
    let side_of = |index: usize| -> PortSide {
        [
            PortSide::Top,
            PortSide::Bottom,
            PortSide::Left,
            PortSide::Right,
        ][index]
    };
    let other_center = |edge: usize, outgoing: bool| -> Point {
        let node = if outgoing {
            edges[edge].to
        } else {
            edges[edge].from
        };
        center(nodes[node].rect)
    };
    let mut offsets = BTreeMap::<(usize, bool, usize), f64>::new();
    let spacing_for = |rect: Rect, side: PortSide, count: usize| -> (f64, f64) {
        let length = if side.vertical() {
            rect.width
        } else {
            rect.height
        };
        let span = length * 0.32;
        let spacing = if count > 1 {
            (2.0 * span / (count - 1) as f64).min(request.port_gap)
        } else {
            request.port_gap
        };
        (spacing, span)
    };
    for (&(node, side_index), users) in &mut primary {
        let side = side_of(side_index);
        users.sort_by(|a, b| {
            let (pa, pb) = (other_center(a.0, a.1), other_center(b.0, b.1));
            let (ka, kb) = if side.vertical() {
                (pa.x, pb.x)
            } else {
                (pa.y, pb.y)
            };
            ka.total_cmp(&kb).then(a.cmp(b))
        });
        let (spacing, span) = spacing_for(nodes[node].rect, side, users.len());
        let count = users.len();
        for (position, &(edge, outgoing)) in users.iter().enumerate() {
            let offset =
                ((position as f64 - (count - 1) as f64 / 2.0) * spacing).clamp(-span, span);
            offsets.insert((edge, outgoing, side_index), offset);
        }
    }
    let alternate_offset = |edge: usize, outgoing: bool, node: usize, side: PortSide| -> f64 {
        let rect = nodes[node].rect;
        let users = primary.get(&(node, side.index()));
        let count = users.map_or(0, Vec::len);
        let (spacing, span) = spacing_for(rect, side, count + 1);
        if count == 0 {
            return 0.0;
        }
        // 按对端坐标插入首选端口序列，取相邻端口中点或序列外侧一个间距。
        let key = |p: Point| if side.vertical() { p.x } else { p.y };
        let mine = key(other_center(edge, outgoing));
        let used: Vec<(f64, f64)> = users
            .into_iter()
            .flatten()
            .map(|(e, o)| (key(other_center(*e, *o)), offsets[&(*e, *o, side.index())]))
            .collect();
        let after = used
            .iter()
            .position(|(k, _)| *k > mine)
            .unwrap_or(used.len());
        let value = if after == 0 {
            used[0].1 - spacing.max(4.0)
        } else if after == used.len() {
            used[used.len() - 1].1 + spacing.max(4.0)
        } else {
            (used[after - 1].1 + used[after].1) / 2.0
        };
        value.clamp(-span - 2.0, span + 2.0)
    };
    let mut result = Vec::with_capacity(edges.len());
    for (index, edge) in edges.iter().enumerate() {
        let mut list = Vec::with_capacity(candidates[index].len());
        for (choice, &(from_side, to_side)) in candidates[index].iter().enumerate() {
            let from_offset = offsets
                .get(&(index, true, from_side.index()))
                .copied()
                .filter(|_| choice == 0 || candidates[index][0].0 == from_side)
                .unwrap_or_else(|| alternate_offset(index, true, edge.from, from_side));
            let to_offset = offsets
                .get(&(index, false, to_side.index()))
                .copied()
                .filter(|_| choice == 0 || candidates[index][0].1 == to_side)
                .unwrap_or_else(|| alternate_offset(index, false, edge.to, to_side));
            list.push((
                make_port(request, edge.from, from_side, from_offset, metrics),
                make_port(request, edge.to, to_side, to_offset, metrics),
            ));
        }
        result.push(list);
    }
    result
}

fn make_port(
    request: &GeometricRequest<'_>,
    node_index: usize,
    side: PortSide,
    offset: f64,
    metrics: Metrics,
) -> Port {
    let (width, height) = request.canvas;
    let node = request.nodes[node_index];
    let rect = node.rect;
    let vertical = side.vertical();
    let positive = side.positive();
    let fixed = if vertical {
        rect.x + rect.width / 2.0 + offset
    } else {
        rect.y + rect.height / 2.0 + offset
    };
    let point = crate::shape::port(node.shape, rect, vertical, fixed, positive);
    let edge_axis = if vertical {
        rect.y + if positive { rect.height } else { 0.0 }
    } else {
        rect.x + if positive { rect.width } else { 0.0 }
    };
    // 短段不能伸进相邻卡片；容器端口则可在容器外侧延伸。
    let reach = request
        .nodes
        .iter()
        .enumerate()
        .filter(|(index, other)| *index != node_index && !other.container)
        .filter_map(|(_, other)| {
            let other = other.rect;
            let (lo, hi, near) = if vertical {
                (
                    other.x - 2.0,
                    other.x + other.width + 2.0,
                    if positive {
                        other.y
                    } else {
                        other.y + other.height
                    },
                )
            } else {
                (
                    other.y - 2.0,
                    other.y + other.height + 2.0,
                    if positive {
                        other.x
                    } else {
                        other.x + other.width
                    },
                )
            };
            let distance = if positive {
                near - edge_axis
            } else {
                edge_axis - near
            };
            (fixed > lo && fixed < hi && distance > 0.0).then_some((distance / 2.0).max(1.0))
        })
        .fold(metrics.stub, f64::min);
    let raw = if vertical {
        Point {
            x: point.x,
            y: if positive {
                edge_axis + reach
            } else {
                edge_axis - reach
            },
        }
    } else {
        Point {
            x: if positive {
                edge_axis + reach
            } else {
                edge_axis - reach
            },
            y: point.y,
        }
    };
    let stub = Point {
        x: raw.x.clamp(
            metrics.margin.min(width / 2.0),
            (width - metrics.margin).max(width / 2.0),
        ),
        y: raw.y.clamp(
            metrics.margin.min(height / 2.0),
            (height - metrics.margin).max(height / 2.0),
        ),
    };
    Port { side, point, stub }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner {
    edge: u64,
}

impl Owner {
    const FOREIGN: Self = Self {
        edge: u64::MAX >> 8,
    };
}

/// 网格段占用：以计数、编号和与平方和精确判断“是否只被同一条边占用”。
#[derive(Clone, Copy)]
struct Usage {
    count: i64,
    sum: i128,
    squares: i128,
}

impl Usage {
    const EMPTY: Self = Self {
        count: 0,
        sum: 0,
        squares: 0,
    };

    fn add(&mut self, owner: Owner, delta: i64) {
        let id = i128::from(owner.edge) + 1;
        self.count += delta;
        self.sum += id * i128::from(delta);
        self.squares += id * id * i128::from(delta);
    }

    fn conflicts(self, owner: Owner) -> bool {
        if self.count <= 0 {
            return false;
        }
        let id = i128::from(owner.edge) + 1;
        let count = i128::from(self.count);
        // 仅当全部占用者都是自身时，和与平方和同时等于 count·id 与 count·id²。
        !(self.sum == count * id && self.squares == count * id * id)
    }
}

struct Grid {
    xs: Vec<f64>,
    ys: Vec<f64>,
    nx: usize,
    ny: usize,
    /// 水平段 (x, y)->(x+1, y) 与竖直段 (x, y)->(x, y+1) 的硬障碍（卡片）。
    h_card: Vec<bool>,
    v_card: Vec<bool>,
    /// 容器覆盖位图（前 64 个容器）。
    h_box: Vec<u64>,
    v_box: Vec<u64>,
    h_soft: Vec<u16>,
    v_soft: Vec<u16>,
    h_use: Vec<Usage>,
    v_use: Vec<Usage>,
    containers: Vec<usize>,
}

impl Grid {
    fn new(request: &GeometricRequest<'_>, ports: &[Vec<(Port, Port)>], metrics: Metrics) -> Self {
        let (width, height) = request.canvas;
        let lo_x = metrics.margin.min(width / 2.0);
        let hi_x = (width - metrics.margin).max(width / 2.0);
        let lo_y = metrics.margin.min(height / 2.0);
        let hi_y = (height - metrics.margin).max(height / 2.0);
        let mut xs = vec![lo_x, hi_x];
        let mut ys = vec![lo_y, hi_y];
        let push = |values: &mut Vec<f64>, value: f64, lo: f64, hi: f64| {
            if value.is_finite() {
                values.push(value.clamp(lo, hi));
            }
        };
        for node in request.nodes {
            let r = node.rect;
            push(&mut xs, r.x - metrics.gap, lo_x, hi_x);
            push(&mut xs, r.x + r.width + metrics.gap, lo_x, hi_x);
            push(&mut ys, r.y - metrics.gap, lo_y, hi_y);
            push(&mut ys, r.y + r.height + metrics.gap, lo_y, hi_y);
            if !node.container {
                push(&mut xs, r.x + r.width / 2.0, lo_x, hi_x);
                push(&mut ys, r.y + r.height / 2.0, lo_y, hi_y);
            }
        }
        for r in request.soft {
            push(&mut xs, r.x - 2.0, lo_x, hi_x);
            push(&mut xs, r.x + r.width + 2.0, lo_x, hi_x);
            push(&mut ys, r.y - 2.0, lo_y, hi_y);
            push(&mut ys, r.y + r.height + 2.0, lo_y, hi_y);
        }
        for list in ports {
            for (a, b) in list {
                for port in [a, b] {
                    push(&mut xs, port.stub.x, lo_x, hi_x);
                    push(&mut ys, port.stub.y, lo_y, hi_y);
                }
            }
        }
        for path in request.existing_paths {
            for point in path {
                push(&mut xs, point.x, lo_x, hi_x);
                push(&mut ys, point.y, lo_y, hi_y);
            }
        }
        sort_dedup(&mut xs);
        sort_dedup(&mut ys);
        // 走廊泳道：按边数在每段空隙内均分平行通道，让并行/跨行边各走独立线。
        let mut lanes = request.edges.len().clamp(1, 4);
        let (xs, ys) = loop {
            let gx = with_lanes(&xs, lanes, metrics.lane);
            let gy = with_lanes(&ys, lanes, metrics.lane);
            if gx.len() * gy.len() <= MAX_CELLS || lanes == 1 {
                break (gx, gy);
            }
            lanes -= 1;
        };
        let nx = xs.len();
        let ny = ys.len();
        let count = nx * ny;
        let mut grid = Self {
            h_card: vec![false; count],
            v_card: vec![false; count],
            h_box: vec![0; count],
            v_box: vec![0; count],
            h_soft: vec![0; count],
            v_soft: vec![0; count],
            h_use: vec![Usage::EMPTY; count],
            v_use: vec![Usage::EMPTY; count],
            containers: Vec::new(),
            xs,
            ys,
            nx,
            ny,
        };
        for (index, node) in request.nodes.iter().enumerate() {
            if node.container {
                let bit = grid.containers.len();
                grid.containers.push(index);
                if bit < 64 {
                    grid.mark(node.rect, 0.0, |grid, i, horizontal| {
                        if horizontal {
                            grid.h_box[i] |= 1 << bit;
                        } else {
                            grid.v_box[i] |= 1 << bit;
                        }
                    });
                }
            } else {
                grid.mark(node.rect, 2.0, |grid, i, horizontal| {
                    if horizontal {
                        grid.h_card[i] = true;
                    } else {
                        grid.v_card[i] = true;
                    }
                });
            }
        }
        for rect in request.soft {
            grid.mark(*rect, 0.0, |grid, i, horizontal| {
                if horizontal {
                    grid.h_soft[i] = grid.h_soft[i].saturating_add(1);
                } else {
                    grid.v_soft[i] = grid.v_soft[i].saturating_add(1);
                }
            });
        }
        grid
    }

    /// 标记与矩形（外扩 `inflate`）内部相交的网格段。
    fn mark(&mut self, rect: Rect, inflate: f64, mut apply: impl FnMut(&mut Self, usize, bool)) {
        let r = Rect {
            x: rect.x - inflate,
            y: rect.y - inflate,
            width: rect.width + inflate * 2.0,
            height: rect.height + inflate * 2.0,
        };
        let x0 = self.xs.partition_point(|x| *x < r.x).saturating_sub(1);
        let x1 = self
            .xs
            .partition_point(|x| *x <= r.x + r.width)
            .min(self.nx - 1);
        let y0 = self.ys.partition_point(|y| *y < r.y).saturating_sub(1);
        let y1 = self
            .ys
            .partition_point(|y| *y <= r.y + r.height)
            .min(self.ny - 1);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = y * self.nx + x;
                if x + 1 < self.nx {
                    let (a, b) = (
                        Point {
                            x: self.xs[x],
                            y: self.ys[y],
                        },
                        Point {
                            x: self.xs[x + 1],
                            y: self.ys[y],
                        },
                    );
                    if segment_intersects(a, b, r) {
                        apply(self, i, true);
                    }
                }
                if y + 1 < self.ny {
                    let (a, b) = (
                        Point {
                            x: self.xs[x],
                            y: self.ys[y],
                        },
                        Point {
                            x: self.xs[x],
                            y: self.ys[y + 1],
                        },
                    );
                    if segment_intersects(a, b, r) {
                        apply(self, i, false);
                    }
                }
            }
        }
    }

    fn locate(&self, point: Point) -> usize {
        let find = |values: &[f64], value: f64| {
            let pos = values.partition_point(|v| *v < value);
            if pos == 0 {
                0
            } else if pos >= values.len() {
                values.len() - 1
            } else if (values[pos] - value).abs() < (value - values[pos - 1]).abs() {
                pos
            } else {
                pos - 1
            }
        };
        find(&self.ys, point.y) * self.nx + find(&self.xs, point.x)
    }

    fn point(&self, index: usize) -> Point {
        Point {
            x: self.xs[index % self.nx],
            y: self.ys[index / self.nx],
        }
    }

    /// 折线顶点序列（可不相邻，须同轴）展开为逐格步进。
    fn steps(&self, cells: &[usize]) -> Vec<(usize, usize)> {
        let mut steps = Vec::new();
        for pair in cells.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a == b {
                continue;
            }
            let step = if a / self.nx == b / self.nx {
                1
            } else if a % self.nx == b % self.nx {
                self.nx
            } else {
                continue;
            };
            let mut u = a;
            while u != b {
                let v = if b > a { u + step } else { u - step };
                steps.push((u, v));
                u = v;
            }
        }
        steps
    }

    fn cells_of(&self, path: &[Point]) -> Vec<usize> {
        path.iter().map(|point| self.locate(*point)).collect()
    }

    /// 登记（`delta = 1`）或撤销（`delta = -1`）一条折线经过的网格段。
    fn occupy(&mut self, cells: &[usize], owner: Owner, delta: i64) {
        for (u, v) in self.steps(cells) {
            let segment = u.min(v);
            if v.abs_diff(u) == 1 {
                self.h_use[segment].add(owner, delta);
            } else {
                self.v_use[segment].add(owner, delta);
            }
        }
    }

    /// 已登记占用下，一条折线承受的交叉/叠线/软障碍代价（与 A* 计价一致）。
    fn path_penalty(&self, cells: &[usize], owner: Owner) -> f64 {
        let goal = cells.last().copied();
        let mut penalty = 0.0;
        for (u, v) in self.steps(cells) {
            let segment = u.min(v);
            let horizontal = v.abs_diff(u) == 1;
            let (usage, soft) = if horizontal {
                (self.h_use[segment], self.h_soft[segment])
            } else {
                (self.v_use[segment], self.v_soft[segment])
            };
            penalty += f64::from(soft) * SOFT;
            if usage.conflicts(owner) {
                penalty += OVERLAP;
            }
            if Some(v) != goal && self.crossed(v, horizontal, owner) {
                penalty += CROSS;
            }
        }
        penalty
    }

    fn crossed(&self, vertex: usize, horizontal: bool, owner: Owner) -> bool {
        if horizontal {
            let up = vertex >= self.nx && self.v_use[vertex - self.nx].conflicts(owner);
            let down = vertex / self.nx + 1 < self.ny && self.v_use[vertex].conflicts(owner);
            up || down
        } else {
            let left = vertex % self.nx > 0 && self.h_use[vertex - 1].conflicts(owner);
            let right = vertex % self.nx + 1 < self.nx && self.h_use[vertex].conflicts(owner);
            left || right
        }
    }

    fn blocked(&self, segment: usize, horizontal: bool, exempt: u64) -> bool {
        let (card, boxes) = if horizontal {
            (self.h_card[segment], self.h_box[segment])
        } else {
            (self.v_card[segment], self.v_box[segment])
        };
        card || boxes & !exempt != 0
    }

    #[allow(clippy::too_many_arguments)]
    fn astar(
        &self,
        start: usize,
        start_axis: u8,
        goal: usize,
        goal_axis: u8,
        exempt: u64,
        owner: Owner,
        allow_hard: bool,
    ) -> Option<(f64, f64, Vec<usize>)> {
        #[derive(Clone, Copy)]
        struct Item {
            f: f64,
            g: f64,
            state: usize,
        }
        impl PartialEq for Item {
            fn eq(&self, other: &Self) -> bool {
                self.f.to_bits() == other.f.to_bits() && self.state == other.state
            }
        }
        impl Eq for Item {}
        impl PartialOrd for Item {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }
        impl Ord for Item {
            fn cmp(&self, other: &Self) -> Ordering {
                other
                    .f
                    .total_cmp(&self.f)
                    .then_with(|| other.state.cmp(&self.state))
            }
        }
        let count = self.nx * self.ny;
        let goal_point = self.point(goal);
        let heuristic = |index: usize| {
            let p = self.point(index);
            (p.x - goal_point.x).abs() + (p.y - goal_point.y).abs()
        };
        let mut dist = vec![f64::INFINITY; count * 2];
        let mut base = vec![0.0f64; count * 2];
        let mut prev = vec![usize::MAX; count * 2];
        let mut heap = BinaryHeap::new();
        let first = start * 2 + usize::from(start_axis);
        dist[first] = 0.0;
        heap.push(Item {
            f: heuristic(start),
            g: 0.0,
            state: first,
        });
        let mut pops = 0usize;
        let mut found = None;
        while let Some(item) = heap.pop() {
            if item.g > dist[item.state] + 1e-9 {
                continue;
            }
            pops += 1;
            if pops > MAX_POPS {
                break;
            }
            let index = item.state / 2;
            let axis = (item.state % 2) as u8;
            if index == goal {
                found = Some(item.state);
                break;
            }
            let x = index % self.nx;
            let y = index / self.nx;
            let neighbours = [
                (x > 0, index.wrapping_sub(1), 0u8, index.wrapping_sub(1)),
                (x + 1 < self.nx, index + 1, 0u8, index),
                (
                    y > 0,
                    index.wrapping_sub(self.nx),
                    1u8,
                    index.wrapping_sub(self.nx),
                ),
                (y + 1 < self.ny, index + self.nx, 1u8, index),
            ];
            for (valid, next, next_axis, segment) in neighbours {
                if !valid {
                    continue;
                }
                let horizontal = next_axis == 0;
                let hard = self.blocked(segment, horizontal, exempt);
                if hard && !allow_hard {
                    continue;
                }
                let p = self.point(index);
                let q = self.point(next);
                let length = (p.x - q.x).abs() + (p.y - q.y).abs();
                let mut turn = if axis != next_axis { TURN } else { 0.0 };
                if next == goal && next_axis != goal_axis {
                    turn += TURN;
                }
                let (usage, soft) = if horizontal {
                    (self.h_use[segment], self.h_soft[segment])
                } else {
                    (self.v_use[segment], self.v_soft[segment])
                };
                let mut penalty = f64::from(soft) * SOFT;
                if usage.conflicts(owner) {
                    penalty += OVERLAP;
                }
                if next != goal && self.crossed(next, horizontal, owner) {
                    penalty += CROSS;
                }
                if hard {
                    penalty += HARD;
                }
                let g = item.g + length + turn + penalty;
                let state = next * 2 + usize::from(next_axis);
                if g + 1e-9 < dist[state] {
                    dist[state] = g;
                    base[state] = base[item.state] + length + turn;
                    prev[state] = item.state;
                    heap.push(Item {
                        f: g + heuristic(next),
                        g,
                        state,
                    });
                }
            }
        }
        let last = found?;
        let mut cells = Vec::new();
        let mut state = last;
        loop {
            cells.push(state / 2);
            if state == first || prev[state] == usize::MAX {
                break;
            }
            state = prev[state];
        }
        cells.reverse();
        Some((dist[last], base[last], cells))
    }
}

fn sort_dedup(values: &mut Vec<f64>) {
    values.sort_by(f64::total_cmp);
    values.dedup_by(|a, b| (*a - *b).abs() < 0.5);
}

fn with_lanes(values: &[f64], lanes: usize, spacing: f64) -> Vec<f64> {
    let mut result = values.to_vec();
    for pair in values.windows(2) {
        let gap = pair[1] - pair[0];
        let fit = ((gap / spacing).floor() as usize).saturating_sub(1);
        let count = lanes.min(fit);
        for k in 1..=count {
            result.push(pair[0] + gap * k as f64 / (count + 1) as f64);
        }
    }
    sort_dedup(&mut result);
    result
}

#[derive(Clone, Default)]
struct Routed {
    points: Vec<Point>,
    cells: Vec<usize>,
    penalty: f64,
}

/// 一条边在全部候选端口组合中的最优路由：返回折线、网格顶点序列与冲突代价。
/// `exhaustive` 为拆线重布时关闭“首选无冲突即收口”。
fn route_edge(
    request: &GeometricRequest<'_>,
    grid: &Grid,
    ports: &[Vec<(Port, Port)>],
    index: usize,
    exhaustive: bool,
) -> Routed {
    let edge = request.edges[index];
    let nodes = request.nodes;
    let mut exempt = 0u64;
    for (bit, &node) in grid.containers.iter().enumerate().take(64) {
        let rect = nodes[node].rect;
        if node == edge.from
            || node == edge.to
            || contains(rect, nodes[edge.from].rect)
            || contains(rect, nodes[edge.to].rect)
        {
            exempt |= 1 << bit;
        }
    }
    let me = owner(index);
    let mut best: Option<(f64, Routed)> = None;
    for allow_hard in [false, true] {
        for (choice, (source, target)) in ports[index].iter().enumerate() {
            let start = grid.locate(source.stub);
            let goal = grid.locate(target.stub);
            let start_axis = u8::from(source.side.vertical());
            let goal_axis = u8::from(target.side.vertical());
            let Some((cost, base, cells)) =
                grid.astar(start, start_axis, goal, goal_axis, exempt, me, allow_hard)
            else {
                continue;
            };
            let total = cost + if choice == 0 { 0.0 } else { ALTERNATE_SIDE };
            let penalty = (cost - base).max(0.0);
            let mut points = vec![source.point, source.stub];
            points.extend(cells.iter().map(|cell| grid.point(*cell)));
            points.push(target.stub);
            points.push(target.point);
            if best.as_ref().is_none_or(|(old, _)| total < *old) {
                best = Some((
                    total,
                    Routed {
                        points: simplify(points),
                        cells,
                        penalty,
                    },
                ));
            }
            // 首选组合无冲突即收口，避免无谓的换侧搜索。
            if choice == 0 && penalty < 0.5 && !exhaustive {
                break;
            }
        }
        if best.is_some() {
            break;
        }
    }
    if let Some((_, routed)) = best {
        return routed;
    }
    // 网格完全不可达（极窄画布）：直角折线回退，坐标随后夹紧到画布内。
    let (source, target) = ports[index][0];
    let elbow = if source.side.vertical() {
        Point {
            x: source.stub.x,
            y: target.stub.y,
        }
    } else {
        Point {
            x: target.stub.x,
            y: source.stub.y,
        }
    };
    Routed {
        points: simplify(vec![
            source.point,
            source.stub,
            elbow,
            target.stub,
            target.point,
        ]),
        cells: Vec::new(),
        penalty: HARD,
    }
}

fn clamp_points(mut points: Vec<Point>, width: f64, height: f64) -> Vec<Point> {
    for point in &mut points {
        point.x = point.x.clamp(1.0, (width - 1.0).max(1.0));
        point.y = point.y.clamp(1.0, (height - 1.0).max(1.0));
    }
    points
}

fn place_labels(request: &GeometricRequest<'_>, paths: &[Vec<Point>]) -> Vec<Option<Rect>> {
    let mut all_paths = paths.to_vec();
    all_paths.extend(request.existing_paths.iter().cloned());
    let mut obstacles: Vec<Rect> = request
        .nodes
        .iter()
        .filter(|node| !node.container)
        .map(|node| node.rect)
        .collect();
    obstacles.extend(request.soft.iter().copied());
    let mut placed: Vec<Rect> = request.existing_labels.to_vec();
    let mut labels = vec![None; paths.len()];
    let mut order: Vec<usize> = (0..paths.len())
        .filter(|i| request.edges[*i].label.is_some() && paths[*i].len() >= 2)
        .collect();
    // 短边先放：其可用直线段最少。
    order.sort_by(|a, b| {
        let length = |i: usize| {
            paths[i]
                .windows(2)
                .map(|p| (p[1].x - p[0].x).abs() + (p[1].y - p[0].y).abs())
                .sum::<f64>()
        };
        length(*a).total_cmp(&length(*b)).then(a.cmp(b))
    });
    for index in order {
        let Some(size) = request.edges[index].label else {
            continue;
        };
        let rect = place_label_relaxed(&LabelQuery {
            index,
            size,
            pads: request.label_pads,
            paths: &all_paths,
            nodes: &obstacles,
            labels: &placed,
            canvas: request.canvas,
        });
        placed.push(rect);
        labels[index] = Some(rect);
    }
    labels
}
