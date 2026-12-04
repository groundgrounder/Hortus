//! 跨 subgraph 容器边界连线的全局正交可见网格 A* 路由器。
//!
//! 端点使用最终全局坐标下的真实普通节点 `(Rect, Shape)`，允许路径平滑穿越
//! 两端点自身所属祖先容器的边框，同时严格避让其他普通节点与非祖先容器，
//! 并对既有连线交叉/重叠与容器标题栏施加软代价。

use crate::geometry::segment_intersects;
use crate::{Point, Rect, Shape};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

const TURN_PENALTY: f64 = 42.0;
const SOFT_OBSTACLE_PENALTY: f64 = 350.0;
const CROSS_EDGE_PENALTY: f64 = 600.0;
const OVERLAP_EDGE_PENALTY: f64 = 1_800.0;
const HARD_FALLBACK_PENALTY: f64 = 50_000.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Side {
    Top = 0,
    Bottom = 1,
    Left = 2,
    Right = 3,
}

impl Side {
    fn axis(self) -> (bool, bool) {
        match self {
            Self::Top => (true, false),
            Self::Bottom => (true, true),
            Self::Left => (false, false),
            Self::Right => (false, true),
        }
    }

    fn key(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy)]
struct HeapItem {
    f: f64,
    g: f64,
    ix: usize,
    iy: usize,
    dir: u8, // 0 = horizontal, 1 = vertical, 2 = start
}

impl PartialEq for HeapItem {
    fn eq(&self, other: &Self) -> bool {
        self.f.to_bits() == other.f.to_bits()
    }
}
impl Eq for HeapItem {}
impl PartialOrd for HeapItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for HeapItem {
    fn cmp(&self, other: &Self) -> Ordering {
        other.f.total_cmp(&self.f)
    }
}

pub(super) struct CrossRouteInput<'a> {
    pub from_id: usize,
    pub from_rect: Rect,
    pub from_shape: Shape,
    pub to_id: usize,
    pub to_rect: Rect,
    pub to_shape: Shape,
    pub hard_obstacles: &'a [Rect],
    pub soft_obstacles: &'a [Rect],
    pub container_bounds: &'a [Rect],
    pub existing_paths: &'a [Vec<Point>],
    pub canvas_width: f64,
    pub canvas_height: f64,
}

