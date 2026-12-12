//! 统一碰撞感知边标签放置：按路由后的真实折线为标签寻找无碰撞胶囊。
//!
//! 候选只取所属边的线段中点与邻近偏移，避免标签漂到相邻无关连线旁。严格模式
//! 用于网格路由的候选筛选；宽松模式逐级放宽，供几何路由在极窄宽度下兜底。

use crate::geometry::segment_intersects;
use crate::{Point, Rect, theme};

/// 流程图标签胶囊的单行高度。
pub(crate) const EDGE_LABEL_HEIGHT: f64 = 22.0;
/// 竖直段标签与线之间的额外净空。
const EDGE_LABEL_SIDE_CLEARANCE: f64 = 7.0;
/// 宽松模式下标签离所属边的最远偏移。
const RELAXED_MAX_OFFSET: f64 = 44.0;

/// 一次标签放置的全部输入。`size` 为文字宽度与胶囊高度；`pads` 为按优先级
/// 尝试的水平内边距；`nodes` 中的矩形绝不可压盖。
pub(crate) struct LabelQuery<'a> {
    pub index: usize,
    pub size: (f64, f64),
    pub pads: &'a [f64],
    pub paths: &'a [Vec<Point>],
    pub nodes: &'a [Rect],
    pub labels: &'a [Rect],
    pub canvas: (f64, f64),
}

/// 流程图默认的两档内边距：优先 6px 呼吸感，放不下时回退 2px 紧凑胶囊。
pub(crate) const FLOWCHART_PADS: [f64; 2] =
    [theme::EDGE_LABEL_PAD_X, theme::EDGE_LABEL_PAD_X_COMPACT];

pub(crate) fn place_edge_label(
    index: usize,
    width: f64,
    paths: &[Vec<Point>],
    nodes: &[Rect],
    labels: &[Rect],
    canvas_width: f64,
) -> Option<Rect> {
    place_sized_edge_label(
        index,
        (width, EDGE_LABEL_HEIGHT),
        paths,
        nodes,
        labels,
        (canvas_width, f64::INFINITY),
    )
}

pub(crate) fn place_sized_edge_label(
    index: usize,
    size: (f64, f64),
    paths: &[Vec<Point>],
    nodes: &[Rect],
    labels: &[Rect],
    canvas: (f64, f64),
) -> Option<Rect> {
    place_label(&LabelQuery {
        index,
        size,
        pads: &FLOWCHART_PADS,
        paths,
        nodes,
        labels,
        canvas,
    })
}

/// 严格模式：不压节点、不压其它标签、不跨其它边、避开所属边箭头。
pub(crate) fn place_label(query: &LabelQuery<'_>) -> Option<Rect> {
    let mut fallback = None;
    for &pad in query.pads {
        match best_candidate(query, pad, &STRICT) {
            Some((_, true, rect)) => return Some(rect),
            Some(candidate) => {
                if fallback.is_none() {
                    fallback = Some(candidate);
                }
            }
            None => {}
        }
    }
    fallback.map(|(_, _, rect)| rect)
}

/// 宽松模式永不失败：先走严格规则，再逐级扩大偏移、允许贴近其它边，最后
/// 在所属折线中点附近夹紧到画布内。
pub(crate) fn place_label_relaxed(query: &LabelQuery<'_>) -> Rect {
    if let Some(rect) = place_label(query) {
        return rect;
    }
    let pad = query.pads.last().copied().unwrap_or(0.0);
    for rules in [&WIDE, &LOOSE] {
        if let Some((_, _, rect)) = best_candidate(query, pad, rules) {
            return rect;
        }
    }
    clamped_midpoint(query, pad)
}

struct Rules {
    offsets_h: &'static [f64],
    side_extra: &'static [f64],
    avoid_paths: bool,
    avoid_marker: bool,
    /// 严格模式沿用流程图既有评分：线段越长越优先，竖段侧距计入偏移。
    strict_score: bool,
}

const STRICT: Rules = Rules {
    offsets_h: &[0.0, 12.0, -12.0, 22.0, -22.0, 32.0, -32.0],
    side_extra: &[0.0],
    avoid_paths: true,
    avoid_marker: true,
    strict_score: true,
};

const WIDE: Rules = Rules {
    offsets_h: &[
        0.0,
        12.0,
        -12.0,
        22.0,
        -22.0,
        32.0,
        -32.0,
        RELAXED_MAX_OFFSET,
        -RELAXED_MAX_OFFSET,
    ],
    side_extra: &[0.0, 10.0, 22.0],
    avoid_paths: true,
    avoid_marker: true,
    strict_score: false,
};

const LOOSE: Rules = Rules {
    offsets_h: &[
        0.0,
        12.0,
        -12.0,
        22.0,
        -22.0,
        32.0,
        -32.0,
        RELAXED_MAX_OFFSET,
        -RELAXED_MAX_OFFSET,
    ],
    side_extra: &[0.0, 10.0, 22.0],
    avoid_paths: false,
    avoid_marker: false,
    strict_score: false,
};

