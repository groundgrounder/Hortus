// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 类 Typora 源码模式状态机、Capture 阶段 `Ctrl+/` 拦截（压制 GTK4 `GtkTextView::select-all`）
//! 及顶栏源码模式按钮与主菜单状态同步。

use crate::window::commands::WindowCommand;
use crate::window::mode_anchor::{
    ModeSwitchAnchor, capture_edit_anchor, capture_reading_anchor, capture_source_mode_anchor,
    launch_edit_anchor_sync, launch_source_mode_anchor_sync, restore_reading_anchor_now_or_settle,
};
use crate::window::reading_layout::ReadingScrollTarget;
use crate::window::shell::WindowInner;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita::prelude::AdwApplicationWindowExt;
use std::rc::Rc;

impl WindowInner {
    /// 注册 `win.toggle-source-mode`（Stateful bool action）并在 `ApplicationWindow` 挂载
    /// Capture 阶段键盘拦截器，优先捕获 `Ctrl+/`（含小键盘 `KP_Divide`）以压制 `GtkTextView::select-all`。
    pub fn register_source_mode_action_and_shortcut(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let action =
            gio::SimpleAction::new_stateful("toggle-source-mode", None, &false.to_variant());
        action.set_enabled(false);
        action.connect_activate(move |_, _| {
            if let Some(win) = weak.upgrade() {
                if win.focus.is_open()
                    || win.tab_overview.is_open()
                    || win.window.visible_dialog().is_some()
                    || win.is_focus_in_non_editor_input()
                {
                    return;
                }
                win.send_command(WindowCommand::ToggleSourceMode);
            }
        });
        self.window.add_action(&action);

        let key = gtk4::EventControllerKey::new();
        key.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak_key = Rc::downgrade(self);
        key.connect_key_pressed(move |_, keyval, _, state| {
            let Some(win) = weak_key.upgrade() else {
                return glib::Propagation::Proceed;
            };
            win.handle_source_mode_shortcut_capture(keyval, state)
        });
        self.window.add_controller(key);
    }

    pub(crate) fn handle_source_mode_shortcut_capture(
        self: &Rc<Self>,
        keyval: gdk::Key,
        state: gdk::ModifierType,
    ) -> glib::Propagation {
        if !is_source_mode_shortcut(keyval, state) {
            return glib::Propagation::Proceed;
        }
        if self.focus.is_open()
            || self.tab_overview.is_open()
            || self.window.visible_dialog().is_some()
        {
            return glib::Propagation::Proceed;
        }
        if self.is_focus_in_non_editor_input() {
            return glib::Propagation::Proceed;
        }
        let Some(path) = self.active_tab_path() else {
            return glib::Propagation::Proceed;
        };
        let (is_md, preedit_active) = {
            let st = self.state.borrow();
            match st.tabs.get(&path) {
                Some(tab) => (
                    tab.is_markdown(),
                    tab.live_preview.is_preedit_active()
                        || tab.edit_state.borrow().preedit_active
                        || tab.live_preview_blocks.is_inline_preedit_active(),
                ),
                None => return glib::Propagation::Proceed,
            }
        };
        if !is_md || preedit_active {
            return glib::Propagation::Proceed;
        }
        self.send_command(WindowCommand::ToggleSourceMode);
        glib::Propagation::Stop
    }

    fn is_focus_in_non_editor_input(&self) -> bool {
        let Some(focus) = gtk4::prelude::GtkWindowExt::focus(&self.window) else {
            return false;
        };
        if focus.is::<gtk4::Editable>() || focus.ancestor(gtk4::Entry::static_type()).is_some() {
            return true;
        }
        if focus.ancestor(gtk4::SearchEntry::static_type()).is_some() {
            return true;
        }
        if focus.type_().name() == "VteTerminal" {
            return true;
        }
        if self.folder.is_none() {
            return false;
        }
        let agent_root: &gtk4::Widget = self.panels().agent_panel.root().upcast_ref();
        if focus == *agent_root || focus.is_ancestor(agent_root) {
            return true;
        }
        for region in crate::core::PanelRegion::ALL {
            let dock_root: &gtk4::Widget =
                self.panels().tool_dock.region_widget(region).upcast_ref();
            if focus == *dock_root || focus.is_ancestor(dock_root) {
                return true;
            }
        }
        false
    }

