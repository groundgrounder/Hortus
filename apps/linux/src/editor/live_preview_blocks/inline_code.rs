// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态围栏代码块原位编辑会话、写回事务与键盘/IME 交互。

use super::{
    ActiveCodeSession, CODE_IDLE_SYNC_DEBOUNCE_MS, EditBlockKind, FoldedWritebackResult,
    LivePreviewBlocksController, LivePreviewBlocksInner, WritebackSessionKind,
};
use crate::editor::code_block_editor::{
    CodeBlockKeyAction, FencedCodeModel, InlineCodeBlockEditor,
};
use gtk4::glib;
use gtk4::prelude::*;
use std::rc::Rc;
use std::time::Duration;

impl LivePreviewBlocksController {
    pub(super) fn enter_code_block(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        cursor_char_offset: Option<i32>,
    ) {
        Self::enter_code_block_with_scroll_pin(inner, block_id, cursor_char_offset, true);
    }

    pub(super) fn enter_code_block_with_scroll_pin(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        cursor_char_offset: Option<i32>,
        pin_scroll: bool,
    ) {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        if pin_scroll {
            Self::preserve_inline_height_change(inner, block_id);
        }

        if inner.state.borrow().table_session.is_some() {
            Self::close_table_editor_inner(inner, true, false);
        }
        let existing_bid = inner
            .state
            .borrow()
            .code_session
            .as_ref()
            .map(|s| s.block_id);
        if let Some(prev_bid) = existing_bid {
            if prev_bid == block_id {
                let editor = inner
                    .state
                    .borrow()
                    .blocks
                    .iter()
                    .find(|b| b.id == block_id)
                    .and_then(|b| b.code_editor.clone());
                if let Some(ed) = editor {
                    ed.activate(cursor_char_offset);
                }
                return;
            }
            Self::close_code_editor_inner(inner, true, false);
        }

        let target = {
            let st = inner.state.borrow();
            let same_kind_ordinal = st
                .blocks
                .iter()
                .filter(|b| b.kind == EditBlockKind::CodeBlock)
                .position(|b| b.id == block_id)
                .unwrap_or(0);
            st.blocks
                .iter()
                .find(|b| b.id == block_id && b.kind == EditBlockKind::CodeBlock)
                .and_then(|b| {
                    b.code_editor.clone().map(|ed| {
                        (
                            b.first_line,
                            b.last_line,
                            b.fingerprint,
                            same_kind_ordinal,
                            ed,
                        )
                    })
                })
        };
        let Some((first_line, last_line, source_fingerprint, same_kind_ordinal, editor)) = target
        else {
            return;
        };
        let Some((start_iter, _, raw_slice)) =
            Self::read_buffer_line_slice(&buffer, first_line, last_line)
        else {
            return;
        };
        let Some(model) = FencedCodeModel::parse(&raw_slice) else {
            return;
        };
        let synced_body = model.body().to_owned();
        if editor.current_code() != synced_body {
            editor.reset_code_and_rehighlight(&synced_body);
        }
        let anchor_mark = buffer.create_mark(None, &start_iter, true);

        {
            let mut st = inner.state.borrow_mut();
            if let Some(src) = st.code_focus_out_source.take() {
                src.remove();
            }
            if let Some(src) = st.code_idle_sync_source.take() {
                src.remove();
            }
            let outer_gen = st.non_self_edit_gen;
            st.code_session = Some(ActiveCodeSession {
                block_id,
                first_line,
                last_line,
                anchor_mark,
                source_fingerprint,
                synced_source: raw_slice,
                same_kind_ordinal,
                model,
                synced_body,
                pending_idle_sync: false,
                outer_sync_stack: Vec::new(),
                last_sync_outer_gen: outer_gen,
            });
        }
        editor.activate(cursor_char_offset);
        Self::notify_format_context_changed(inner, true);
    }

