// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态可视化表格原位编辑会话、写回事务、悬浮操作条与右键菜单交互。

use super::{
    ActiveInlineSession, CODE_IDLE_SYNC_DEBOUNCE_MS, EditBlockKind, FoldedWritebackResult,
    InlineSessionKind, LivePreviewBlocksController, LivePreviewBlocksInner, TableSessionData,
    close_and_unparent_popover,
};
#[cfg(test)]
use crate::editor::table_editor::TableFloatingActionBar;
use crate::editor::table_editor::{EditableTableCard, TableCellKeyAction, show_table_context_menu};
use crate::editor::table_editor_model::{TableAction, TableEditorModel};
use gtk4::glib;
use gtk4::prelude::*;
use std::rc::Rc;
use std::time::Duration;

impl LivePreviewBlocksController {
    pub(super) fn sync_action_bar_state(inner: &Rc<LivePreviewBlocksInner>) {
        let st = inner.state.borrow();
        let Some(ref bar) = st.table_action_bar else {
            return;
        };
        if let Some((_, data)) = st.table_session() {
            bar.update_state(&data.model, data.active_row, data.active_col);
            bar.set_visible(true);
        } else {
            bar.set_visible(false);
        }
        drop(st);
        Self::queue_floating_bar_reposition(inner);
    }

    pub(super) fn enter_table_cell(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        Self::enter_table_cell_with_scroll_pin(inner, block_id, row, col, true);
    }

