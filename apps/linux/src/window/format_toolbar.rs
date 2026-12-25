// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态底部格式工具栏窗口集成：每标签防抖后台上下文刷新、外层与表格格内格式变换、
//! 焦点归还以及无冲突 `Ctrl+B` / `Ctrl+I` 快捷键。

use crate::editor::format_toolbar::{
    FormatToolbarPolicy, FormatToolbarState, apply_format_to_buffer, buffer_selection_chars,
    compute_format_context_for_chars,
};
use crate::window::shell::WindowInner;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{DocumentSession, MarkdownFormatAction, MarkdownFormatContext};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const FORMAT_CONTEXT_DEBOUNCE_MS: u64 = 40;

/// 每标签独立的格式上下文后台查询代际、防抖定时器与上次已应用状态快照。
#[derive(Default)]
pub struct FormatToolbarSync {
    pub generation: u64,
    pub timer_source: Option<glib::SourceId>,
    pub last_applied_state: Option<FormatToolbarState>,
    #[cfg(test)]
    pub bg_query_count: u64,
    #[cfg(test)]
    pub last_capture_selection_chars: usize,
    #[cfg(test)]
    pub last_bg_text_chars: usize,
    #[cfg(test)]
    pub last_bg_used_session_snapshot: bool,
}

impl FormatToolbarSync {
    pub fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(id) = self.timer_source.take() {
            id.remove();
        }
    }
}

impl Drop for FormatToolbarSync {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// 识别纯 `CONTROL_MASK` 的 `Ctrl+B`（粗体）与 `Ctrl+I`（斜体），排除 Shift/Alt/Super/Meta 组合。
pub fn is_format_shortcut(
    keyval: gdk::Key,
    state: gdk::ModifierType,
) -> Option<MarkdownFormatAction> {
    let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
    let other_mods = state.intersects(
        gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SUPER_MASK
            | gdk::ModifierType::META_MASK,
    );
    if !ctrl || other_mods {
        return None;
    }
    match keyval {
        gdk::Key::b | gdk::Key::B => Some(MarkdownFormatAction::Bold),
        gdk::Key::i | gdk::Key::I => Some(MarkdownFormatAction::Italic),
        _ => None,
    }
}

struct QuerySnapshot {
    is_table_cell: bool,
    table_coords: Option<(usize, usize)>,
    cell_text: Option<String>,
    sel: (usize, usize),
    sel_utf16: (u64, u64),
    revision: u64,
    outer_edit_seq: Option<u64>,
}

impl WindowInner {
    /// 监听 Mermaid 专注浮层显隐，自动联动底部格式工具栏显隐策略。
    pub fn bind_format_toolbar_focus_sync(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.focus.root().connect_visible_notify(move |_| {
            if let Some(win) = weak.upgrade()
                && !win.state.borrow().disposing
            {
                win.sync_all_format_toolbars(true);
            }
        });
    }

    /// 统一更新文件操作忙锁并即时同步全部标签页底部格式工具栏锁定态。
    pub fn set_files_busy(self: &Rc<Self>, busy: bool) {
        self.state.borrow_mut().files_busy = busy;
        self.sync_all_format_toolbars(true);
    }