    pub(super) fn writeback_active_code_if_changed(inner: &Rc<LivePreviewBlocksInner>) -> bool {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return false;
        };
        if !view.is_editable() {
            return false;
        }
        let draft_info = {
            let st = inner.state.borrow();
            let Some(sess) = st.code_session.as_ref() else {
                return false;
            };
            let Some(ed) = st
                .blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.code_editor.clone())
            else {
                return false;
            };
            let current = ed.current_code();
            if current == sess.synced_body {
                return false;
            }
            (sess.block_id, sess.first_line, sess.last_line, current)
        };
        let (block_id, first_line, last_line, new_body) = draft_info;

        let (serialized, undo_steps) = {
            let mut st = inner.state.borrow_mut();
            let outer_gen = st.non_self_edit_gen;
            let Some(sess) = st.code_session.as_mut() else {
                return false;
            };
            if sess.block_id != block_id {
                return false;
            }
            sess.pending_idle_sync = false;
            let undo_steps = if sess.last_sync_outer_gen == outer_gen && buffer.can_undo() {
                sess.outer_sync_stack
                    .iter()
                    .rposition(|prev| prev == &new_body)
                    .map(|idx| (idx, sess.outer_sync_stack.len() - idx))
            } else {
                None
            };
            let _ = sess.model.set_body(&new_body);
            (sess.model.serialize(), undo_steps)
        };
        if serialized.is_empty() {
            return false;
        }

        let (truncate_idx, steps) = match undo_steps {
            Some((idx, n)) => (Some(idx), Some(n)),
            None => (None, None),
        };
        let mut body_opt = Some(new_body);
        let outcome = Self::writeback_folded_block_source(
            inner,
            &buffer,
            WritebackSessionKind::Code,
            block_id,
            first_line,
            last_line,
            &serialized,
            steps,
            |st, new_last_line, outer_gen, via_undo| {
                if let Some(ref mut sess) = st.code_session
                    && sess.block_id == block_id
                    && let Some(body) = body_opt.take()
                {
                    sess.synced_source = serialized.clone();
                    if via_undo {
                        sess.last_line = new_last_line;
                        sess.synced_body = body;
                        if let Some(idx) = truncate_idx {
                            sess.outer_sync_stack.truncate(idx);
                        }
                        sess.last_sync_outer_gen = outer_gen;
                    } else {
                        let prev = std::mem::replace(&mut sess.synced_body, body);
                        sess.outer_sync_stack.push(prev);
                        sess.last_sync_outer_gen = outer_gen;
                        sess.last_line = new_last_line;
                    }
                }
            },
        );
        match outcome {
            FoldedWritebackResult::Unchanged => {
                if let Some(ref mut sess) = inner.state.borrow_mut().code_session
                    && sess.block_id == block_id
                    && let Some(body) = body_opt
                {
                    sess.synced_body = body;
                }
                false
            }
            FoldedWritebackResult::Committed => true,
            FoldedWritebackResult::Aborted => false,
        }
    }

    fn code_has_uncommitted_draft(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) -> bool {
        let info = {
            let st = inner.state.borrow();
            let Some(sess) = st.code_session.as_ref() else {
                return false;
            };
            if sess.block_id != block_id {
                return false;
            }
            let ed = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.code_editor.clone());
            (ed, sess.synced_body.clone())
        };
        let (Some(ed), synced) = info else {
            return false;
        };
        ed.current_code() != synced
    }

    pub(super) fn close_code_editor_to_source_cursor(
        inner: &Rc<LivePreviewBlocksInner>,
    ) -> Option<(usize, usize)> {
        let sel_in_body = {
            let st = inner.state.borrow();
            let sess = st.code_session.as_ref()?;
            st.blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.code_editor.as_ref())
                .map(InlineCodeBlockEditor::selection_char_offsets)
        };
        let Some((ins_off, bound_off)) = sel_in_body else {
            Self::close_code_editor_inner(inner, true, false);
            return None;
        };

        Self::writeback_active_code_if_changed(inner);

        let mapped_outer = {
            let st = inner.state.borrow();
            let buffer = inner.buffer.upgrade();
            match (st.code_session.as_ref(), buffer) {
                (Some(sess), Some(buf)) => {
                    let block_start_char = buf
                        .iter_at_line(sess.first_line as i32)
                        .map(|it| it.offset().max(0) as usize)
                        .unwrap_or(0);
                    let total_chars = buf.char_count().max(0) as usize;
                    let outer_ins = (block_start_char
                        + sess.model.body_char_offset_to_source_offset(ins_off))
                    .min(total_chars);
                    let outer_bound = (block_start_char
                        + sess.model.body_char_offset_to_source_offset(bound_off))
                    .min(total_chars);
                    Some((outer_ins, outer_bound))
                }
                _ => None,
            }
        };

        Self::close_code_editor_inner(inner, false, false);
        mapped_outer
    }

    pub(super) fn close_code_editor_inner(
        inner: &Rc<LivePreviewBlocksInner>,
        commit_draft: bool,
        return_focus_to_edit_view: bool,
    ) {
        let range = inner
            .state
            .borrow()
            .code_session
            .as_ref()
            .map(|s| (s.first_line, s.last_line));
        let Some((first, last)) = range else { return };
        if return_focus_to_edit_view {
            Self::preserve_inline_exit(inner, first, last);
        }

        if commit_draft {
            Self::writeback_active_code_if_changed(inner);
            let id = inner
                .state
                .borrow()
                .code_session
                .as_ref()
                .map(|s| s.block_id);
            if id.is_some_and(|id| Self::code_has_uncommitted_draft(inner, id)) {
                return;
            }
        }
        let exit_range = inner
            .state
            .borrow()
            .code_session
            .as_ref()
            .map(|s| (s.first_line, s.last_line));

        let (editor_and_synced, anchor_mark) = {
            let mut st = inner.state.borrow_mut();
            if let Some(src) = st.code_focus_out_source.take() {
                src.remove();
            }
            if let Some(src) = st.code_idle_sync_source.take() {
                src.remove();
            }
            let sess = st.code_session.take();
            let mark = sess.as_ref().map(|s| s.anchor_mark.clone());
            let ed_info = sess.and_then(|s| {
                st.blocks
                    .iter()
                    .find(|b| b.id == s.block_id)
                    .and_then(|b| b.code_editor.clone())
                    .map(|ed| (ed, s.synced_body))
            });
            (ed_info, mark)
        };
        if let (Some(mark), Some(buf)) = (anchor_mark, inner.buffer.upgrade()) {
            super::delete_mark_if_valid(&buf, &mark);
        }

        if let Some((ed, synced_body)) = editor_and_synced {
            ed.deactivate();
            // F06：丢弃本地未提交改动时将卡片文本复位回已同步正文并重刷高亮，防止视觉与底层源码分裂
            if !commit_draft && ed.current_code() != synced_body {
                ed.reset_code_and_rehighlight(&synced_body);
            }
        }

        if return_focus_to_edit_view && let Some((first, last)) = exit_range {
            Self::focus_after_inline_close(inner, first, last);
        }
        Self::notify_format_context_changed(inner, true);
    }

    pub(super) fn handle_code_block_key(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        action: CodeBlockKeyAction,
    ) -> bool {
        match action {
            CodeBlockKeyAction::Escape => {
                Self::close_code_editor_inner(inner, true, true);
                true
            }
            CodeBlockKeyAction::UndoExternal => {
                // F06：若 code_idle_sync 后本地 Ctrl+Z 已退回到与 synced_body 不一致，先对齐外层撤销栈再继续透传
                if Self::code_has_uncommitted_draft(inner, block_id) {
                    let _ = Self::writeback_active_code_if_changed(inner);
                }
                Self::close_code_editor_inner(inner, false, true);
                if let Some(buffer) = inner.buffer.upgrade()
                    && buffer.can_undo()
                {
                    buffer.undo();
                }
                true
            }
            CodeBlockKeyAction::RedoExternal => {
                // F06：存在未提交本地草稿或外层不可重做时直接吞掉快捷键，保留编辑态与草稿
                let has_draft = Self::code_has_uncommitted_draft(inner, block_id);
                let can_redo = inner.buffer.upgrade().is_some_and(|b| b.can_redo());
                if has_draft || !can_redo {
                    return true;
                }
                Self::close_code_editor_inner(inner, false, true);
                if let Some(buffer) = inner.buffer.upgrade()
                    && buffer.can_redo()
                {
                    buffer.redo();
                }
                true
            }
            CodeBlockKeyAction::UpEdge => {
                let (first_line, last_line) = {
                    let st = inner.state.borrow();
                    let Some(sess) = st.code_session.as_ref() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    (sess.first_line, sess.last_line)
                };
                if first_line == 0 {
                    return false;
                }
                Self::writeback_active_code_if_changed(inner);
                let final_last = inner
                    .state
                    .borrow()
                    .code_session
                    .as_ref()
                    .map_or(last_line, |s| s.last_line);
                Self::close_code_editor_inner(inner, false, false);
                Self::place_cursor_outside_block(inner, true, first_line, final_last);
                true
            }
            CodeBlockKeyAction::DownEdge => {
                let (first_line, last_line) = {
                    let st = inner.state.borrow();
                    let Some(sess) = st.code_session.as_ref() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    (sess.first_line, sess.last_line)
                };
                Self::writeback_active_code_if_changed(inner);
                let final_last = inner
                    .state
                    .borrow()
                    .code_session
                    .as_ref()
                    .map_or(last_line, |s| s.last_line);
                let total_lines = inner
                    .buffer
                    .upgrade()
                    .map_or(0, |b| b.line_count().max(1) as usize);
                if final_last + 1 >= total_lines {
                    return false;
                }
                Self::close_code_editor_inner(inner, false, false);
                Self::place_cursor_outside_block(inner, false, first_line, final_last);
                true
            }
        }
    }

    pub(super) fn handle_code_block_focus_out(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) {
        let mut st = inner.state.borrow_mut();
        if let Some(old) = st.code_focus_out_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            let should_close = {
                let mut st = inner.state.borrow_mut();
                st.code_focus_out_source = None;
                let Some(sess) = st.code_session.as_ref() else {
                    return;
                };
                if sess.block_id != block_id {
                    return;
                }
                let editor = st
                    .blocks
                    .iter()
                    .find(|b| b.id == block_id)
                    .and_then(|b| b.code_editor.clone());
                let focus_widget = inner
                    .view
                    .upgrade()
                    .and_then(|v| v.root())
                    .and_then(|r| r.focus());
                let inside_card = focus_widget
                    .as_ref()
                    .is_some_and(|w| editor.as_ref().is_some_and(|e| e.contains_widget(w)));
                let inside_format_toolbar =
                    Self::is_focus_in_format_toolbar(&inner, focus_widget.as_ref());
                !(inside_card
                    || inside_format_toolbar
                    || Self::focus_in_other_visible_pane(&inner, focus_widget.as_ref()))
            };
            if should_close {
                Self::close_code_editor_inner(&inner, true, false);
            }
        });
        st.code_focus_out_source = Some(src);
    }

    pub(super) fn handle_code_block_content_changed(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        line_count_changed: bool,
    ) {
        if line_count_changed {
            Self::preserve_inline_height_change(inner, block_id);
            Self::schedule_reposition_inner(inner);
        }
        Self::schedule_code_idle_sync(inner, block_id);
    }

    fn schedule_code_idle_sync(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) {
        let mut st = inner.state.borrow_mut();
        if let Some(old) = st.code_idle_sync_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::timeout_add_local_once(
            Duration::from_millis(CODE_IDLE_SYNC_DEBOUNCE_MS),
            move || {
                let Some(inner) = weak.upgrade() else { return };
                let can_flush = {
                    let mut st = inner.state.borrow_mut();
                    st.code_idle_sync_source = None;
                    let preedit = st
                        .blocks
                        .iter()
                        .find(|b| b.id == block_id)
                        .and_then(|b| b.code_editor.as_ref())
                        .is_some_and(InlineCodeBlockEditor::is_preedit_active);
                    let Some(sess) = st.code_session.as_mut() else {
                        return;
                    };
                    if sess.block_id != block_id {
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
                    Self::writeback_active_code_if_changed(&inner);
                }
            },
        );
        st.code_idle_sync_source = Some(src);
    }

    pub(super) fn handle_code_block_preedit_ended(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
    ) {
        let should_reschedule = {
            let mut st = inner.state.borrow_mut();
            let Some(sess) = st.code_session.as_mut() else {
                return;
            };
            if sess.block_id != block_id {
                return;
            }
            let had_pending = std::mem::take(&mut sess.pending_idle_sync);
            had_pending || st.code_idle_sync_source.is_none()
        };
        if should_reschedule && Self::code_has_uncommitted_draft(inner, block_id) {
            Self::schedule_code_idle_sync(inner, block_id);
        }
    }

    /// 供自动化场景与测试直接按代码块索引原位激活代码卡片编辑。
    #[cfg(any(test, feature = "automation"))]
    pub fn activate_code_block_by_index(
        &self,
        code_index: usize,
        cursor_char_offset: Option<i32>,
    ) -> bool {
        let block_id = self
            .inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter(|b| b.kind == EditBlockKind::CodeBlock)
            .nth(code_index)
            .map(|b| b.id);
        let Some(bid) = block_id else {
            return false;
        };
        Self::enter_code_block(&self.inner, bid, cursor_char_offset);
        self.is_code_editing()
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn active_code_text_view(&self) -> Option<gtk4::TextView> {
        let st = self.inner.state.borrow();
        let sess = st.code_session.as_ref()?;
        st.blocks
            .iter()
            .find(|b| b.id == sess.block_id)
            .and_then(|b| b.code_card.as_ref())
            .map(|c| c.text_view().clone())
    }

    #[cfg(test)]
    pub fn code_editors(&self) -> Vec<InlineCodeBlockEditor> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter_map(|b| b.code_editor.clone())
            .collect()
    }

    #[cfg(test)]
    pub fn active_code_editor(&self) -> Option<InlineCodeBlockEditor> {
        let st = self.inner.state.borrow();
        let sess = st.code_session.as_ref()?;
        st.blocks
            .iter()
            .find(|b| b.id == sess.block_id)
            .and_then(|b| b.code_editor.clone())
    }

    #[cfg(test)]
    pub fn dispatch_code_key_for_test(&self, action: CodeBlockKeyAction) -> bool {
        let Some(bid) = self
            .inner
            .state
            .borrow()
            .code_session
            .as_ref()
            .map(|s| s.block_id)
        else {
            return false;
        };
        Self::handle_code_block_key(&self.inner, bid, action)
    }

    #[cfg(test)]
    pub fn discard_active_code_editor_for_test(&self) {
        Self::close_code_editor_inner(&self.inner, false, false);
    }
}
