//! Common scene geometry and text placement for charts.

use crate::font::Measurement;
use crate::text::{Style, TextLayout, plain_wrap, translate};
use crate::{Color, FontMetrics, HitRegion, Point, Primitive, Rect, TextSpan};
use std::f64::consts::TAU;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn circle_outline(cx: f64, cy: f64, r: f64, steps: usize) -> Vec<Point> {
    let steps = steps.max(16);
    (0..steps)
        .map(|i| {
            let a = TAU * (i as f64 / steps as f64);
            Point {
                x: cx + r * a.cos(),
                y: cy + r * a.sin(),
            }
        })
        .collect()
}

pub(crate) fn bounding_rect(points: &[Point]) -> Rect {
    let Some(first) = points.first() else {
        return Rect::default();
    };
    let mut min_x = first.x;
    let mut max_x = first.x;
    let mut min_y = first.y;
    let mut max_y = first.y;
    for p in points.iter().skip(1) {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    Rect {
        x: min_x,
        y: min_y,
        width: (max_x - min_x).max(0.0),
        height: (max_y - min_y).max(0.0),
    }
}

pub(crate) fn primitives_overflow_x(primitives: &[Primitive], width: f64) -> bool {
    let eps = 0.5;
    primitives.iter().any(|p| match p {
        Primitive::RoundedRect { rect, .. } | Primitive::LabelBackground { rect, .. } => {
            rect.x < -eps || rect.x + rect.width > width + eps
        }
        Primitive::Line { from, to, .. } => {
            from.x < -eps || from.x > width + eps || to.x < -eps || to.x > width + eps
        }
        Primitive::GraphPath { points, .. } => {
            points.iter().any(|pt| pt.x < -eps || pt.x > width + eps)
        }
        Primitive::GraphShape { rect, outline, .. } => {
            rect.x < -eps
                || rect.x + rect.width > width + eps
                || outline.iter().any(|pt| pt.x < -eps || pt.x > width + eps)
        }
        Primitive::Text(span) => {
            span.baseline.x < -eps || span.baseline.x + span.width > width + eps
        }
    })
}

pub(crate) fn push_aligned_text(
    target: &mut Vec<Primitive>,
    primitives: Vec<Primitive>,
    box_x: f64,
    box_y: f64,
    box_w: f64,
    align: Align,
) {
    let mut lines: Vec<(f64, Vec<TextSpan>)> = Vec::new();
    for p in primitives {
        if let Primitive::Text(span) = p {
            if let Some((_, group)) = lines
                .last_mut()
                .filter(|(y, _)| (*y - span.baseline.y).abs() < 0.01)
            {
                group.push(span);
            } else {
                lines.push((span.baseline.y, vec![span]));
            }
        }
    }
    for (_, group) in lines {
        let min_x = group
            .iter()
            .map(|s| s.baseline.x)
            .fold(f64::INFINITY, f64::min);
        let max_x = group
            .iter()
            .map(|s| s.baseline.x + s.width)
            .fold(f64::NEG_INFINITY, f64::max);
        let line_w = (max_x - min_x).max(0.0);
        let dx = match align {
            Align::Left => box_x - min_x,
            Align::Center => box_x + ((box_w - line_w) / 2.0).max(0.0) - min_x,
            Align::Right => box_x + (box_w - line_w).max(0.0) - min_x,
        };
        for mut span in group {
            span.baseline.x += dx;
            span.baseline.y += box_y;
            target.push(Primitive::Text(span));
        }
    }
}

pub(crate) fn push_runs(
    primitives: &mut Vec<Primitive>,
    runs: Vec<crate::MeasuredRun>,
    mut x: f64,
    baseline_y: f64,
    size: f64,
    weight: u16,
    color: Color,
) {
    for run in runs {
        primitives.push(Primitive::Text(TextSpan {
            text: run.text,
            baseline: Point { x, y: baseline_y },
            width: run.width,
            font_size: size,
            font_weight: weight,
            font_family: run.font_family,
            color,
        }));
        x += run.width;
    }
}

pub(crate) fn balanced_rows(total: usize, max_cols: usize) -> Vec<usize> {
    if total == 0 {
        return Vec::new();
    }
    let num_rows = total.div_ceil(max_cols.max(1));
    let base = total / num_rows;
    let extra = total % num_rows;
    (0..num_rows)
        .map(|i| base + usize::from(i < extra))
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
}

pub(crate) fn wrap_multiline(
    text: &str,
    style: Style,
    available: f64,
    line_height: f64,
    fonts: &mut dyn FontMetrics,
) -> TextLayout {
    let mut primitives = Vec::new();
    let mut y = 0.0;
    for part in text.split('\n') {
        let mut laid = plain_wrap(&[(part, style)], available, line_height, fonts);
        translate(&mut laid.primitives, 0.0, y);
        primitives.extend(laid.primitives);
        y += laid.height;
    }
    TextLayout {
        primitives,
        height: y,
    }
}

pub(crate) fn max_text_width(primitives: &[Primitive]) -> f64 {
    // Wrapped plain text starts at x = 0 on each line.
    primitives
        .iter()
        .filter_map(|primitive| match primitive {
            Primitive::Text(span) => Some(span.baseline.x + span.width),
            _ => None,
        })
        .fold(0.0, f64::max)
}

pub(crate) fn push_centered_multiline(
    target: &mut Vec<Primitive>,
    primitives: Vec<Primitive>,
    x: f64,
    y: f64,
    width: f64,
) {
    push_aligned_text(target, primitives, x, y, width, Align::Center);
}

pub(crate) fn push_centered_runs(
    primitives: &mut Vec<Primitive>,
    measurement: Measurement,
    center_x: f64,
    baseline_y: f64,
    style: Style,
) {
    push_runs(
        primitives,
        measurement.runs,
        center_x - measurement.width / 2.0,
        baseline_y,
        style.size,
        style.weight,
        style.color,
    );
}

/// Ellipsize at a grapheme boundary when a single-line badge has a fixed width.
pub(crate) fn fit_text(
    text: &str,
    size: f64,
    weight: u16,
    width: f64,
    fonts: &mut dyn FontMetrics,
) -> Measurement {
    let full = fonts.measure(text, size, weight);
    if full.width <= width {
        return full;
    }
    let mut fitted = fonts.measure("…", size, weight);
    if fitted.width > width {
        return Measurement::default();
    }
    let boundaries: Vec<_> = text
        .grapheme_indices(true)
        .map(|(offset, _)| offset)
        .collect();
    let mut lo = 1;
    let mut hi = boundaries.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let measured = fonts.measure(&format!("{}…", &text[..boundaries[mid]]), size, weight);
        if measured.width <= width {
            fitted = measured;
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    fitted
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn push_section_header(
    primitives: &mut Vec<Primitive>,
    label: &str,
    style: Style,
    bounds: Rect,
    text_inset: f64,
    rule_gap: f64,
    divider: Color,
    fonts: &mut dyn FontMetrics,
) -> f64 {
    let mut text = wrap_multiline(
        label,
        style,
        bounds.width - text_inset,
        bounds.height,
        fonts,
    );
    let height = text.height.max(bounds.height);
    let text_width = max_text_width(&text.primitives);
    primitives.push(Primitive::RoundedRect {
        rect: Rect {
            x: bounds.x,
            y: bounds.y + 2.0,
            width: 3.5,
            height: (height - 4.0).max(10.0),
        },
        radius: 1.75,
        color: style.color,
    });
    translate(&mut text.primitives, bounds.x + 11.0, bounds.y);
    primitives.extend(text.primitives);

    let rule_start = bounds.x + 11.0 + text_width + rule_gap;
    let right = bounds.x + bounds.width;
    if rule_start + 16.0 < right {
        let y = bounds.y + height / 2.0;
        primitives.push(Primitive::Line {
            from: Point { x: rule_start, y },
            to: Point { x: right, y },
            width: 1.0,
            color: divider,
        });
    }
    height
}

/// 统一格式化图表数值：极大/极小值使用紧凑科学计数法，整数不带多余小数点。
pub(crate) fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return "0".into();
    }
    let abs = value.abs();
    if abs >= 1e12 || (abs > 0.0 && abs < 1e-4) {
        return format!("{value:.2e}");
    }
    if (value - value.round()).abs() < 1e-6 {
        format!("{}", value.round() as i64)
    } else {
        let s = format!("{value:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// 统一格式化百分比（保留整数或 1 位小数）。
pub(crate) fn format_percent(pct: f64) -> String {
    if !pct.is_finite() {
        return "0%".into();
    }
    if (pct - pct.round()).abs() < 0.05 {
        format!("{}%", pct.round() as i64)
    } else {
        format!("{pct:.1}%")
    }
}

/// 统一收集已放置文字的外接框并判断候选文字框是否与既有文字重叠。
pub(crate) fn text_box_overlaps(existing: &[Rect], candidate: Rect, pad: f64) -> bool {
    let expanded = Rect {
        x: candidate.x - pad,
        y: candidate.y - pad,
        width: candidate.width + pad * 2.0,
        height: candidate.height + pad * 2.0,
    };
    existing.iter().any(|r| r.intersects(expanded))
}

/// Count intersections in O(n log n), including when every region overlaps.
/// Sweep x and use two prefix-count trees for the active vertical intervals.
pub(crate) fn count_overlaps(hits: &[HitRegion]) -> usize {
    const EPSILON: f64 = 0.001;
    let rects: Vec<_> = hits
        .iter()
        .map(|hit| hit.rect)
        .filter(|rect| {
            rect.x < rect.x + rect.width - EPSILON && rect.y < rect.y + rect.height - EPSILON
        })
        .collect();
    let right = |i: usize| rects[i].x + rects[i].width - EPSILON;
    let bottom = |r: Rect| r.y + r.height - EPSILON;
    let mut starts: Vec<_> = (0..rects.len()).collect();
    let mut ends = starts.clone();
    starts.sort_unstable_by(|&a, &b| rects[a].x.total_cmp(&rects[b].x));
    ends.sort_unstable_by(|&a, &b| right(a).total_cmp(&right(b)));

    let mut ys: Vec<_> = rects.iter().flat_map(|r| [r.y, bottom(*r)]).collect();
    ys.sort_unstable_by(f64::total_cmp);
    ys.dedup();
    let mut tops = PrefixCounts(vec![0; ys.len() + 1]);
    let mut bottoms = PrefixCounts(vec![0; ys.len() + 1]);
    let mut end = 0;
    let mut count = 0;
    for i in starts {
        let rect = rects[i];
        while end < ends.len() && right(ends[end]) <= rect.x {
            let expired = rects[ends[end]];
            tops.update(ys.partition_point(|&y| y < expired.y), -1);
            bottoms.update(ys.partition_point(|&y| y < bottom(expired)), -1);
            end += 1;
        }
        let before_bottom = ys.partition_point(|&y| y < bottom(rect));
        let after_top = ys.partition_point(|&y| y <= rect.y);
        count += tops.sum(before_bottom) - bottoms.sum(after_top);
        tops.update(ys.partition_point(|&y| y < rect.y), 1);
        bottoms.update(before_bottom, 1);
    }
    count
}

struct PrefixCounts(Vec<usize>);

impl PrefixCounts {
    fn update(&mut self, index: usize, delta: isize) {
        let mut i = index + 1;
        while i < self.0.len() {
            self.0[i] = self.0[i]
                .checked_add_signed(delta)
                .expect("active interval count");
            i += i & i.wrapping_neg();
        }
    }

    fn sum(&self, mut i: usize) -> usize {
        let mut count = 0;
        while i > 0 {
            count += self.0[i];
            i &= i - 1;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_matches_pairwise_intersections_for_touching_and_dense_rectangles() {
        let hits: Vec<_> = (0..600)
            .map(|i| HitRegion {
                label: String::new(),
                prefix: None,
                node_id: String::new(),
                rect: Rect {
                    x: (i % 20) as f64 * 3.0,
                    y: (i % 31) as f64 * 2.0,
                    width: 3.0 * (i % 4 + 1) as f64,
                    height: 2.0 * (i % 7 + 1) as f64,
                },
                can_collapse: false,
                collapsed: false,
                source_range: 0..0,
                link_target: None,
                link_heading: None,
            })
            .collect();
        let expected: usize = hits
            .iter()
            .enumerate()
            .map(|(i, hit)| {
                hits[i + 1..]
                    .iter()
                    .filter(|other| hit.rect.intersects(other.rect))
                    .count()
            })
            .sum();
        assert_eq!(count_overlaps(&hits), expected);
        let coincident = vec![hits[0].clone(); 10_000];
        assert_eq!(count_overlaps(&coincident), 10_000 * 9_999 / 2);
    }
}