fn best_candidate(query: &LabelQuery<'_>, pad_x: f64, rules: &Rules) -> Option<(f64, bool, Rect)> {
    let (width, height) = query.size;
    let (canvas_width, canvas_height) = query.canvas;
    let path = &query.paths[query.index];
    let marker = marker_clearance(
        path.last(),
        path.len().checked_sub(2).and_then(|i| path.get(i)),
    );
    let start_marker = marker_clearance(path.first(), path.get(1));
    let mut best: Option<(f64, bool, Rect)> = None;
    for (segment, pair) in path.windows(2).enumerate() {
        let length = (pair[1].x - pair[0].x).abs() + (pair[1].y - pair[0].y).abs();
        let horizontal = (pair[0].y - pair[1].y).abs() < 0.001;
        for fraction in [0.5, 0.35, 0.3, 0.65, 0.7, 0.15, 0.85] {
            let center = Point {
                x: pair[0].x + (pair[1].x - pair[0].x) * fraction,
                y: pair[0].y + (pair[1].y - pair[0].y) * fraction,
            };
            let mut offsets = Vec::new();
            if horizontal {
                offsets.extend(rules.offsets_h.iter().map(|offset| (0.0, *offset)));
            } else {
                for extra in rules.side_extra {
                    let side = width / 2.0 + pad_x + EDGE_LABEL_SIDE_CLEARANCE + extra;
                    offsets.push((side, 0.0));
                    offsets.push((-side, 0.0));
                }
            }
            for (dx, dy) in offsets {
                let rect = Rect {
                    x: center.x + dx - width / 2.0 - pad_x,
                    y: center.y + dy - height / 2.0,
                    width: width + pad_x * 2.0,
                    height,
                };
                if rect.x < 4.0
                    || rect.x + rect.width > canvas_width - 4.0
                    || rect.y < 4.0
                    || rect.y + rect.height > canvas_height - 4.0
                {
                    continue;
                }
                let margin = Rect {
                    x: rect.x - 2.0,
                    y: rect.y - 2.0,
                    width: rect.width + 4.0,
                    height: rect.height + 4.0,
                };
                if query.nodes.iter().any(|node| rect.intersects(*node))
                    || query.labels.iter().any(|label| margin.intersects(*label))
                {
                    continue;
                }
                if !horizontal && segment_intersects(pair[0], pair[1], margin) {
                    continue;
                }
                if rules.avoid_marker
                    && (marker.is_some_and(|marker| rect.intersects(marker))
                        || (!rules.strict_score
                            && start_marker.is_some_and(|marker| rect.intersects(marker))))
                {
                    continue;
                }
                if rules.avoid_paths
                    && query.paths.iter().enumerate().any(|(other, path)| {
                        other != query.index
                            && path
                                .windows(2)
                                .any(|pair| segment_intersects(pair[0], pair[1], margin))
                    })
                {
                    continue;
                }
                let offset = dx.abs().max(dy.abs());
                let on_axis = !horizontal || dy.abs() < 0.001;
                let score = if rules.strict_score {
                    -length + (fraction - 0.5).abs() * 30.0 + offset * 1.5 + segment as f64 * 0.01
                } else {
                    // 放宽模式更看重贴近所属边：偏移代价高于线段长度收益。
                    let near = if horizontal {
                        offset
                    } else {
                        offset - width / 2.0 - pad_x
                    };
                    -length.min(160.0) * 0.5
                        + (fraction - 0.5).abs() * 30.0
                        + near * 3.0
                        + segment as f64 * 0.01
                };
                if best.as_ref().is_none_or(|(old, _, _)| score < *old) {
                    best = Some((score, on_axis, rect));
                }
            }
        }
    }
    best
}

fn clamped_midpoint(query: &LabelQuery<'_>, pad_x: f64) -> Rect {
    let (width, height) = query.size;
    let (canvas_width, canvas_height) = query.canvas;
    let path = &query.paths[query.index];
    let longest = path
        .windows(2)
        .max_by(|a, b| {
            let la = (a[1].x - a[0].x).abs() + (a[1].y - a[0].y).abs();
            let lb = (b[1].x - b[0].x).abs() + (b[1].y - b[0].y).abs();
            la.total_cmp(&lb)
        })
        .map_or(
            path.first().copied().unwrap_or(Point { x: 0.0, y: 0.0 }),
            |pair| Point {
                x: (pair[0].x + pair[1].x) / 2.0,
                y: (pair[0].y + pair[1].y) / 2.0,
            },
        );
    let w = (width + pad_x * 2.0).min((canvas_width - 8.0).max(8.0));
    let h = height.min((canvas_height - 8.0).max(8.0));
    let clamp = |center: Point| Rect {
        x: (center.x - w / 2.0).clamp(4.0, (canvas_width - 4.0 - w).max(4.0)),
        y: (center.y - h / 2.0).clamp(4.0, (canvas_height - 4.0 - h).max(4.0)),
        width: w,
        height: h,
    };
    // 中点被占用时在近邻偏移中挑选不压节点和既有标签的位置。
    for (dx, dy) in [
        (0.0, 0.0),
        (0.0, -h - 2.0),
        (0.0, h + 2.0),
        (w / 2.0 + 6.0, 0.0),
        (-w / 2.0 - 6.0, 0.0),
        (0.0, -2.0 * h - 4.0),
        (0.0, 2.0 * h + 4.0),
    ] {
        let rect = clamp(Point {
            x: longest.x + dx,
            y: longest.y + dy,
        });
        if !query.nodes.iter().any(|node| rect.intersects(*node))
            && !query.labels.iter().any(|label| rect.intersects(*label))
        {
            return rect;
        }
    }
    clamp(longest)
}

/// 箭头三角形的外接矩形；标签不得压盖。
pub(crate) fn marker_clearance(point: Option<&Point>, next: Option<&Point>) -> Option<Rect> {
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