    pub(super) fn enter_table_cell_with_scroll_pin(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
        pin_scroll: bool,
    ) {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        if inner.state.borrow().code_session_id().is_some() {
            Self::close_code_editor_inner(inner, true, false);
        }
        if pin_scroll {
            Self::preserve_viewport_inner(inner);
        }

        let existing_bid = inner.state.borrow().table_session_id();
        if let Some(prev_bid) = existing_bid {
            if prev_bid == block_id {
                // 同表切格：先提交当前格改动，再乐观 0ms 切换至目标格
                Self::commit_active_cell_draft_inner(inner, true);
                let switch_info = {
                    let mut st = inner.state.borrow_mut();
                    let card = st
                        .blocks
                        .iter()
                        .find(|b| b.id == block_id)
                        .and_then(|b| b.table_card.clone());
                    let sess = st.inline_session.as_mut();
                    match (card, sess) {
                        (Some(card), Some(sess)) if sess.block_id == block_id => {
                            if let Some(data) = sess.table_data_mut() {
                                let r = row.min(data.model.row_count().saturating_sub(1));
                                let c = col.min(data.model.col_count().saturating_sub(1));
                                data.active_row = r;
                                data.active_col = c;
                                Some((
                                    card,
                                    r,
                                    c,
                                    data.model.cell(r, c).to_string(),
                                    data.model.alignment(c),
                                ))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                };
                if let Some((card, r, c, src, align)) = switch_info {
                    card.activate_cell(r, c, &src, align);
                    Self::sync_action_bar_state(inner);
                    Self::notify_format_context_changed(inner, true);
                }
                return;
            }
            Self::close_table_editor_inner(inner, true, false);
        }

        Self::ensure_block_materialized_inner(inner, block_id);
        let target = {
            let st = inner.state.borrow();
            let same_kind_ordinal = st
                .blocks
                .iter()
                .filter(|b| b.kind == EditBlockKind::Table)
                .position(|b| b.id == block_id)
                .unwrap_or(0);
            st.blocks
                .iter()
                .find(|b| b.id == block_id && b.kind == EditBlockKind::Table)
                .and_then(|b| {
                    b.table_card.clone().map(|card| {
                        (
                            b.first_line,
                            b.last_line,
                            b.fingerprint,
                            same_kind_ordinal,
                            card,
                        )
                    })
                })
        };
        let Some((first_line, last_line, source_fingerprint, same_kind_ordinal, card)) = target
        else {
            return;
        };
        let Some((start_iter, _, raw_slice)) =
            Self::read_buffer_line_slice(&buffer, first_line, last_line)
        else {
            return;
        };
        let Some(model) = TableEditorModel::parse(&raw_slice) else {
            return;
        };
        let r = row.min(model.row_count().saturating_sub(1));
        let c = col.min(model.col_count().saturating_sub(1));
        let src = model.cell(r, c).to_string();
        let align = model.alignment(c);
        let expand_irregular = card.row_col_counts().1 < model.col_count();
        let model_for_expand = expand_irregular.then(|| model.clone());
        let anchor_mark = buffer.create_mark(None, &start_iter, true);

        {
            let mut st = inner.state.borrow_mut();
            if let Some(src_id) = st.inline_idle_sync_source.take() {
                src_id.remove();
            }
            let outer_gen = st.non_self_edit_gen;
            st.inline_session = Some(ActiveInlineSession {
                block_id,
                first_line,
                last_line,
                anchor_mark,
                source_fingerprint,
                synced_source: raw_slice,
                same_kind_ordinal,
                pending_idle_sync: false,
                last_sync_outer_gen: outer_gen,
                kind: InlineSessionKind::Table(TableSessionData {
                    synced_model: model.clone(),
                    model,
                    active_row: r,
                    active_col: c,
                    context_menu_open: false,
                    model_dirty: false,
                    outer_sync_stack: Vec::new(),
                }),
            });
        }
        if let Some(expanded_model) = model_for_expand {
            // F09：不规则超列 GFM 表格进入编辑时按最大列数展开网格，确保超额列可见且可导航编辑、零数据截断
            card.apply_optimistic_model(&expanded_model, Some((r, c)));
        } else {
            card.activate_cell(r, c, &src, align);
        }
        Self::sync_action_bar_state(inner);
        Self::notify_format_context_changed(inner, true);
    }

    pub(super) fn sync_draft_into_model(
        inner: &Rc<LivePreviewBlocksInner>,
        update_display_optimistic: bool,
    ) -> Option<(u64, usize, usize)> {
        let active_info = {
            let st = inner.state.borrow();
            let bid = st.table_session_id()?;
            let card = st
                .blocks
                .iter()
                .find(|b| b.id == bid)
                .and_then(|b| b.table_card.clone())?;
            let draft = card.current_draft();
            Some((bid, card, draft))
        }?;
        let (block_id, card, draft) = active_info;
        let (r, c, text) = draft?;
        let (changed, updated_src, align) = {
            let mut st = inner.state.borrow_mut();
            let sess = st.inline_session.as_mut()?;
            if sess.block_id != block_id {
                return None;
            }
            let data = sess.table_data_mut()?;
            let changed = data.model.set_cell(r, c, &text);
            if changed {
                data.model_dirty = true;
            }
            (
                changed,
                data.model.cell(r, c).to_string(),
                data.model.alignment(c),
            )
        };
        if update_display_optimistic {
            card.deactivate_cell(changed.then_some(updated_src.as_str()));
            if changed {
                card.update_cell_display_optimistic(r, c, &updated_src, align);
            }
        }
        Some((block_id, r, c))
    }

    fn commit_active_cell_draft_inner(
        inner: &Rc<LivePreviewBlocksInner>,
        update_display_optimistic: bool,
    ) -> bool {
        let _ = Self::sync_draft_into_model(inner, update_display_optimistic);
        Self::writeback_active_table_if_changed(inner)
    }

    pub(super) fn writeback_active_table_if_changed(inner: &Rc<LivePreviewBlocksInner>) -> bool {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return false;
        };
        if !view.is_editable() {
            return false;
        }
        let (block_id, first_line, last_line, serialized, new_model, undo_steps) = {
            let mut st = inner.state.borrow_mut();
            let outer_gen = st.non_self_edit_gen;
            let Some(sess) = st.inline_session.as_mut() else {
                return false;
            };
            let block_id = sess.block_id;
            let first_line = sess.first_line;
            let last_line = sess.last_line;
            let last_sync_outer_gen = sess.last_sync_outer_gen;
            let Some(data) = sess.table_data_mut() else {
                return false;
            };
            if !data.model_dirty {
                return false;
            }
            data.model_dirty = false;
            let undo_steps = if last_sync_outer_gen == outer_gen && buffer.can_undo() {
                data.outer_sync_stack
                    .iter()
                    .rposition(|prev| prev == &data.model)
                    .map(|idx| (idx, data.outer_sync_stack.len() - idx))
            } else {
                None
            };
            let serialized = data.model.serialize();
            let new_model = data.model.clone();
            sess.pending_idle_sync = false;
            (
                block_id, first_line, last_line, serialized, new_model, undo_steps,
            )
        };
        if serialized.is_empty() {
            return false;
        }

        let (truncate_idx, steps) = match undo_steps {
            Some((idx, n)) => (Some(idx), Some(n)),
            None => (None, None),
        };
        let mut model_opt = Some(new_model);
        let outcome = Self::writeback_folded_block_source(
            inner,
            &buffer,
            true,
            block_id,
            first_line,
            last_line,
            &serialized,
            steps,
            |st, new_last_line, outer_gen, via_undo| {
                if let Some(ref mut sess) = st.inline_session
                    && sess.block_id == block_id
                    && let Some(model) = model_opt.take()
                {
                    sess.synced_source = serialized.clone();
                    sess.last_line = new_last_line;
                    sess.last_sync_outer_gen = outer_gen;
                    if let Some(data) = sess.table_data_mut() {
                        if via_undo {
                            data.synced_model = model;
                            if let Some(idx) = truncate_idx {
                                data.outer_sync_stack.truncate(idx);
                            }
                        } else {
                            let prev = std::mem::replace(&mut data.synced_model, model);
                            data.outer_sync_stack.push(prev);
                        }
                    }
                }
            },
        );
        match outcome {
            FoldedWritebackResult::Unchanged => {
                if let Some(ref mut sess) = inner.state.borrow_mut().inline_session
                    && sess.block_id == block_id
                    && let Some(model) = model_opt
                    && let Some(data) = sess.table_data_mut()
                {
                    data.synced_model = model;
                }
                false
            }
            FoldedWritebackResult::Committed => true,
            FoldedWritebackResult::Aborted => {
                if let Some(sess) = inner.state.borrow_mut().inline_session.as_mut()
                    && sess.block_id == block_id
                    && let Some(data) = sess.table_data_mut()
                {
                    data.model_dirty = true;
                }
                false
            }
        }
    }

    fn table_has_uncommitted_draft(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) -> bool {
        let info = {
            let st = inner.state.borrow();
            let Some((sess, data)) = st.table_session() else {
                return false;
            };
            if sess.block_id != block_id {
                return false;
            }
            if data.model_dirty {
                return true;
            }
            let card = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.table_card.clone());
            let expected = data
                .model
                .cell(data.active_row, data.active_col)
                .to_string();
            (card, data.active_row, data.active_col, expected)
        };
        let (Some(card), r, c, expected) = info else {
            return false;
        };
        let Some((dr, dc, draft)) = card.current_draft() else {
            return false;
        };
        dr == r
            && dc == c
            && crate::editor::table_editor_model::escape_cell_for_padded_gfm(&draft) != expected
    }

    pub(super) fn close_table_editor_to_source_cursor(
        inner: &Rc<LivePreviewBlocksInner>,
    ) -> Option<(usize, usize)> {
        let sel_info = {
            let st = inner.state.borrow();
            let (sess, data) = st.table_session()?;
            let cell_sel = st
                .blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.table_card.as_ref())
                .and_then(EditableTableCard::active_selection_char_offsets);
            Some(cell_sel.unwrap_or((data.active_row, data.active_col, 0, 0)))
        };
        let Some((row, col, ins_off, bound_off)) = sel_info else {
            Self::close_table_editor_inner(inner, true, false);
            return None;
        };

        Self::commit_active_cell_draft_inner(inner, true);

        let mapped_outer = {
            let st = inner.state.borrow();
            let buffer = inner.buffer.upgrade();
            match (st.table_session(), buffer) {
                (Some((sess, _)), Some(buf)) => Some(map_table_cell_cursor_to_outer(
                    &buf,
                    sess.first_line,
                    sess.last_line,
                    row,
                    col,
                    ins_off,
                    bound_off,
                )),
                _ => None,
            }
        };

        Self::close_table_editor_inner(inner, false, false);
        mapped_outer
    }