pub(super) fn route_cross_boundary_edge(
    input: &CrossRouteInput<'_>,
    used_ports: &mut HashMap<(usize, u8), usize>,
) -> Vec<Point> {
    let margin = if input.canvas_width < 220.0 { 3.0 } else { 6.0 };
    let clearance = if input.canvas_width < 220.0 { 4.0 } else { 9.0 };
    let gap = if input.canvas_width < 220.0 { 4.0 } else { 8.0 };

    let inflated_hard: Vec<Rect> = input
        .hard_obstacles
        .iter()
        .map(|r| Rect {
            x: r.x - 1.5,
            y: r.y - 1.5,
            width: r.width + 3.0,
            height: r.height + 3.0,
        })
        .collect();

    let pairs = candidate_side_pairs(input.from_rect, input.to_rect);
    let mut stubs = Vec::new();
    for &(fs, ts) in &pairs {
        let f_slot = used_ports
            .get(&(input.from_id, fs.key()))
            .copied()
            .unwrap_or(0);
        let t_slot = used_ports
            .get(&(input.to_id, ts.key()))
            .copied()
            .unwrap_or(0);
        let (fp, fs_pt) = compute_port_and_stub(
            input.from_rect,
            input.from_shape,
            fs,
            f_slot,
            clearance,
            margin,
            input.canvas_width,
            input.canvas_height,
        );
        let (tp, ts_pt) = compute_port_and_stub(
            input.to_rect,
            input.to_shape,
            ts,
            t_slot,
            clearance,
            margin,
            input.canvas_width,
            input.canvas_height,
        );
        stubs.push((fs, ts, fp, fs_pt, tp, ts_pt));
    }

    let (xs, ys) = build_grid(input, &stubs, gap, margin);
    let nx = xs.len();
    let ny = ys.len();
    let grid = GridCosts::build(
        &xs,
        &ys,
        &inflated_hard,
        input.soft_obstacles,
        input.existing_paths,
    );

    let mut best: Option<(f64, Side, Side, Vec<Point>)> = None;
    for &(fs, ts, fp, fs_pt, tp, ts_pt) in &stubs {
        let stub_blocked = inflated_hard
            .iter()
            .any(|r| segment_intersects(fp, fs_pt, *r) || segment_intersects(ts_pt, tp, *r));
        if stub_blocked && best.is_some() {
            continue;
        }
        let start_ix = nearest_index(&xs, fs_pt.x);
        let start_iy = nearest_index(&ys, fs_pt.y);
        let goal_ix = nearest_index(&xs, ts_pt.x);
        let goal_iy = nearest_index(&ys, ts_pt.y);

        if let Some((cost, path_indices)) = astar(
            &xs,
            &ys,
            nx,
            ny,
            &grid,
            (start_ix, start_iy),
            (goal_ix, goal_iy),
            false,
        ) {
            let total_cost = cost
                + if stub_blocked {
                    HARD_FALLBACK_PENALTY
                } else {
                    0.0
                };
            let mut points = Vec::with_capacity(path_indices.len() + 4);
            points.push(fp);
            points.push(fs_pt);
            for (ix, iy) in path_indices {
                points.push(Point {
                    x: xs[ix],
                    y: ys[iy],
                });
            }
            points.push(ts_pt);
            points.push(tp);
            let simplified = simplify(points);
            if best.as_ref().is_none_or(|(old, _, _, _)| total_cost < *old) {
                best = Some((total_cost, fs, ts, simplified));
                // 首选方向无交叉且折点极少时提前收口，减少无谓搜索。
                if total_cost < CROSS_EDGE_PENALTY && !stub_blocked {
                    break;
                }
            }
        }
    }

    if let Some((_, fs, ts, points)) = best {
        *used_ports.entry((input.from_id, fs.key())).or_default() += 1;
        *used_ports.entry((input.to_id, ts.key())).or_default() += 1;
        return clamp_points(points, input.canvas_width, input.canvas_height);
    }

    // 极端窄宽（如 120px 多层嵌套）障碍贴合时，启用高惩罚软回退 A*，确保永不失败且零越界。
    let &(fs, ts, fp, fs_pt, tp, ts_pt) = &stubs[0];
    let start_ix = nearest_index(&xs, fs_pt.x);
    let start_iy = nearest_index(&ys, fs_pt.y);
    let goal_ix = nearest_index(&xs, ts_pt.x);
    let goal_iy = nearest_index(&ys, ts_pt.y);
    let points = if let Some((_, path_indices)) = astar(
        &xs,
        &ys,
        nx,
        ny,
        &grid,
        (start_ix, start_iy),
        (goal_ix, goal_iy),
        true,
    ) {
        let mut pts = Vec::with_capacity(path_indices.len() + 4);
        pts.push(fp);
        pts.push(fs_pt);
        for (ix, iy) in path_indices {
            pts.push(Point {
                x: xs[ix],
                y: ys[iy],
            });
        }
        pts.push(ts_pt);
        pts.push(tp);
        simplify(pts)
    } else {
        let mid_y = ((fs_pt.y + ts_pt.y) / 2.0).clamp(margin, input.canvas_height - margin);
        simplify(vec![
            fp,
            fs_pt,
            Point {
                x: fs_pt.x,
                y: mid_y,
            },
            Point {
                x: ts_pt.x,
                y: mid_y,
            },
            ts_pt,
            tp,
        ])
    };
    *used_ports.entry((input.from_id, fs.key())).or_default() += 1;
    *used_ports.entry((input.to_id, ts.key())).or_default() += 1;
    clamp_points(points, input.canvas_width, input.canvas_height)
}

