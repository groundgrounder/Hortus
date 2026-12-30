// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Bidirectional `SourcePos <-> VisualPos` mapping, wrap affinity, and monotonic block navigation.

use crate::doc::layout::{RowKind, Slot, VisualLayout, VisualPos};
use crate::doc::{PendingTableSpace, SourcePos, WrapAffinity};

pub type VerticalTarget = (SourcePos, WrapAffinity, Option<(usize, usize, usize)>);

impl VisualLayout {
    pub fn source_to_visual(&self, pos: SourcePos) -> VisualPos {
        self.source_to_visual_with_affinity(pos, WrapAffinity::Downstream)
    }

    pub fn source_to_visual_with_affinity(
        &self,
        pos: SourcePos,
        affinity: WrapAffinity,
    ) -> VisualPos {
        let line = pos
            .line
            .min(self.line_to_first_vrow.len().saturating_sub(1));

        // At a soft-wrap boundary, `Upstream` keeps the caret at the end of the upper segment.
        if affinity == WrapAffinity::Upstream {
            for (vrow, row) in self.rows.iter().enumerate() {
                if row.source_line != Some(line)
                    || matches!(row.kind, RowKind::DrawerCaption { .. })
                {
                    continue;
                }
                let next_same_line = self
                    .rows
                    .get(vrow + 1)
                    .is_some_and(|next| next.source_line == Some(line));
                if !next_same_line {
                    continue;
                }
                if let Some(last) = row
                    .slots
                    .iter()
                    .rev()
                    .find(|s| s.visible && s.source_line == line)
                    && last.byte_end == pos.byte_col
                {
                    return VisualPos {
                        vrow,
                        col: last.col + last.width,
                    };
                }
            }
        }

        let mut best_exact: Option<VisualPos> = None;
        let mut best_prefix: Option<(usize, VisualPos)> = None;
        let mut first_slot: Option<(usize, VisualPos)> = None;
        let mut last_line_row: Option<(usize, usize)> = None;

        for (vrow, row) in self.rows.iter().enumerate() {
            if row.source_line == Some(line) && !matches!(row.kind, RowKind::DrawerCaption { .. }) {
                last_line_row = Some((vrow, row.total_width));
            }
            for slot in &row.slots {
                if slot.source_line != line || slot.is_cell_pad {
                    continue;
                }
                if slot.visible && first_slot.is_none_or(|(b, _)| slot.byte_start < b) {
                    first_slot = Some((
                        slot.byte_start,
                        VisualPos {
                            vrow,
                            col: slot.col,
                        },
                    ));
                }
                if slot.visible && slot.byte_start == pos.byte_col {
                    return VisualPos {
                        vrow,
                        col: slot.col,
                    };
                }
                if slot.byte_start <= pos.byte_col && pos.byte_col < slot.byte_end {
                    best_exact = Some(VisualPos {
                        vrow,
                        col: slot.col,
                    });
                } else if slot.byte_end <= pos.byte_col {
                    let cand = (
                        slot.byte_end,
                        VisualPos {
                            vrow,
                            col: slot.col + slot.width,
                        },
                    );
                    if best_prefix.is_none_or(|(b, _)| cand.0 >= b) {
                        best_prefix = Some(cand);
                    }
                }
            }
        }
        if let Some(exact) = best_exact {
            return exact;
        }
        if let Some((_, prefix_pos)) = best_prefix {
            return prefix_pos;
        }
        if let Some((first_b, first_pos)) = first_slot
            && pos.byte_col < first_b
        {
            return first_pos;
        }
        if let Some((vrow, width)) = last_line_row {
            return VisualPos { vrow, col: width };
        }
        let fallback_vrow = self
            .line_to_first_vrow
            .get(line)
            .copied()
            .unwrap_or(0)
            .min(self.rows.len().saturating_sub(1));
        let fallback_col = self.rows.get(fallback_vrow).map_or(0, |r| r.indent_cols);
        VisualPos {
            vrow: fallback_vrow,
            col: fallback_col,
        }
    }