    pub(super) fn close_table_editor_inner(
        inner: &Rc<LivePreviewBlocksInner>,
        commit_draft: bool,
        return_focus_to_edit_view: bool,
    ) {
        let range = inner
            .state
            .borrow()
            .table_session()
            .map(|(s, _)| (s.first_line, s.last_line));
        let Some((first, last)) = range else { return };
        if return_focus_to_edit_view {
            Self::preserve_inline_exit(inner, first, last);
        }

        if commit_draft {
            Self::commit_active_cell_draft_inner(inner, false);
            let id = inner.state.borrow().table_session_id();
            if id.is_some_and(|id| Self::table_has_uncommitted_draft(inner, id)) {
                return;
            }
        }
        let exit_range = inner
            .state
            .borrow()
            .table_session()
            .map(|(s, _)| (s.first_line, s.last_line));

        let buffer = inner.buffer.upgrade();
        let (card, popover_to_close) = {
            let mut st = inner.state.borrow_mut();
            let sess = st.take_inline_session_with_cleanup(buffer.as_ref());
            let card = sess.and_then(|s| {
                st.blocks
                    .iter()
                    .find(|b| b.id == s.block_id)
                    .and_then(|b| b.table_card.clone())
            });
            let pop = st.active_context_menu.take().and_then(|w| w.upgrade());
            (card, pop)
        };

        if let Some(pop) = popover_to_close {
            close_and_unparent_popover(&pop);
        }
        if let Some(card) = card {
            card.deactivate_cell(None);
        }

        if return_focus_to_edit_view && let Some((first, last)) = exit_range {
            Self::focus_after_inline_close(inner, first, last);
        }
        Self::notify_format_context_changed(inner, true);
    }