fn candidate_side_pairs(from: Rect, to: Rect) -> Vec<(Side, Side)> {
    let fcx = from.x + from.width / 2.0;
    let fcy = from.y + from.height / 2.0;
    let tcx = to.x + to.width / 2.0;
    let tcy = to.y + to.height / 2.0;
    let dx = tcx - fcx;
    let dy = tcy - fcy;

    if dy.abs() >= dx.abs() {
        if dy >= 0.0 {
            vec![
                (Side::Bottom, Side::Top),
                (Side::Right, Side::Top),
                (Side::Left, Side::Top),
                (Side::Bottom, Side::Left),
                (Side::Bottom, Side::Right),
                (Side::Right, Side::Right),
                (Side::Left, Side::Left),
                (Side::Right, Side::Left),
            ]
        } else {
            vec![
                (Side::Top, Side::Bottom),
                (Side::Right, Side::Bottom),
                (Side::Left, Side::Bottom),
                (Side::Top, Side::Left),
                (Side::Top, Side::Right),
                (Side::Right, Side::Right),
                (Side::Left, Side::Left),
            ]
        }
    } else if dx >= 0.0 {
        vec![
            (Side::Right, Side::Left),
            (Side::Right, Side::Top),
            (Side::Right, Side::Bottom),
            (Side::Bottom, Side::Bottom),
            (Side::Top, Side::Top),
            (Side::Bottom, Side::Left),
            (Side::Top, Side::Left),
            (Side::Bottom, Side::Top),
        ]
    } else {
        vec![
            (Side::Left, Side::Right),
            (Side::Left, Side::Top),
            (Side::Left, Side::Bottom),
            (Side::Bottom, Side::Bottom),
            (Side::Top, Side::Top),
            (Side::Bottom, Side::Right),
            (Side::Top, Side::Right),
            (Side::Top, Side::Bottom),
        ]
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_port_and_stub(
    rect: Rect,
    shape: Shape,
    side: Side,
    slot: usize,
    clearance: f64,
    margin: f64,
    canvas_w: f64,
    canvas_h: f64,
) -> (Point, Point) {
    let (vertical, positive) = side.axis();
    let offset = match slot {
        0 => 0.0,
        1 => -0.14,
        2 => 0.14,
        3 => -0.24,
        4 => 0.24,
        n => {
            let step = ((n / 2) as f64 * 0.08).min(0.32);
            if n % 2 == 1 { -step } else { step }
        }
    };
    let frac = (0.5 + offset).clamp(0.18, 0.82);
    let fixed = if vertical {
        rect.x + rect.width * frac
    } else {
        rect.y + rect.height * frac
    };
    let port = crate::shape::port(shape, rect, vertical, fixed, positive);
    let stub = if vertical {
        Point {
            x: port.x.clamp(margin, (canvas_w - margin).max(margin)),
            y: if positive {
                (rect.y + rect.height + clearance).clamp(margin, (canvas_h - margin).max(margin))
            } else {
                (rect.y - clearance).clamp(margin, (canvas_h - margin).max(margin))
            },
        }
    } else {
        Point {
            x: if positive {
                (rect.x + rect.width + clearance).clamp(margin, (canvas_w - margin).max(margin))
            } else {
                (rect.x - clearance).clamp(margin, (canvas_w - margin).max(margin))
            },
            y: port.y.clamp(margin, (canvas_h - margin).max(margin)),
        }
    };
    (port, stub)
}

fn build_grid(
    input: &CrossRouteInput<'_>,
    stubs: &[(Side, Side, Point, Point, Point, Point)],
    gap: f64,
    margin: f64,
) -> (Vec<f64>, Vec<f64>) {
    let max_x = (input.canvas_width - margin).max(margin);
    let max_y = (input.canvas_height - margin).max(margin);
    let mut xs = vec![margin, max_x];
    let mut ys = vec![margin, max_y];

    let push_x = |xs: &mut Vec<f64>, v: f64| {
        if v.is_finite() {
            xs.push(v.clamp(margin, max_x));
        }
    };
    let push_y = |ys: &mut Vec<f64>, v: f64| {
        if v.is_finite() {
            ys.push(v.clamp(margin, max_y));
        }
    };

    for &(_, _, _, fs, _, ts) in stubs {
        push_x(&mut xs, fs.x);
        push_x(&mut xs, ts.x);
        push_x(&mut xs, (fs.x + ts.x) / 2.0);
        push_y(&mut ys, fs.y);
        push_y(&mut ys, ts.y);
        push_y(&mut ys, (fs.y + ts.y) / 2.0);
    }

    for r in [input.from_rect, input.to_rect]
        .iter()
        .chain(input.hard_obstacles.iter())
        .chain(input.soft_obstacles.iter())
        .chain(input.container_bounds.iter())
    {
        push_x(&mut xs, r.x - gap);
        push_x(&mut xs, r.x + r.width + gap);
        push_y(&mut ys, r.y - gap);
        push_y(&mut ys, r.y + r.height + gap);
    }

    xs.sort_by(f64::total_cmp);
    ys.sort_by(f64::total_cmp);
    dedup_coords(&mut xs, 0.5);
    dedup_coords(&mut ys, 0.5);

    // 在较宽通道中插入中线，使跨边界走线居中穿越容器间空隙。
    let mut mid_xs = Vec::new();
    for pair in xs.windows(2) {
        if pair[1] - pair[0] >= 18.0 {
            mid_xs.push((pair[0] + pair[1]) / 2.0);
        }
    }
    xs.extend(mid_xs);
    xs.sort_by(f64::total_cmp);
    dedup_coords(&mut xs, 0.5);

    let mut mid_ys = Vec::new();
    for pair in ys.windows(2) {
        if pair[1] - pair[0] >= 18.0 {
            mid_ys.push((pair[0] + pair[1]) / 2.0);
        }
    }
    ys.extend(mid_ys);
    ys.sort_by(f64::total_cmp);
    dedup_coords(&mut ys, 0.5);

    (xs, ys)
}

fn dedup_coords(coords: &mut Vec<f64>, tol: f64) {
    let mut out = Vec::with_capacity(coords.len());
    for v in coords.drain(..) {
        if out.last().is_none_or(|last: &f64| (v - *last).abs() > tol) {
            out.push(v);
        }
    }
    *coords = out;
}

fn nearest_index(coords: &[f64], value: f64) -> usize {
    let pos = coords.partition_point(|&c| c < value);
    if pos == 0 {
        0
    } else if pos >= coords.len() {
        coords.len() - 1
    } else if (coords[pos] - value).abs() < (value - coords[pos - 1]).abs() {
        pos
    } else {
        pos - 1
    }
}

struct GridCosts {
    nx: usize,
    /// `h_hard[iy * (nx - 1) + ix]` 为水平段是否穿刺硬障碍。
    h_hard: Vec<bool>,
    h_soft: Vec<f64>,
    /// `v_hard[iy * nx + ix]` 为垂直段是否穿刺硬障碍。
    v_hard: Vec<bool>,
    v_soft: Vec<f64>,
}

impl GridCosts {
    fn build(
        xs: &[f64],
        ys: &[f64],
        hard_obstacles: &[Rect],
        soft_obstacles: &[Rect],
        existing_paths: &[Vec<Point>],
    ) -> Self {
        let nx = xs.len();
        let ny = ys.len();
        let h_len = ny * nx.saturating_sub(1);
        let v_len = ny.saturating_sub(1) * nx;
        let mut h_hard = vec![false; h_len];
        let mut h_soft = vec![0.0; h_len];
        let mut v_hard = vec![false; v_len];
        let mut v_soft = vec![0.0; v_len];

        for (iy, &y) in ys.iter().enumerate() {
            for ix in 0..nx.saturating_sub(1) {
                let a = Point { x: xs[ix], y };
                let b = Point { x: xs[ix + 1], y };
                let idx = iy * (nx - 1) + ix;
                h_hard[idx] = hard_obstacles.iter().any(|r| segment_intersects(a, b, *r));
                h_soft[idx] = segment_soft_penalty(a, b, true, soft_obstacles, existing_paths);
            }
        }
        for iy in 0..ny.saturating_sub(1) {
            for (ix, &x) in xs.iter().enumerate() {
                let a = Point { x, y: ys[iy] };
                let b = Point { x, y: ys[iy + 1] };
                let idx = iy * nx + ix;
                v_hard[idx] = hard_obstacles.iter().any(|r| segment_intersects(a, b, *r));
                v_soft[idx] = segment_soft_penalty(a, b, false, soft_obstacles, existing_paths);
            }
        }
        Self {
            nx,
            h_hard,
            h_soft,
            v_hard,
            v_soft,
        }
    }

    fn h_edge(&self, ix: usize, iy: usize) -> (bool, f64) {
        let idx = iy * (self.nx - 1) + ix;
        (self.h_hard[idx], self.h_soft[idx])
    }

    fn v_edge(&self, ix: usize, iy: usize) -> (bool, f64) {
        let idx = iy * self.nx + ix;
        (self.v_hard[idx], self.v_soft[idx])
    }
}

fn segment_soft_penalty(
    a: Point,
    b: Point,
    horizontal: bool,
    soft_obstacles: &[Rect],
    existing_paths: &[Vec<Point>],
) -> f64 {
    let mut penalty = 0.0;
    for r in soft_obstacles {
        if segment_intersects(a, b, *r) {
            penalty += SOFT_OBSTACLE_PENALTY;
        }
    }
    for path in existing_paths {
        for pair in path.windows(2) {
            let p0 = pair[0];
            let p1 = pair[1];
            let ph = (p0.y - p1.y).abs() < 0.001;
            if horizontal && ph {
                if (a.y - p0.y).abs() < 1.0
                    && a.x.min(b.x) < p0.x.max(p1.x) - 0.5
                    && p0.x.min(p1.x) < a.x.max(b.x) - 0.5
                {
                    penalty += OVERLAP_EDGE_PENALTY;
                }
            } else if !horizontal && !ph {
                if (a.x - p0.x).abs() < 1.0
                    && a.y.min(b.y) < p0.y.max(p1.y) - 0.5
                    && p0.y.min(p1.y) < a.y.max(b.y) - 0.5
                {
                    penalty += OVERLAP_EDGE_PENALTY;
                }
            } else if horizontal && !ph {
                if p0.x > a.x.min(b.x) + 0.5
                    && p0.x < a.x.max(b.x) - 0.5
                    && a.y > p0.y.min(p1.y) + 0.5
                    && a.y < p0.y.max(p1.y) - 0.5
                {
                    penalty += CROSS_EDGE_PENALTY;
                }
            } else if !horizontal
                && ph
                && a.x > p0.x.min(p1.x) + 0.5
                && a.x < p0.x.max(p1.x) - 0.5
                && p0.y > a.y.min(b.y) + 0.5
                && p0.y < a.y.max(b.y) - 0.5
            {
                penalty += CROSS_EDGE_PENALTY;
            }
        }
    }
    penalty
}

#[allow(clippy::too_many_arguments)]
fn astar(
    xs: &[f64],
    ys: &[f64],
    nx: usize,
    ny: usize,
    grid: &GridCosts,
    start: (usize, usize),
    goal: (usize, usize),
    allow_hard: bool,
) -> Option<(f64, Vec<(usize, usize)>)> {
    if start == goal {
        return Some((0.0, vec![start]));
    }
    let state_idx =
        |ix: usize, iy: usize, dir: u8| -> usize { ((iy * nx + ix) * 3) + dir as usize };
    let total_states = nx * ny * 3;
    let mut dist = vec![f64::INFINITY; total_states];
    let mut prev: Vec<usize> = vec![usize::MAX; total_states];
    let mut heap = BinaryHeap::new();

    let s_id = state_idx(start.0, start.1, 2);
    dist[s_id] = 0.0;
    let gx = xs[goal.0];
    let gy = ys[goal.1];
    heap.push(HeapItem {
        f: (xs[start.0] - gx).abs() + (ys[start.1] - gy).abs(),
        g: 0.0,
        ix: start.0,
        iy: start.1,
        dir: 2,
    });

    while let Some(item) = heap.pop() {
        let cur_id = state_idx(item.ix, item.iy, item.dir);
        if item.g > dist[cur_id] + 1e-6 {
            continue;
        }
        if (item.ix, item.iy) == goal {
            let mut chain = Vec::new();
            let mut id = cur_id;
            while id != usize::MAX {
                let cell = id / 3;
                chain.push((cell % nx, cell / nx));
                id = prev[id];
            }
            chain.reverse();
            return Some((item.g, chain));
        }

        // 四个正交邻格
        let neighbors: [(usize, usize, u8, bool, f64, f64); 4] = [
            if item.ix + 1 < nx {
                let (hard, soft) = grid.h_edge(item.ix, item.iy);
                (
                    item.ix + 1,
                    item.iy,
                    0,
                    hard,
                    soft,
                    xs[item.ix + 1] - xs[item.ix],
                )
            } else {
                (usize::MAX, 0, 0, true, 0.0, 0.0)
            },
            if item.ix > 0 {
                let (hard, soft) = grid.h_edge(item.ix - 1, item.iy);
                (
                    item.ix - 1,
                    item.iy,
                    0,
                    hard,
                    soft,
                    xs[item.ix] - xs[item.ix - 1],
                )
            } else {
                (usize::MAX, 0, 0, true, 0.0, 0.0)
            },
            if item.iy + 1 < ny {
                let (hard, soft) = grid.v_edge(item.ix, item.iy);
                (
                    item.ix,
                    item.iy + 1,
                    1,
                    hard,
                    soft,
                    ys[item.iy + 1] - ys[item.iy],
                )
            } else {
                (usize::MAX, 0, 1, true, 0.0, 0.0)
            },
            if item.iy > 0 {
                let (hard, soft) = grid.v_edge(item.ix, item.iy - 1);
                (
                    item.ix,
                    item.iy - 1,
                    1,
                    hard,
                    soft,
                    ys[item.iy] - ys[item.iy - 1],
                )
            } else {
                (usize::MAX, 0, 1, true, 0.0, 0.0)
            },
        ];

        for (nix, niy, ndir, hard, soft, seg_len) in neighbors {
            if nix == usize::MAX {
                continue;
            }
            if hard && !allow_hard {
                continue;
            }
            let turn = if item.dir != 2 && item.dir != ndir {
                TURN_PENALTY
            } else {
                0.0
            };
            let hard_cost = if hard { HARD_FALLBACK_PENALTY } else { 0.0 };
            let ng = item.g + seg_len + turn + soft + hard_cost;
            let nid = state_idx(nix, niy, ndir);
            if ng + 1e-6 < dist[nid] {
                dist[nid] = ng;
                prev[nid] = cur_id;
                let h = (xs[nix] - gx).abs() + (ys[niy] - gy).abs();
                heap.push(HeapItem {
                    f: ng + h,
                    g: ng,
                    ix: nix,
                    iy: niy,
                    dir: ndir,
                });
            }
        }
    }
    None
}

fn simplify(points: Vec<Point>) -> Vec<Point> {
    let mut result: Vec<Point> = Vec::new();
    for point in points {
        if result
            .last()
            .is_some_and(|last| (last.x - point.x).abs() + (last.y - point.y).abs() < 0.05)
        {
            continue;
        }
        while result.len() >= 2 {
            let a = result[result.len() - 2];
            let b = result[result.len() - 1];
            if ((a.x - b.x).abs() < 0.05
                && (b.x - point.x).abs() < 0.05
                && (b.y - a.y) * (point.y - b.y) >= -1e-6)
                || ((a.y - b.y).abs() < 0.05
                    && (b.y - point.y).abs() < 0.05
                    && (b.x - a.x) * (point.x - b.x) >= -1e-6)
            {
                result.pop();
            } else {
                break;
            }
        }
        result.push(point);
    }
    result
}

fn clamp_points(mut points: Vec<Point>, width: f64, height: f64) -> Vec<Point> {
    for pt in &mut points {
        pt.x = pt.x.clamp(1.0, (width - 1.0).max(1.0));
        pt.y = pt.y.clamp(1.0, (height - 1.0).max(1.0));
    }
    points
}