    /// Maps the active cursor to a visual cell, honoring explicit table cell identity and
    /// uncommitted leading/trailing table cell spaces.
    pub fn cursor_visual_pos(
        &self,
        pos: SourcePos,
        affinity: WrapAffinity,
        active_table_cell: Option<(usize, usize, usize)>,
        pending_table_space: Option<PendingTableSpace>,
    ) -> VisualPos {
        if let Some(target_cell) = active_table_cell
            && {
                let (tbl, row, _) = target_cell;
                let expected = if row == 0 { tbl } else { tbl + 1 + row };
                pos.line == expected || (row == 0 && pos.line == tbl + 1)
            }
        {
            let pending = pending_table_space.filter(|p| {
                (p.table_start_line, p.row, p.col) == target_cell
                    && (p.leading > 0 || p.trailing > 0)
            });
            let mut matched_any = false;
            let mut best_exact: Option<VisualPos> = None;
            let mut best_prefix: Option<(usize, VisualPos)> = None;
            let mut last_cell_end: Option<VisualPos> = None;
            let mut lead_end: Option<VisualPos> = None;

            for (vrow, row) in self.rows.iter().enumerate() {
                for slot in &row.slots {
                    if !slot.visible || slot.is_cell_pad || slot.table_cell != Some(target_cell) {
                        continue;
                    }
                    matched_any = true;
                    last_cell_end = Some(VisualPos {
                        vrow,
                        col: slot.col + slot.width,
                    });
                    if slot.is_pending_space {
                        if let Some(p) = pending
                            && p.leading > 0
                            && lead_end.is_none_or(|prev| prev.vrow == vrow)
                        {
                            // Track the first pending-space run when cursor is anchored before stored text.
                            if pos.byte_col <= slot.byte_start {
                                lead_end = Some(VisualPos {
                                    vrow,
                                    col: slot.col + slot.width,
                                });
                            }
                        }
                        continue;
                    }
                    if slot.byte_start == pos.byte_col && slot.byte_end > slot.byte_start {
                        return VisualPos {
                            vrow,
                            col: slot.col,
                        };
                    }
                    if slot.byte_start <= pos.byte_col && pos.byte_col < slot.byte_end {
                        best_exact = Some(VisualPos {
                            vrow,
                            col: slot.col,
                        });
                    } else if slot.byte_end <= pos.byte_col {
                        let cand = (
                            slot.byte_end,
                            VisualPos {
                                vrow,
                                col: slot.col + slot.width,
                            },
                        );
                        if best_prefix.is_none_or(|(b, _)| cand.0 >= b) {
                            best_prefix = Some(cand);
                        }
                    }
                }
            }
            if matched_any {
                if let Some(p) = pending {
                    if p.trailing > 0
                        && let Some(end_pos) = last_cell_end
                        && best_exact.is_none()
                        && best_prefix.is_none_or(|(b, _)| {
                            !self.rows[end_pos.vrow].slots.iter().any(|s| {
                                s.table_cell == Some(target_cell)
                                    && !s.is_pending_space
                                    && s.byte_end > b
                            })
                        })
                    {
                        return end_pos;
                    }
                    if p.leading > 0
                        && let Some(lp) = lead_end
                    {
                        return lp;
                    }
                }
                if let Some(exact) = best_exact {
                    return exact;
                }
                if let Some((_, prefix_pos)) = best_prefix {
                    return prefix_pos;
                }
                if let Some(end_pos) = last_cell_end {
                    return end_pos;
                }
            }
        }
        self.source_to_visual_with_affinity(pos, affinity)
    }

    pub fn visual_to_source(&self, vpos: VisualPos) -> SourcePos {
        self.visual_to_source_opt(vpos).unwrap_or_default()
    }

    pub fn visual_to_source_opt(&self, vpos: VisualPos) -> Option<SourcePos> {
        self.visual_to_source_with_affinity(vpos).map(|(p, _)| p)
    }

    /// Resolves a clicked/targeted visual cell to `(SourcePos, WrapAffinity)`.
    ///
    /// Decorative rows (`DrawerCaption`, `TableRule`) and expanded preview rows return `None`
    /// instead of jumping to `(0, 0)`. Clicking past the bottom of the document lands at the
    /// end of the last editable source line.
    pub fn visual_to_source_with_affinity(
        &self,
        vpos: VisualPos,
    ) -> Option<(SourcePos, WrapAffinity)> {
        if self.rows.is_empty() {
            return None;
        }
        if vpos.vrow >= self.rows.len() {
            return self.last_editable_end_pos();
        }
        let mut vrow = vpos.vrow;
        if matches!(self.rows[vrow].kind, RowKind::ScaledHeadingContinuation) {
            if vrow == 0 {
                return None;
            }
            vrow -= 1;
        }
        let row = &self.rows[vrow];
        let src_line = row.source_line?;
        if matches!(row.kind, RowKind::DrawerCaption { .. } | RowKind::TableRule) {
            return None;
        }
        if matches!(
            row.kind,
            RowKind::ImageSlice { .. }
                | RowKind::AsciiDiagram
                | RowKind::AsciiMath
                | RowKind::FrontmatterSummary { .. }
        ) {
            return Some((
                SourcePos {
                    line: src_line,
                    byte_col: 0,
                },
                WrapAffinity::Downstream,
            ));
        }

        let mut best_visible: Option<&Slot> = None;
        for slot in &row.slots {
            if !slot.visible {
                continue;
            }
            if slot.width > 0 && vpos.col >= slot.col && vpos.col < slot.col + slot.width {
                return Some((
                    SourcePos {
                        line: slot.source_line,
                        byte_col: slot.byte_start,
                    },
                    WrapAffinity::Downstream,
                ));
            }
            if slot.col <= vpos.col {
                best_visible = Some(slot);
            }
        }
        if let Some(slot) = best_visible {
            let next_same_line = self
                .rows
                .get(vrow + 1)
                .is_some_and(|next| next.source_line == Some(slot.source_line));
            let affinity = if next_same_line && slot.table_cell.is_none() {
                WrapAffinity::Upstream
            } else {
                WrapAffinity::Downstream
            };
            return Some((
                SourcePos {
                    line: slot.source_line,
                    byte_col: slot.byte_end,
                },
                affinity,
            ));
        }
        if let Some(first) = row.slots.iter().find(|s| s.visible) {
            return Some((
                SourcePos {
                    line: first.source_line,
                    byte_col: first.byte_start,
                },
                WrapAffinity::Downstream,
            ));
        }
        Some((
            SourcePos {
                line: src_line,
                byte_col: 0,
            },
            WrapAffinity::Downstream,
        ))
    }