    /// 切换当前标签页的类 Typora 源码模式（`editing` 与 `source_mode` 正交）：
    /// - 非 Markdown 文件忽略；
    /// - 阅读态渲染视图 ↔ 阅读态只读源码视图（保持 `editing == false`，禁用编辑与光标，不展示底部格式工具栏，保锚零跳动）；
    /// - 编辑态实时预览 → 源码模式：先原子提交并关闭活动代码/表格卡、精确交接光标/选区并归还焦点至 `edit_view`，
    ///   再清全缓冲折叠标签、卸载 overlay slot、作废旧块池并保锚；
    /// - 编辑态源码模式 → 实时预览：先记最新 revision 门槛，重新启用实时预览、恢复 FindBar 命中展开并触发新 revision 块刷新与保锚。
    pub fn toggle_source_mode(self: &Rc<Self>) {
        if self.focus.is_open() || self.tab_overview.is_open() {
            return;
        }
        let Some(path) = self.active_tab_path() else {
            return;
        };
        let (is_editing, was_source_mode) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                return;
            };
            if !tab.is_markdown() {
                return;
            }
            (tab.editing, tab.source_mode)
        };

        if !is_editing {
            if !was_source_mode {
                let (
                    anchor,
                    scroll_gen,
                    live_preview,
                    edit_view,
                    edit_buffer,
                    content_stack,
                    edit_host,
                    vp_w,
                    find,
                ) = {
                    let mut st = self.state.borrow_mut();
                    let Some(tab) = st.tabs.get_mut(&path) else {
                        return;
                    };
                    let anchor = tab
                        .reading
                        .as_ref()
                        .map(capture_reading_anchor)
                        .unwrap_or(ModeSwitchAnchor::TOP);
                    tab.source_mode = true;
                    tab.mode_anchor.cancel();
                    tab.edit_scroll_gen = tab.edit_scroll_gen.wrapping_add(1);
                    let mut edit = tab.edit_state.borrow_mut();
                    if let Some(src) = edit.blocks_refresh_source.take() {
                        src.remove();
                    }
                    edit.blocks_refresh_gen = edit.blocks_refresh_gen.wrapping_add(1);
                    drop(edit);
                    (
                        anchor,
                        tab.edit_scroll_gen,
                        tab.live_preview.clone(),
                        tab.edit_view.clone(),
                        tab.edit_buffer.clone(),
                        tab.content_stack.clone(),
                        tab.edit_host.clone(),
                        tab.reading_viewport.width(),
                        tab.find.clone(),
                    )
                };
                live_preview.reset_preedit();
                live_preview.set_enabled(false);
                edit_view.set_editable(false);
                edit_view.set_cursor_visible(false);
                let sync_w = if edit_host.width() > 0 {
                    edit_host.width()
                } else if vp_w > 0 {
                    vp_w
                } else {
                    self.reading_viewport_width_hint(Some(&path))
                };
                edit_host.sync_margins_for_width(sync_w);
                content_stack.set_visible_child_name("edit");
                if find.is_open() || find.has_targets() {
                    find.bind(&edit_view, &edit_buffer, false);
                    find.recompute_if_open();
                }
                self.sync_source_mode_ui();
                self.sync_format_toolbar_for_tab(&path, true);
                launch_edit_anchor_sync(self, &path, anchor, scroll_gen, true, 14);
                self.sync_active_outline_highlight();
            } else {
                let (
                    anchor,
                    needs_reading_refresh,
                    edit_rev,
                    locked,
                    live_preview,
                    blocks_ctrl,
                    edit_view,
                    content_stack,
                    find,
                    reading,
                ) = {
                    let mut st = self.state.borrow_mut();
                    let Some(tab) = st.tabs.get_mut(&path) else {
                        return;
                    };
                    tab.mode_anchor.cancel();
                    let edit = tab.edit_state.borrow();
                    let anchor = capture_edit_anchor(
                        &tab.edit_view,
                        &tab.edit_buffer,
                        &tab.edit_scrolled,
                        &tab.live_preview_blocks,
                        &edit.text,
                    );
                    let edit_text = edit.text.clone();
                    let edit_rev = edit.revision;
                    let locked = edit.is_edit_locked();
                    drop(edit);
                    tab.text = edit_text;
                    tab.source_mode = false;
                    tab.edit_scroll_gen = tab.edit_scroll_gen.wrapping_add(1);
                    let needs_refresh = edit_rev != tab.reading_revision || !tab.reading_loaded;
                    (
                        anchor,
                        needs_refresh,
                        edit_rev,
                        locked,
                        tab.live_preview.clone(),
                        tab.live_preview_blocks.clone(),
                        tab.edit_view.clone(),
                        tab.content_stack.clone(),
                        tab.find.clone(),
                        tab.reading.clone(),
                    )
                };
                blocks_ctrl.require_revision_at_least(edit_rev);
                live_preview.set_enabled(true);
                edit_view.set_editable(!locked);
                edit_view.set_cursor_visible(true);
                crate::editor::live_preview_blocks_sync::refresh_edit_blocks_now(self, &path);
                content_stack.set_visible_child_name("reading");
                if find.is_open() || find.has_targets() {
                    if !needs_reading_refresh && let Some(ref surface) = reading {
                        find.bind_reading(surface);
                        find.recompute_if_open();
                    } else {
                        find.unbind_and_clear();
                    }
                }
                self.sync_source_mode_ui();
                self.sync_format_toolbar_for_tab(&path, true);
                if needs_reading_refresh {
                    self.refresh_reading_tab(&path, Some(ReadingScrollTarget::Anchor(anchor)));
                } else {
                    self.check_active_tab_width_alignment();
                    if let Some(surface) = reading {
                        surface.content_box.queue_resize();
                        restore_reading_anchor_now_or_settle(self, &path, &surface, anchor);
                    }
                }
                self.sync_active_outline_highlight();
            }
            return;
        }

        let (
            next_source_mode,
            live_preview,
            blocks_ctrl,
            edit_view,
            edit_buffer,
            edit_scrolled,
            find_bar,
            edit_state,
        ) = {
            let st = self.state.borrow();
            let Some(tab) = st.tabs.get(&path) else {
                return;
            };
            (
                !tab.source_mode,
                tab.live_preview.clone(),
                tab.live_preview_blocks.clone(),
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.edit_scrolled.clone(),
                tab.find.clone(),
                tab.edit_state.clone(),
            )
        };

        live_preview.reset_preedit();

        if next_source_mode {
            // 1. 先原子提交并关闭活动内层代码/表格编辑器，记录待落位的精准外层光标/选区
            let inline_y = blocks_ctrl.active_inline_caret_y(&edit_scrolled);
            let (mut anchor_char_off, mut anchor) = capture_source_mode_anchor(
                &edit_view,
                &edit_buffer,
                &edit_scrolled,
                &edit_state.borrow().text,
            );
            let handoff_sel = blocks_ctrl.commit_and_close_inline_editors_with_cursor_handoff();
            if let (Some(y), Some((insert, _))) = (inline_y, handoff_sel) {
                anchor_char_off = insert;
                anchor = ModeSwitchAnchor {
                    source_utf16: edit_state
                        .borrow()
                        .text
                        .chars()
                        .take(insert)
                        .map(char::len_utf16)
                        .sum::<usize>() as u64,
                    viewport_offset_y: y,
                };
            }

            // 2. 更新标签页状态，取消 380ms 块准备定时器并递增世代
            let scroll_gen = {
                let mut st = self.state.borrow_mut();
                let Some(tab) = st.tabs.get_mut(&path) else {
                    return;
                };
                tab.source_mode = true;
                tab.mode_anchor.cancel();
                tab.edit_scroll_gen = tab.edit_scroll_gen.wrapping_add(1);
                let mut edit = tab.edit_state.borrow_mut();
                if let Some(src) = edit.blocks_refresh_source.take() {
                    src.remove();
                }
                edit.blocks_refresh_gen = edit.blocks_refresh_gen.wrapping_add(1);
                tab.edit_scroll_gen
            };

            // 3. 先将外层 edit_buffer 接管 PRIMARY 选区（防止停用 live_preview 卸载内层卡片时
            // gtk_text_view_unmap 发送异步 XSetSelectionOwner(PRIMARY, None) 回流清空外层选区），
            // 再停用实时预览（清扫全部 live_hidden 折叠标签与 slot）并落位最终精确光标/选区。
            if let Some((outer_ins, outer_bound)) = handoff_sel
                && outer_ins != outer_bound
            {
                let total_chars = edit_buffer.char_count().max(0) as usize;
                let ins_it = edit_buffer.iter_at_offset(outer_ins.min(total_chars) as i32);
                let bound_it = edit_buffer.iter_at_offset(outer_bound.min(total_chars) as i32);
                edit_buffer.select_range(&ins_it, &bound_it);
            }
            live_preview.set_enabled(false);
            if let Some((outer_ins, outer_bound)) = handoff_sel {
                let total_chars = edit_buffer.char_count().max(0) as usize;
                let ins_it = edit_buffer.iter_at_offset(outer_ins.min(total_chars) as i32);
                let bound_it = edit_buffer.iter_at_offset(outer_bound.min(total_chars) as i32);
                edit_buffer.select_range(&ins_it, &bound_it);
            }
            edit_view.grab_focus();

            launch_source_mode_anchor_sync(self, &path, anchor_char_off, anchor, scroll_gen, 10);
        } else {
            let current_rev = edit_state.borrow().revision;
            let (anchor_char_off, anchor) = capture_source_mode_anchor(
                &edit_view,
                &edit_buffer,
                &edit_scrolled,
                &edit_state.borrow().text,
            );

            let scroll_gen = {
                let mut st = self.state.borrow_mut();
                let Some(tab) = st.tabs.get_mut(&path) else {
                    return;
                };
                tab.source_mode = false;
                tab.mode_anchor.cancel();
                tab.edit_scroll_gen = tab.edit_scroll_gen.wrapping_add(1);
                tab.edit_scroll_gen
            };

            // B-L19-7：设定最新 revision 门槛，绝不拿陈旧块池折叠错误源码
            blocks_ctrl.require_revision_at_least(current_rev);
            live_preview.set_enabled(true);

            // P-04：若 FindBar 处于打开且有当前命中，立即同步恢复 find_exposed 展开范围
            if find_bar.is_open() {
                find_bar.sync_reveal_current_match();
            }

            // 立即在后台按最新 revision 准备块级预览
            crate::editor::live_preview_blocks_sync::refresh_edit_blocks_now(self, &path);
            edit_view.grab_focus();
            launch_source_mode_anchor_sync(self, &path, anchor_char_off, anchor, scroll_gen, 14);
        }

        self.sync_source_mode_ui();
        self.sync_format_toolbar_for_tab(&path, true);
        self.sync_active_outline_highlight();
    }

    /// 同步顶栏源码模式开关按钮、编辑/阅读按钮动态提示与主菜单 `win.toggle-source-mode` 勾选/可用态。
    pub fn sync_source_mode_ui(&self) {
        let active_info = self.active_tab_path().and_then(|path| {
            let st = self.state.borrow();
            st.tabs
                .get(&path)
                .map(|tab| (tab.editing, tab.source_mode, tab.is_markdown()))
        });

        let (toggle_visible, action_enabled, action_checked, is_editing) = match active_info {
            None => (false, false, false, false),
            Some((editing, source_mode, is_md)) => (is_md, is_md, source_mode && is_md, editing),
        };

        self.source_mode_toggle.set_visible(toggle_visible);
        self.mode_toggle_btn
            .set_tooltip_text(Some(crate::i18n::tr(if is_editing {
                crate::i18n::Key::TooltipSwitchToReading
            } else {
                crate::i18n::Key::TooltipSwitchToEditing
            })));
        if let Some(action) = self
            .window
            .lookup_action("toggle-source-mode")
            .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
        {
            action.set_enabled(action_enabled);
            action.set_state(&action_checked.to_variant());
        }
    }
}

pub(crate) fn is_source_mode_shortcut(keyval: gdk::Key, state: gdk::ModifierType) -> bool {
    let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
    let other_mods = state.intersects(
        gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SUPER_MASK
            | gdk::ModifierType::META_MASK,
    );
    ctrl && !other_mods && matches!(keyval, gdk::Key::slash | gdk::Key::KP_Divide)
}