    pub(super) fn handle_table_cell_key(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
        action: TableCellKeyAction,
    ) -> bool {
        Self::preserve_viewport_inner(inner);

        match action {
            TableCellKeyAction::Escape => {
                Self::close_table_editor_inner(inner, true, true);
                true
            }
            TableCellKeyAction::UndoExternal => {
                if Self::table_has_uncommitted_draft(inner, block_id) {
                    let _ = Self::sync_draft_into_model(inner, false);
                    let _ = Self::writeback_active_table_if_changed(inner);
                }
                Self::close_table_editor_inner(inner, false, true);
                if let Some(buffer) = inner.buffer.upgrade()
                    && buffer.can_undo()
                {
                    buffer.undo();
                }
                true
            }
            TableCellKeyAction::RedoExternal => {
                // F06：存在未提交本地草稿或外层不可重做时直接吞掉快捷键，保留编辑态与草稿
                let has_draft = Self::table_has_uncommitted_draft(inner, block_id);
                let can_redo = inner.buffer.upgrade().is_some_and(|b| b.can_redo());
                if has_draft || !can_redo {
                    return true;
                }
                Self::close_table_editor_inner(inner, false, true);
                if let Some(buffer) = inner.buffer.upgrade()
                    && buffer.can_redo()
                {
                    buffer.redo();
                }
                true
            }
            TableCellKeyAction::TabForward => {
                let _ = Self::sync_draft_into_model(inner, false);
                let (is_last_cell, rows, cols) = {
                    let st = inner.state.borrow();
                    let Some((sess, data)) = st.table_session() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    let rows = data.model.row_count();
                    let cols = data.model.col_count();
                    (row + 1 >= rows && col + 1 >= cols, rows, cols)
                };
                if is_last_cell {
                    // 末行末格按 Tab：自动在底部新增空数据行并聚焦新行第 0 列
                    let rebuilt = {
                        let mut st = inner.state.borrow_mut();
                        let card = st
                            .blocks
                            .iter()
                            .find(|b| b.id == block_id)
                            .and_then(|b| b.table_card.clone());
                        let sess = st.inline_session.as_mut();
                        match (card, sess) {
                            (Some(card), Some(sess)) if sess.block_id == block_id => {
                                if let Some(data) = sess.table_data_mut()
                                    && let Some((nr, _)) = data.model.insert_row_below(row, col)
                                {
                                    data.active_row = nr;
                                    data.active_col = 0;
                                    data.model_dirty = true;
                                    Some((card, data.model.clone(), nr))
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        }
                    };
                    if let Some((card, model, nr)) = rebuilt {
                        card.apply_optimistic_model(&model, Some((nr, 0)));
                        Self::writeback_active_table_if_changed(inner);
                        Self::sync_action_bar_state(inner);
                    }
                    return true;
                }
                let (nr, nc) = if col + 1 < cols {
                    (row, col + 1)
                } else {
                    ((row + 1).min(rows.saturating_sub(1)), 0)
                };
                Self::switch_active_table_cell_after_sync(inner, block_id, nr, nc);
                true
            }
            TableCellKeyAction::TabBackward => {
                let _ = Self::sync_draft_into_model(inner, false);
                let cols = {
                    let st = inner.state.borrow();
                    let Some((sess, data)) = st.table_session() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    data.model.col_count()
                };
                let (pr, pc) = if col > 0 {
                    (row, col - 1)
                } else if row > 0 {
                    (row - 1, cols.saturating_sub(1))
                } else {
                    (0, 0)
                };
                if (pr, pc) == (row, col) {
                    Self::writeback_active_table_if_changed(inner);
                    return true;
                }
                Self::switch_active_table_cell_after_sync(inner, block_id, pr, pc);
                true
            }
            TableCellKeyAction::ReturnNextRow | TableCellKeyAction::DownEdge => {
                let _ = Self::sync_draft_into_model(inner, false);
                let (rows, first_line, last_line) = {
                    let st = inner.state.borrow();
                    let Some((sess, data)) = st.table_session() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    (data.model.row_count(), sess.first_line, sess.last_line)
                };
                if row + 1 < rows {
                    Self::switch_active_table_cell_after_sync(inner, block_id, row + 1, col);
                } else {
                    let Some(buffer) = inner.buffer.upgrade() else {
                        return false;
                    };
                    if Self::outside_block_iter(inner, &buffer, false, first_line, last_line)
                        .is_none()
                    {
                        return true;
                    }
                    Self::writeback_active_table_if_changed(inner);
                    let final_last = inner
                        .state
                        .borrow()
                        .table_session()
                        .map_or(last_line, |(s, _)| s.last_line);
                    Self::close_table_editor_inner(inner, false, false);
                    Self::place_cursor_outside_block(inner, false, first_line, final_last);
                }
                true
            }
            TableCellKeyAction::UpEdge => {
                let _ = Self::sync_draft_into_model(inner, false);
                let (first_line, last_line) = {
                    let st = inner.state.borrow();
                    let Some((sess, _)) = st.table_session() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    (sess.first_line, sess.last_line)
                };
                if row > 0 {
                    Self::switch_active_table_cell_after_sync(inner, block_id, row - 1, col);
                } else {
                    let Some(buffer) = inner.buffer.upgrade() else {
                        return false;
                    };
                    if Self::outside_block_iter(inner, &buffer, true, first_line, last_line)
                        .is_none()
                    {
                        return true;
                    }
                    Self::writeback_active_table_if_changed(inner);
                    Self::close_table_editor_inner(inner, false, false);
                    Self::place_cursor_outside_block(inner, true, first_line, last_line);
                }
                true
            }
        }
    }

    fn switch_active_table_cell_after_sync(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        next_row: usize,
        next_col: usize,
    ) {
        let prev_and_next = {
            let mut st = inner.state.borrow_mut();
            if let Some(src) = st.inline_idle_sync_source.take() {
                src.remove();
            }
            let card = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.table_card.clone());
            let sess = st.inline_session.as_mut();
            match (card, sess) {
                (Some(card), Some(sess)) if sess.block_id == block_id => {
                    sess.pending_idle_sync = false;
                    let Some(data) = sess.table_data_mut() else {
                        return;
                    };
                    let pr = data.active_row;
                    let pc = data.active_col;
                    let prev_src = data.model.cell(pr, pc).to_string();
                    let prev_align = data.model.alignment(pc);
                    let nr = next_row.min(data.model.row_count().saturating_sub(1));
                    let nc = next_col.min(data.model.col_count().saturating_sub(1));
                    data.active_row = nr;
                    data.active_col = nc;
                    let next_src = data.model.cell(nr, nc).to_string();
                    let next_align = data.model.alignment(nc);
                    Some((
                        card, pr, pc, prev_src, prev_align, nr, nc, next_src, next_align,
                    ))
                }
                _ => None,
            }
        };
        let Some((card, pr, pc, prev_src, prev_align, nr, nc, next_src, next_align)) =
            prev_and_next
        else {
            return;
        };
        // 先 0ms 乐观切格与刷新旧格显示，再执行原子写回，避免切格等待后台
        card.deactivate_cell(Some(&prev_src));
        card.update_cell_display_optimistic(pr, pc, &prev_src, prev_align);
        card.activate_cell(nr, nc, &next_src, next_align);
        Self::writeback_active_table_if_changed(inner);
        Self::sync_action_bar_state(inner);
        Self::notify_format_context_changed(inner, true);
    }

    pub(super) fn handle_table_action(inner: &Rc<LivePreviewBlocksInner>, action: TableAction) {
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        if inner.state.borrow().code_session_id().is_some() {
            Self::close_code_editor_inner(inner, true, false);
        }
        Self::preserve_viewport_inner(inner);

        let Some(block_id) = inner.state.borrow().table_session_id() else {
            return;
        };

        if action == TableAction::EditSource {
            Self::close_table_editor_inner(inner, true, false);
            Self::enter_block_source_inner(inner, block_id, None);
            return;
        }

        // 先把活动格草稿合入内存模型，使“草稿 + 结构操作”合并为单步原子撤销动作
        let _ = Self::sync_draft_into_model(inner, false);

        let applied = {
            let mut st = inner.state.borrow_mut();
            let card = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.table_card.clone());
            let sess = st.inline_session.as_mut();
            match (card, sess) {
                (Some(card), Some(sess)) if sess.block_id == block_id => {
                    let Some(data) = sess.table_data_mut() else {
                        return;
                    };
                    let (r, c) = (data.active_row, data.active_col);
                    let next_pos = match action {
                        TableAction::InsertRowAbove => data.model.insert_row_above(r, c),
                        TableAction::InsertRowBelow => data.model.insert_row_below(r, c),
                        TableAction::DeleteRow => data.model.delete_row(r, c),
                        TableAction::InsertColLeft => data.model.insert_col_left(r, c),
                        TableAction::InsertColRight => data.model.insert_col_right(r, c),
                        TableAction::DeleteCol => data.model.delete_col(r, c),
                        TableAction::Align(align) => {
                            data.model.set_col_alignment(c, align).then_some((r, c))
                        }
                        TableAction::EditSource => None,
                    };
                    if let Some((nr, nc)) = next_pos {
                        data.active_row = nr;
                        data.active_col = nc;
                        data.model_dirty = true;
                        Some((card, data.model.clone(), nr, nc))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };

        if let Some((card, model, nr, nc)) = applied {
            card.apply_optimistic_model(&model, Some((nr, nc)));
            Self::writeback_active_table_if_changed(inner);
            Self::sync_action_bar_state(inner);
        }
    }

    pub(super) fn handle_table_cell_right_clicked(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
        anchor: gtk4::Widget,
        x: f64,
        y: f64,
    ) {
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        Self::enter_table_cell(inner, block_id, row, col);
        // F02：先取出旧菜单并在释放 `inner.state` 借用后再 popdown/unparent，防止 GTK4 同步 `closed` 信号重入 panic
        let prev_popover = inner
            .state
            .borrow_mut()
            .active_context_menu
            .take()
            .and_then(|w| w.upgrade());
        if let Some(prev) = prev_popover {
            close_and_unparent_popover(&prev);
        }
        let (model, r, c, menu_gen) = {
            let mut st = inner.state.borrow_mut();
            st.context_menu_gen = st.context_menu_gen.wrapping_add(1);
            let menu_gen = st.context_menu_gen;
            let Some(data) = st
                .inline_session
                .as_mut()
                .and_then(ActiveInlineSession::table_data_mut)
            else {
                return;
            };
            data.context_menu_open = true;
            (
                data.model.clone(),
                data.active_row,
                data.active_col,
                menu_gen,
            )
        };
        let weak_act = Rc::downgrade(inner);
        let weak_closed = Rc::downgrade(inner);
        let pop = show_table_context_menu(
            &anchor,
            x,
            y,
            &model,
            r,
            c,
            Rc::new(move |action| {
                if let Some(inner) = weak_act.upgrade() {
                    Self::handle_table_action(&inner, action);
                }
            }),
            Rc::new(move || {
                let clear_if_matching = |inner: &Rc<LivePreviewBlocksInner>| {
                    if let Ok(mut st) = inner.state.try_borrow_mut() {
                        if st.context_menu_gen == menu_gen {
                            if let Some(data) = st
                                .inline_session
                                .as_mut()
                                .and_then(ActiveInlineSession::table_data_mut)
                            {
                                data.context_menu_open = false;
                            }
                            st.active_context_menu = None;
                        }
                        return true;
                    }
                    false
                };
                if let Some(inner) = weak_closed.upgrade()
                    && !clear_if_matching(&inner)
                {
                    let weak_idle = Rc::downgrade(&inner);
                    glib::idle_add_local_once(move || {
                        if let Some(inner) = weak_idle.upgrade() {
                            let mut st = inner.state.borrow_mut();
                            if st.context_menu_gen == menu_gen {
                                if let Some(data) = st
                                    .inline_session
                                    .as_mut()
                                    .and_then(ActiveInlineSession::table_data_mut)
                                {
                                    data.context_menu_open = false;
                                }
                                st.active_context_menu = None;
                            }
                        }
                    });
                }
            }),
        );
        {
            let mut st = inner.state.borrow_mut();
            if st.context_menu_gen == menu_gen {
                st.active_context_menu = Some(pop.downgrade());
            }
        }
    }

    fn matches_table_cell(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) -> bool {
        inner.state.borrow().table_session().is_some_and(|(s, d)| {
            s.block_id == block_id && d.active_row == row && d.active_col == col
        })
    }

    pub(super) fn handle_table_cell_content_changed(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        if Self::matches_table_cell(inner, block_id, row, col) {
            Self::schedule_table_idle_sync(inner, block_id, row, col);
            Self::notify_format_context_changed(inner, false);
        }
    }

    pub(super) fn handle_table_cell_selection_changed(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        if Self::matches_table_cell(inner, block_id, row, col) {
            Self::notify_format_context_changed(inner, false);
        }
    }

    pub(super) fn handle_table_cell_preedit_changed(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
        _active: bool,
    ) {
        if Self::matches_table_cell(inner, block_id, row, col) {
            Self::notify_format_context_changed(inner, true);
        }
    }

    pub(super) fn handle_table_cell_format_shortcut(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
        action: hortus_ffi::MarkdownFormatAction,
    ) -> bool {
        if !Self::matches_table_cell(inner, block_id, row, col) {
            return false;
        }
        let cb = inner.on_format_shortcut.borrow().clone();
        if let Some(cb) = cb {
            cb(action)
        } else {
            Self::apply_inline_format_to_active_table_cell_inner(inner, action)
        }
    }

    pub(super) fn apply_inline_format_to_active_table_cell_inner(
        inner: &Rc<LivePreviewBlocksInner>,
        action: hortus_ffi::MarkdownFormatAction,
    ) -> bool {
        if !crate::editor::format_toolbar::FormatToolbarState::is_inline_action(action) {
            return false;
        }
        let Some(view) = inner.view.upgrade() else {
            return false;
        };
        if !view.is_editable() {
            return false;
        }
        let card = {
            let st = inner.state.borrow();
            let Some(bid) = st.table_session_id() else {
                return false;
            };
            st.blocks
                .iter()
                .find(|b| b.id == bid)
                .and_then(|b| b.table_card.clone())
        };
        let Some(card) = card else {
            return false;
        };
        let applied = card.apply_inline_format_to_active_cell(action);
        Self::notify_format_context_changed(inner, true);
        applied
    }

    fn schedule_table_idle_sync(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        let mut st = inner.state.borrow_mut();
        if let Some(old) = st.inline_idle_sync_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::timeout_add_local_once(
            Duration::from_millis(CODE_IDLE_SYNC_DEBOUNCE_MS),
            move || {
                let Some(inner) = weak.upgrade() else { return };
                let can_flush = {
                    let mut st = inner.state.borrow_mut();
                    st.inline_idle_sync_source = None;
                    let preedit = st
                        .blocks
                        .iter()
                        .find(|b| b.id == block_id)
                        .and_then(|b| b.table_card.as_ref())
                        .is_some_and(EditableTableCard::is_preedit_active);
                    let Some(sess) = st.inline_session.as_mut() else {
                        return;
                    };
                    let matches = sess.block_id == block_id
                        && sess
                            .table_data()
                            .is_some_and(|d| d.active_row == row && d.active_col == col);
                    if !matches {
                        return;
                    }
                    if preedit {
                        sess.pending_idle_sync = true;
                        false
                    } else {
                        sess.pending_idle_sync = false;
                        true
                    }
                };
                if can_flush {
                    let _ = Self::sync_draft_into_model(&inner, false);
                    let _ = Self::writeback_active_table_if_changed(&inner);
                }
            },
        );
        st.inline_idle_sync_source = Some(src);
    }

    pub(super) fn handle_table_cell_preedit_ended(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        let should_reschedule = {
            let mut st = inner.state.borrow_mut();
            let has_idle = st.inline_idle_sync_source.is_some();
            let Some(sess) = st.inline_session.as_mut() else {
                return;
            };
            let matches = sess.block_id == block_id
                && sess
                    .table_data()
                    .is_some_and(|d| d.active_row == row && d.active_col == col);
            if !matches {
                return;
            }
            let had_pending = std::mem::take(&mut sess.pending_idle_sync);
            had_pending || !has_idle
        };
        if should_reschedule && Self::table_has_uncommitted_draft(inner, block_id) {
            Self::schedule_table_idle_sync(inner, block_id, row, col);
        }
    }

    pub(super) fn handle_table_cell_focus_out(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        let mut st = inner.state.borrow_mut();
        if let Some(old) = st.inline_focus_out_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            let should_close = {
                let mut st = inner.state.borrow_mut();
                st.inline_focus_out_source = None;
                let Some((sess, data)) = st.table_session() else {
                    return;
                };
                if sess.block_id != block_id
                    || data.active_row != row
                    || data.active_col != col
                    || data.context_menu_open
                {
                    return;
                }
                let card = st
                    .blocks
                    .iter()
                    .find(|b| b.id == block_id)
                    .and_then(|b| b.table_card.clone());
                let bar = st.table_action_bar.clone();
                let focus_widget = inner
                    .view
                    .upgrade()
                    .and_then(|v| v.root())
                    .and_then(|r| r.focus());
                let inside_table = focus_widget
                    .as_ref()
                    .is_some_and(|w| card.as_ref().is_some_and(|c| c.contains_widget(w)));
                let inside_bar = focus_widget
                    .as_ref()
                    .is_some_and(|w| bar.as_ref().is_some_and(|b| b.contains_widget(w)));
                let inside_popover = focus_widget
                    .as_ref()
                    .is_some_and(|w| w.ancestor(gtk4::Popover::static_type()).is_some());
                let inside_format_toolbar =
                    Self::is_focus_in_format_toolbar(&inner, focus_widget.as_ref());
                !(inside_table
                    || inside_bar
                    || inside_popover
                    || inside_format_toolbar
                    || Self::focus_in_other_visible_pane(&inner, focus_widget.as_ref()))
            };
            if should_close {
                Self::close_table_editor_inner(&inner, true, false);
            }
        });
        st.inline_focus_out_source = Some(src);
    }

    /// 供自动化场景与测试直接按表索引进入指定单元格的格内编辑。
    #[cfg(any(test, feature = "automation"))]
    pub fn activate_table_cell_by_table_index(
        &self,
        table_index: usize,
        row: usize,
        col: usize,
    ) -> bool {
        let block_id = self
            .inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter(|b| b.kind == EditBlockKind::Table)
            .nth(table_index)
            .map(|b| b.id);
        let Some(bid) = block_id else {
            return false;
        };
        Self::enter_table_cell(&self.inner, bid, row, col);
        self.is_table_editing()
    }

    /// 供自动化场景与测试触发当前活动表格的结构/对齐/源码操作。
    #[cfg(any(test, feature = "automation"))]
    pub fn trigger_table_action(&self, action: TableAction) {
        Self::handle_table_action(&self.inner, action);
    }

    #[cfg(test)]
    pub fn active_table_cell(&self) -> Option<(usize, usize)> {
        self.inner
            .state
            .borrow()
            .table_session()
            .map(|(_, d)| (d.active_row, d.active_col))
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn active_table_text_view(&self) -> Option<gtk4::TextView> {
        let st = self.inner.state.borrow();
        let bid = st.table_session_id()?;
        st.blocks
            .iter()
            .find(|b| b.id == bid)
            .and_then(|b| b.table_card.as_ref())
            .and_then(EditableTableCard::active_text_view)
    }

    #[cfg(test)]
    pub fn active_table_card(&self) -> Option<EditableTableCard> {
        let st = self.inner.state.borrow();
        let bid = st.table_session_id()?;
        st.blocks
            .iter()
            .find(|b| b.id == bid)
            .and_then(|b| b.table_card.clone())
    }

    #[cfg(test)]
    pub fn table_cards(&self) -> Vec<EditableTableCard> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter_map(|b| b.table_card.clone())
            .collect()
    }

    #[cfg(test)]
    pub fn table_action_bar(&self) -> Option<TableFloatingActionBar> {
        self.inner.state.borrow().table_action_bar.clone()
    }

    #[cfg(test)]
    pub fn dispatch_table_key_for_test(&self, action: TableCellKeyAction) -> bool {
        let info = {
            let st = self.inner.state.borrow();
            let Some((sess, data)) = st.table_session() else {
                return false;
            };
            let preedit = st
                .blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.table_card.as_ref())
                .is_some_and(EditableTableCard::is_preedit_active);
            (sess.block_id, data.active_row, data.active_col, preedit)
        };
        if info.3 {
            return false;
        }
        Self::handle_table_cell_key(&self.inner, info.0, info.1, info.2, action)
    }