    pub fn visual_to_table_cell(&self, vpos: VisualPos) -> Option<(usize, usize, usize)> {
        let row = self.rows.get(vpos.vrow)?;
        if !matches!(row.kind, RowKind::TableRow { .. }) {
            return None;
        }
        let mut best: Option<&Slot> = None;
        for slot in &row.slots {
            if !slot.visible {
                continue;
            }
            if slot.width > 0 && vpos.col >= slot.col && vpos.col < slot.col + slot.width {
                return slot.table_cell;
            }
            if slot.col <= vpos.col {
                best = Some(slot);
            }
        }
        best.and_then(|s| s.table_cell)
            .or_else(|| row.slots.iter().find_map(|s| s.table_cell))
    }

    fn last_editable_end_pos(&self) -> Option<(SourcePos, WrapAffinity)> {
        for row in self.rows.iter().rev() {
            if !self.is_navigable_row(row) {
                continue;
            }
            if let Some(last) = row.slots.iter().rev().find(|s| s.visible) {
                return Some((
                    SourcePos {
                        line: last.source_line,
                        byte_col: last.byte_end,
                    },
                    WrapAffinity::Downstream,
                ));
            }
            if let Some(line) = row.source_line {
                return Some((SourcePos { line, byte_col: 0 }, WrapAffinity::Downstream));
            }
        }
        None
    }

    fn is_navigable_row(&self, row: &crate::doc::layout::VisualRow) -> bool {
        row.source_line.is_some()
            && !matches!(
                row.kind,
                RowKind::ScaledHeadingContinuation
                    | RowKind::DrawerCaption { .. }
                    | RowKind::TableRule
            )
    }

    pub fn move_vertical(
        &self,
        cursor: SourcePos,
        delta: isize,
        preferred_col: &mut Option<usize>,
    ) -> SourcePos {
        let (pos, _, _) =
            self.move_vertical_target(cursor, WrapAffinity::Downstream, delta, preferred_col);
        pos
    }

    pub fn move_vertical_target(
        &self,
        cursor: SourcePos,
        affinity: WrapAffinity,
        delta: isize,
        preferred_col: &mut Option<usize>,
    ) -> VerticalTarget {
        if self.rows.is_empty() || delta == 0 {
            return (cursor, affinity, None);
        }
        let cur = self.source_to_visual_with_affinity(cursor, affinity);
        let target_col = *preferred_col.get_or_insert(cur.col);

        let cur_collapsed = self
            .foldables
            .iter()
            .find(|b| b.collapsed && cursor.line >= b.start_line && cursor.line <= b.end_line);

        let eval_vrow = |vrow: usize| -> Option<VerticalTarget> {
            let row = self.rows.get(vrow)?;
            if !self.is_navigable_row(row) {
                return None;
            }
            if let Some(fb) = self
                .foldables
                .iter()
                .find(|b| b.collapsed && vrow >= b.vrow_start && vrow <= b.vrow_end)
            {
                let entry_line = if delta > 0 {
                    fb.start_line
                } else {
                    fb.end_line
                };
                return Some((
                    SourcePos {
                        line: entry_line,
                        byte_col: 0,
                    },
                    WrapAffinity::Downstream,
                    None,
                ));
            }
            let vpos = VisualPos {
                vrow,
                col: target_col,
            };
            let (pos, next_aff) = self.visual_to_source_with_affinity(vpos)?;
            Some((pos, next_aff, self.visual_to_table_cell(vpos)))
        };

        let found = if delta > 0 {
            let min_vrow = if let Some(b) = cur_collapsed {
                b.vrow_end + 1
            } else {
                cur.vrow + 1
            };
            if min_vrow >= self.rows.len() {
                None
            } else {
                let start = cur
                    .vrow
                    .saturating_add(delta as usize)
                    .max(min_vrow)
                    .min(self.rows.len() - 1);
                (start..self.rows.len())
                    .find_map(eval_vrow)
                    .or_else(|| (min_vrow..start).rev().find_map(eval_vrow))
            }
        } else {
            let max_vrow = if let Some(b) = cur_collapsed {
                if b.vrow_start == 0 {
                    return (cursor, affinity, None);
                }
                b.vrow_start - 1
            } else {
                if cur.vrow == 0 {
                    return (cursor, affinity, None);
                }
                cur.vrow - 1
            };
            let start = cur.vrow.saturating_sub(delta.unsigned_abs()).min(max_vrow);
            (0..=start)
                .rev()
                .find_map(eval_vrow)
                .or_else(|| (start + 1..=max_vrow).find_map(eval_vrow))
        };

        found.unwrap_or((cursor, affinity, None))
    }
}