    /// 为指定标签页绑定工具栏点击、菜单关闭焦点归还、光标/选区/可编辑监听、`Ctrl+B`/`Ctrl+I` 与内层块回调。
    pub fn bind_format_toolbar_for_tab(self: &Rc<Self>, rel: &str) {
        let Some((shared_path, edit_view, edit_buffer, toolbar, blocks)) = ({
            let st = self.state.borrow();
            st.tabs.get(rel).map(|tab| {
                (
                    Rc::clone(&tab.shared_path),
                    tab.edit_view.clone(),
                    tab.edit_buffer.clone(),
                    tab.format_toolbar.clone(),
                    tab.live_preview_blocks.clone(),
                )
            })
        }) else {
            return;
        };

        {
            let weak = Rc::downgrade(self);
            let path_ref = Rc::clone(&shared_path);
            toolbar.set_on_action(Some(Rc::new(move |action| {
                if let Some(win) = weak.upgrade() {
                    let path_now = path_ref.borrow().clone();
                    let _ = win.apply_format_action_for_tab(&path_now, action);
                }
            })));
        }
        {
            let weak = Rc::downgrade(self);
            let path_ref = Rc::clone(&shared_path);
            toolbar.set_on_popover_closed(Some(Rc::new(move || {
                if let Some(win) = weak.upgrade() {
                    let path_now = path_ref.borrow().clone();
                    win.restore_editor_focus_for_tab(&path_now);
                }
            })));
        }

        let weak = Rc::downgrade(self);
        let inline_path = Rc::clone(&shared_path);
        blocks.set_split_focus_guard(Rc::new(move |widget| {
            weak.upgrade()
                .is_some_and(|win| win.focus_entered_other_pane(&inline_path.borrow(), widget))
        }));
        blocks.set_format_toolbar_guards(
            Some(toolbar.weak_contains_widget_callback()),
            Some(toolbar.weak_popover_active_callback()),
        );
        {
            let weak = Rc::downgrade(self);
            let path_ref = Rc::clone(&shared_path);
            blocks.set_format_context_changed_callback(Some(Rc::new(move |immediate| {
                if let Some(win) = weak.upgrade() {
                    let path_now = path_ref.borrow().clone();
                    win.sync_format_toolbar_for_tab(&path_now, immediate);
                }
            })));
        }
        {
            let weak = Rc::downgrade(self);
            let path_ref = Rc::clone(&shared_path);
            blocks.set_format_shortcut_callback(Some(Rc::new(move |action| {
                weak.upgrade().is_some_and(|win| {
                    let path_now = path_ref.borrow().clone();
                    win.apply_format_action_for_tab(&path_now, action)
                })
            })));
        }

        // 外层 edit_buffer 选区/光标变化 -> 合并防抖刷新工具栏上下文
        {
            let weak = Rc::downgrade(self);
            let path_ref = Rc::clone(&shared_path);
            edit_buffer.connect_mark_set(move |_, _, mark| {
                if !matches!(mark.name().as_deref(), Some("insert" | "selection_bound")) {
                    return;
                }
                if let Some(win) = weak.upgrade()
                    && win.state.try_borrow().is_ok_and(|st| !st.disposing)
                {
                    let path_now = path_ref.borrow().clone();
                    win.sync_format_toolbar_for_tab(&path_now, false);
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            let path_ref = Rc::clone(&shared_path);
            edit_buffer.connect_cursor_position_notify(move |_| {
                if let Some(win) = weak.upgrade()
                    && win.state.try_borrow().is_ok_and(|st| !st.disposing)
                {
                    let path_now = path_ref.borrow().clone();
                    win.sync_format_toolbar_for_tab(&path_now, false);
                }
            });
        }

        // 任何编辑锁/只读/恢复态变化引起 edit_view.set_editable(...) 时立即同步工具栏禁用态
        {
            let weak = Rc::downgrade(self);
            let path_ref = Rc::clone(&shared_path);
            edit_view.connect_editable_notify(move |_| {
                if let Some(win) = weak.upgrade()
                    && win.state.try_borrow().is_ok_and(|st| !st.disposing)
                {
                    let path_now = path_ref.borrow().clone();
                    win.sync_format_toolbar_for_tab(&path_now, true);
                }
            });
        }

        // Capture 阶段仅对获焦可编辑 Markdown 外层编辑器响应 Ctrl+B / Ctrl+I
        {
            let key = gtk4::EventControllerKey::new();
            key.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak = Rc::downgrade(self);
            let weak_view = edit_view.downgrade();
            let path_ref = Rc::clone(&shared_path);
            key.connect_key_pressed(move |_, keyval, _, state| {
                let Some(action) = is_format_shortcut(keyval, state) else {
                    return glib::Propagation::Proceed;
                };
                let (Some(win), Some(view)) = (weak.upgrade(), weak_view.upgrade()) else {
                    return glib::Propagation::Proceed;
                };
                if !view.has_focus() {
                    return glib::Propagation::Proceed;
                }
                let path_now = path_ref.borrow().clone();
                if win.handle_outer_format_shortcut(&path_now, action) {
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            });
            edit_view.add_controller(key);
        }
    }

    pub(crate) fn handle_outer_format_shortcut(
        self: &Rc<Self>,
        path: &str,
        action: MarkdownFormatAction,
    ) -> bool {
        if self.focus.is_open() || self.tab_overview.is_open() {
            return false;
        }
        let eligible = {
            let st = self.state.borrow();
            !st.disposing
                && !st.files_busy
                && st.tabs.get(path).is_some_and(|tab| {
                    let edit = tab.edit_state.borrow();
                    let composing = tab.live_preview.is_preedit_active()
                        || edit.preedit_active
                        || tab.live_preview_blocks.is_inline_preedit_active();
                    tab.source_loaded
                        && tab.session.is_some()
                        && tab.editing
                        && tab.is_markdown()
                        && tab.edit_view.is_editable()
                        && !edit.is_edit_locked()
                        && !composing
                        && !tab.live_preview_blocks.is_code_editing()
                })
        };
        if !eligible {
            return false;
        }
        let _ = self.apply_format_action_for_tab(path, action);
        true
    }

    /// 菜单关闭后归还键盘焦点至活动表格单元格、代码块卡片或外层编辑器。
    pub fn restore_editor_focus_for_tab(&self, path: &str) {
        let info = {
            let st = self.state.borrow();
            if st.disposing || self.focus.is_open() || self.tab_overview.is_open() {
                return;
            }
            st.tabs
                .get(path)
                .filter(|t| t.editing)
                .map(|t| (t.live_preview_blocks.clone(), t.edit_view.clone()))
        };
        if let Some((blocks, edit_view)) = info
            && !blocks.restore_active_inline_focus()
        {
            edit_view.grab_focus();
        }
    }

    /// 同步全部打开标签页的底部格式工具栏显隐与锁定状态。
    pub fn sync_all_format_toolbars(self: &Rc<Self>, immediate: bool) {
        let paths: Vec<String> = {
            let st = self.state.borrow();
            if st.disposing {
                return;
            }
            st.tabs.keys().cloned().collect()
        };
        for path in paths {
            self.sync_format_toolbar_for_tab(&path, immediate);
        }
    }

    /// 按显隐纯函数与当前只读/保护/IME/内层块状态同步指定标签页的底部格式工具栏。
    pub fn sync_format_toolbar_for_tab(self: &Rc<Self>, path: &str, immediate: bool) {
        let focus_open = self.focus.is_open();
        let focused = self.focused_tab_id();
        let snapshot = {
            let st = self.state.borrow();
            if st.disposing {
                return;
            }
            let Some(tab) = st.tabs.get(path) else {
                return;
            };
            let visible = FormatToolbarPolicy::is_visible(
                tab.source_loaded && tab.session.is_some(),
                tab.editing,
                tab.is_markdown(),
                focus_open,
                st.show_format_toolbar && focused == Some(tab.tab_id),
            );
            let edit = tab.edit_state.borrow();
            let is_composing = tab.live_preview.is_preedit_active()
                || edit.preedit_active
                || tab.live_preview_blocks.is_inline_preedit_active();
            let is_read_only_or_locked =
                st.files_busy || edit.is_edit_locked() || !tab.edit_view.is_editable();
            (
                tab.tab_id,
                st.vault_open_gen,
                tab.session.clone(),
                tab.format_toolbar.clone(),
                tab.format_toolbar_sync.clone(),
                visible,
                is_composing,
                is_read_only_or_locked,
                tab.live_preview_blocks.is_code_editing(),
                tab.live_preview_blocks.is_table_editing(),
                tab.edit_view.clone(),
                tab.edit_scrolled.clone(),
                tab.edit_host.clone(),
                tab.live_preview_blocks.clone(),
                Rc::clone(&tab.mode_anchor),
            )
        };
        let (
            tab_id,
            vault_open_gen,
            session,
            toolbar,
            sync_state,
            visible,
            is_composing,
            is_read_only_or_locked,
            is_editing_code_block,
            is_editing_table_cell,
            view,
            scrolled,
            host,
            blocks,
            anchor_guard,
        ) = snapshot;

        let preserve = (toolbar.root().is_visible() != visible
            && view.is_mapped()
            && !anchor_guard.is_active())
        .then(|| {
            crate::window::mode_anchor::capture_source_mode_anchor(
                &view,
                &view.buffer(),
                &scrolled,
                "",
            )
        });
        toolbar.set_visible_policy(visible);
        if let Some((offset, anchor)) = preserve {
            let measure = if offset == view.buffer().cursor_position() as usize {
                crate::window::mode_anchor::EditAnchorMeasure::VisibleCursorTop
            } else {
                crate::window::mode_anchor::EditAnchorMeasure::CursorTop
            };
            anchor_guard.follow(&view, &scrolled, &host, &blocks, offset, anchor, measure);
        }

        if !visible {
            sync_state.borrow_mut().cancel();
            return;
        }

        if is_composing {
            let mut sync = sync_state.borrow_mut();
            sync.cancel();
            let mut next = sync.last_applied_state.clone().unwrap_or_default();
            next.is_composing = true;
            next.is_read_only_or_locked = is_read_only_or_locked;
            next.is_editing_table_cell = is_editing_table_cell;
            next.is_editing_code_block = is_editing_code_block;
            if sync.last_applied_state.as_ref() != Some(&next) {
                sync.last_applied_state = Some(next.clone());
                drop(sync);
                toolbar.apply_state(&next);
            }
            return;
        }

        if is_editing_code_block {
            let mut sync = sync_state.borrow_mut();
            sync.cancel();
            let next = FormatToolbarState {
                context: MarkdownFormatContext {
                    code_block: true,
                    formatting_disabled: true,
                    block_formatting_disabled: true,
                    ..Default::default()
                },
                is_composing: false,
                is_editing_table_cell: false,
                is_editing_code_block: true,
                is_read_only_or_locked,
            };
            if sync.last_applied_state.as_ref() != Some(&next) {
                sync.last_applied_state = Some(next.clone());
                drop(sync);
                toolbar.apply_state(&next);
            }
            return;
        }

        let Some(session) = session else {
            return;
        };

        // 锁定态、组合态退出或进出表格切换先行 0ms 落位，不等待 40ms 后台防抖
        let provisional = {
            let mut sync = sync_state.borrow_mut();
            let prev = sync.last_applied_state.clone().unwrap_or_default();
            let mut next = prev.clone();
            next.is_composing = false;
            next.is_editing_code_block = false;
            next.is_read_only_or_locked = is_read_only_or_locked;
            next.is_editing_table_cell = is_editing_table_cell;
            if is_editing_table_cell {
                next.context.table = true;
                next.context.block_formatting_disabled = true;
                next.context.formatting_disabled = false;
                next.context.frontmatter = false;
                next.context.code_block = false;
                next.context.math_block = false;
            } else if prev.is_editing_code_block || prev.is_editing_table_cell {
                next.context = MarkdownFormatContext::default();
            }
            if sync.last_applied_state.as_ref() != Some(&next) {
                sync.last_applied_state = Some(next.clone());
                Some(next)
            } else {
                None
            }
        };
        if let Some(next) = provisional {
            toolbar.apply_state(&next);
        }

        let generation = {
            let mut sync = sync_state.borrow_mut();
            sync.cancel();
            sync.generation
        };

        if immediate {
            self.dispatch_format_context_query_bg(tab_id, vault_open_gen, session, generation);
        } else {
            let weak = Rc::downgrade(self);
            let sync_timer = Rc::clone(&sync_state);
            let session_timer = Arc::clone(&session);
            let src_id = glib::timeout_add_local_once(
                Duration::from_millis(FORMAT_CONTEXT_DEBOUNCE_MS),
                move || {
                    sync_timer.borrow_mut().timer_source = None;
                    let Some(win) = weak.upgrade() else { return };
                    if sync_timer.borrow().generation != generation {
                        return;
                    }
                    win.dispatch_format_context_query_bg(
                        tab_id,
                        vault_open_gen,
                        session_timer,
                        generation,
                    );
                },
            );
            sync_state.borrow_mut().timer_source = Some(src_id);
        }
    }

    fn capture_query_snapshot(
        &self,
        tab_id: u64,
        vault_open_gen: u64,
        session: &Arc<DocumentSession>,
        generation: u64,
    ) -> Option<QuerySnapshot> {
        let focus_open = self.focus.is_open();
        let st = self.state.borrow();
        let tab = st.tab_by_identity(tab_id, vault_open_gen, Some(session))?;
        if tab.format_toolbar_sync.borrow().generation != generation {
            return None;
        }
        if !FormatToolbarPolicy::is_visible(
            tab.source_loaded && tab.session.is_some(),
            tab.editing,
            tab.is_markdown(),
            focus_open,
            st.show_format_toolbar,
        ) {
            return None;
        }
        let mut edit = tab.edit_state.borrow_mut();
        let composing = tab.live_preview.is_preedit_active()
            || edit.preedit_active
            || tab.live_preview_blocks.is_inline_preedit_active();
        if composing || tab.live_preview_blocks.is_code_editing() {
            return None;
        }
        let (revision, edit_seq) = (edit.revision, edit.edit_seq);

        #[cfg(test)]
        {
            let mut sync = tab.format_toolbar_sync.borrow_mut();
            sync.bg_query_count += 1;
            sync.last_capture_selection_chars = 0;
        }

        if tab.live_preview_blocks.is_table_editing() {
            drop(edit);
            let (row, col, text, sel_s, sel_e) =
                tab.live_preview_blocks.active_table_cell_snapshot()?;
            Some(QuerySnapshot {
                is_table_cell: true,
                table_coords: Some((row, col)),
                cell_text: Some(text),
                sel: (sel_s, sel_e),
                sel_utf16: (0, 0),
                revision,
                outer_edit_seq: None,
            })
        } else {
            let sel = buffer_selection_chars(&tab.edit_buffer);
            let (u16_s, u16_e) = if sel.0 == sel.1 {
                let u = edit.char_to_utf16(sel.0) as u64;
                (u, u)
            } else {
                (
                    edit.char_to_utf16(sel.0) as u64,
                    edit.char_to_utf16(sel.1) as u64,
                )
            };
            drop(edit);
            #[cfg(test)]
            {
                tab.format_toolbar_sync
                    .borrow_mut()
                    .last_capture_selection_chars = sel.1.saturating_sub(sel.0);
            }
            Some(QuerySnapshot {
                is_table_cell: false,
                table_coords: None,
                cell_text: None,
                sel,
                sel_utf16: (u16_s, u16_e),
                revision,
                outer_edit_seq: Some(edit_seq),
            })
        }
    }

    fn dispatch_format_context_query_bg(
        self: &Rc<Self>,
        tab_id: u64,
        vault_open_gen: u64,
        session: Arc<DocumentSession>,
        generation: u64,
    ) {
        let Some(snap) = self.capture_query_snapshot(tab_id, vault_open_gen, &session, generation)
        else {
            return;
        };
        let expected_len = snap.cell_text.as_ref().map(String::len);
        let expected_rev = snap.revision;
        let expected_seq = snap.outer_edit_seq;
        let expected_coords = snap.table_coords;
        let expected_sel = snap.sel;
        let expected_sel_utf16 = snap.sel_utf16;
        let is_table_cell = snap.is_table_cell;
        let text_bg = snap.cell_text;

        let weak = Rc::downgrade(self);
        let session_id = Arc::clone(&session);
        #[cfg(test)]
        let bg_probe_chars = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        #[cfg(test)]
        let bg_probe_session = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        #[cfg(test)]
        let bg_probe_chars_handle = std::sync::Arc::clone(&bg_probe_chars);
        #[cfg(test)]
        let bg_probe_session_handle = std::sync::Arc::clone(&bg_probe_session);
        glib::MainContext::default().spawn_local(async move {
            let ctx_res = gio::spawn_blocking(move || match text_bg {
                Some(text) => {
                    #[cfg(test)]
                    {
                        bg_probe_chars_handle
                            .store(text.chars().count(), std::sync::atomic::Ordering::Relaxed);
                        bg_probe_session_handle.store(false, std::sync::atomic::Ordering::Relaxed);
                    }
                    Some(compute_format_context_for_chars(
                        text,
                        expected_sel.0,
                        expected_sel.1,
                        is_table_cell,
                    ))
                }
                None => {
                    let ctx = session
                        .format_context(expected_sel_utf16.0, expected_sel_utf16.1)
                        .ok()?;
                    #[cfg(test)]
                    {
                        bg_probe_chars_handle.store(0, std::sync::atomic::Ordering::Relaxed);
                        bg_probe_session_handle.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    Some(ctx)
                }
            })
            .await;

            let (Some(win), Ok(Some(ctx))) = (weak.upgrade(), ctx_res) else {
                return;
            };
            let focus_open_now = win.focus.is_open();
            let to_apply = {
                let st = win.state.borrow();
                let Some(tab) = st.tab_by_identity(tab_id, vault_open_gen, Some(&session_id))
                else {
                    return;
                };
                if tab.format_toolbar_sync.borrow().generation != generation
                    || !FormatToolbarPolicy::is_visible(
                        tab.source_loaded && tab.session.is_some(),
                        tab.editing,
                        tab.is_markdown(),
                        focus_open_now,
                        st.show_format_toolbar,
                    )
                {
                    return;
                }
                let edit = tab.edit_state.borrow();
                let composing = tab.live_preview.is_preedit_active()
                    || edit.preedit_active
                    || tab.live_preview_blocks.is_inline_preedit_active();
                if composing
                    || tab.live_preview_blocks.is_code_editing()
                    || edit.revision != expected_rev
                {
                    return;
                }
                let cur_locked =
                    st.files_busy || edit.is_edit_locked() || !tab.edit_view.is_editable();
                let cur_edit_seq = edit.edit_seq;
                drop(edit);

                if is_table_cell {
                    let Some((cr, cc, ctext, cs, ce)) =
                        tab.live_preview_blocks.active_table_cell_snapshot()
                    else {
                        return;
                    };
                    if !tab.live_preview_blocks.is_table_editing()
                        || Some((cr, cc)) != expected_coords
                        || (cs, ce) != expected_sel
                        || Some(ctext.len()) != expected_len
                    {
                        return;
                    }
                } else if tab.live_preview_blocks.is_table_editing()
                    || Some(cur_edit_seq) != expected_seq
                    || buffer_selection_chars(&tab.edit_buffer) != expected_sel
                {
                    return;
                }

                let next = FormatToolbarState {
                    context: ctx,
                    is_composing: false,
                    is_editing_table_cell: is_table_cell,
                    is_editing_code_block: false,
                    is_read_only_or_locked: cur_locked,
                };
                let mut sync = tab.format_toolbar_sync.borrow_mut();
                #[cfg(test)]
                {
                    sync.last_bg_text_chars =
                        bg_probe_chars.load(std::sync::atomic::Ordering::Relaxed);
                    sync.last_bg_used_session_snapshot =
                        bg_probe_session.load(std::sync::atomic::Ordering::Relaxed);
                }
                if sync.last_applied_state.as_ref() == Some(&next) {
                    None
                } else {
                    sync.last_applied_state = Some(next.clone());
                    Some((tab.format_toolbar.clone(), next))
                }
            };
            if let Some((toolbar, next)) = to_apply {
                toolbar.apply_state(&next);
            }
        });
    }

    /// 对指定标签页执行共享 `CORE-02` Markdown 格式变换（外层单步原生 Undo，表格格内原位单步撤销）。
    pub fn apply_format_action_for_tab(
        self: &Rc<Self>,
        path: &str,
        action: MarkdownFormatAction,
    ) -> bool {
        if self.focus.is_open() || self.tab_overview.is_open() {
            return false;
        }
        let info = {
            let st = self.state.borrow();
            if st.disposing || st.files_busy {
                return false;
            }
            st.tabs.get(path).map(|tab| {
                let edit = tab.edit_state.borrow();
                let composing = tab.live_preview.is_preedit_active()
                    || edit.preedit_active
                    || tab.live_preview_blocks.is_inline_preedit_active();
                let allowed = tab.source_loaded
                    && tab.session.is_some()
                    && tab.editing
                    && tab.is_markdown()
                    && tab.edit_view.is_editable()
                    && !edit.is_edit_locked()
                    && !composing;
                (
                    allowed,
                    tab.edit_view.clone(),
                    tab.edit_buffer.clone(),
                    tab.live_preview.is_enabled(),
                    tab.live_preview_blocks.clone(),
                )
            })
        };
        let Some((allowed, edit_view, edit_buffer, live_enabled, blocks)) = info else {
            return false;
        };
        if !allowed || blocks.is_code_editing() {
            return false;
        }

        if blocks.is_table_editing() {
            if !FormatToolbarState::is_inline_action(action) {
                return false;
            }
            let changed = blocks.apply_inline_format_to_active_table_cell(action);
            self.sync_format_toolbar_for_tab(path, true);
            return changed;
        }

        let expand_hook = |start_line: usize, end_line: usize| {
            if live_enabled {
                blocks.expand_folded_blocks_in_line_range(start_line, end_line);
            }
        };
        let changed = apply_format_to_buffer(&edit_buffer, action, Some(&expand_hook));
        if changed {
            edit_view.scroll_mark_onscreen(&edit_buffer.get_insert());
        }
        edit_view.grab_focus();
        self.sync_format_toolbar_for_tab(path, true);
        changed
    }
}