    #[cfg(test)]
    pub fn open_table_context_menu_for_test(
        &self,
        table_index: usize,
        row: usize,
        col: usize,
    ) -> Option<gtk4::Popover> {
        let info = {
            let st = self.inner.state.borrow();
            st.blocks
                .iter()
                .filter(|b| b.kind == EditBlockKind::Table)
                .nth(table_index)
                .and_then(|b| b.table_card.clone().map(|c| (b.id, c)))
        }?;
        let anchor: gtk4::Widget = info.1.grid_widget().clone().upcast();
        Self::handle_table_cell_right_clicked(&self.inner, info.0, row, col, anchor, 12.0, 12.0);
        self.inner
            .state
            .borrow()
            .active_context_menu
            .as_ref()
            .and_then(glib::WeakRef::upgrade)
    }
}

/// 将 GFM 表格中 `(row, col)` 单元格内的光标/选区字符偏移精准映射至外层 `edit_buffer` 源码字符偏移。
fn map_table_cell_cursor_to_outer(
    buffer: &gtk4::TextBuffer,
    first_line: usize,
    last_line: usize,
    row: usize,
    col: usize,
    ins_off: usize,
    bound_off: usize,
) -> (usize, usize) {
    let total_lines = buffer.line_count().max(1) as usize;
    let target_line = if row == 0 {
        first_line
    } else {
        first_line + 1 + row
    }
    .min(last_line)
    .min(total_lines - 1);
    let Some(line_start_it) = buffer.iter_at_line(target_line as i32) else {
        return (0, 0);
    };
    let line_start_char = line_start_it.offset().max(0) as usize;
    let mut line_end_it = line_start_it;
    if !line_end_it.ends_line() {
        let _ = line_end_it.forward_to_line_end();
    }
    let line_text = buffer.text(&line_start_it, &line_end_it, true);
    let Some((cell_start, cell)) =
        crate::editor::table_editor_model::source_cell_span(&line_text, col)
    else {
        return (line_start_char, line_start_char);
    };
    // The native editor holds raw GFM (including escapes and <br>) so its
    // character offsets already correspond to the trimmed source cell.
    let length = cell.chars().count();
    let to_outer = |offset: usize| line_start_char + cell_start + offset.min(length);
    (to_outer(ins_off), to_outer(bound_off))
}
