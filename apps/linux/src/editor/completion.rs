// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态 `[[` 双链自动补全：仅读取当前光标行切片触发，Weak 解环（C-05 修复）。

use crate::core::Utf16Mapper;
use crate::knowledge::widgets::entry_row;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{LinkCompletionInfo, VaultHandle};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
struct CompletionState {
    handle: Option<Arc<VaultHandle>>,
    generation: u64,
    link_start: Option<usize>,
    items_generation: Option<u64>,
    query: String,
    expected_cursor_char: Option<usize>,
    is_embed: bool,
    items: Vec<LinkCompletionInfo>,
    selected: usize,
    accepted: u32,
    debounce_source: Option<glib::SourceId>,
}

#[derive(Default)]
struct CompletionHandlers {
    buffer_handlers: Vec<(glib::WeakRef<gtk4::TextBuffer>, glib::SignalHandlerId)>,
    view_handlers: Vec<(glib::WeakRef<gtk4::TextView>, glib::SignalHandlerId)>,
    scroll_handler: Option<(gtk4::Adjustment, glib::SignalHandlerId)>,
    focus_ctrl: Option<(glib::WeakRef<gtk4::TextView>, gtk4::EventControllerFocus)>,
    key_ctrl: Option<(glib::WeakRef<gtk4::TextView>, gtk4::EventControllerKey)>,
}

impl CompletionHandlers {
    fn disconnect_all(&mut self) {
        for (weak, id) in self.buffer_handlers.drain(..) {
            if let Some(buf) = weak.upgrade() {
                buf.disconnect(id);
            }
        }
        for (weak, id) in self.view_handlers.drain(..) {
            if let Some(view) = weak.upgrade() {
                view.disconnect(id);
            }
        }
        if let Some((adj, id)) = self.scroll_handler.take() {
            adj.disconnect(id);
        }
        if let Some((weak, ctrl)) = self.focus_ctrl.take()
            && let Some(view) = weak.upgrade()
        {
            view.remove_controller(&ctrl);
        }
        if let Some((weak, ctrl)) = self.key_ctrl.take()
            && let Some(view) = weak.upgrade()
        {
            view.remove_controller(&ctrl);
        }
    }
}

#[cfg(feature = "automation")]
#[derive(Clone, Debug, Default)]
pub struct CompletionStats {
    pub queries: u32,
    pub accepted: u32,
}

struct CompletionInner {
    panel: gtk4::Box,
    list: gtk4::ListBox,
    state: RefCell<CompletionState>,
    handlers: RefCell<CompletionHandlers>,
    view: glib::WeakRef<gtk4::TextView>,
    overlay: glib::WeakRef<gtk4::Overlay>,
    enabled: Cell<bool>,
    preedit_active: Cell<bool>,
    queries: Cell<u32>,
    tracking_popup: Cell<bool>,
}

impl Drop for CompletionInner {
    fn drop(&mut self) {
        self.handlers.borrow_mut().disconnect_all();
        if let Some(overlay) = self.overlay.upgrade()
            && self.panel.parent().is_some()
        {
            overlay.remove_overlay(&self.panel);
        }
        if let Some(src) = self.state.borrow_mut().debounce_source.take() {
            src.remove();
        }
    }
}

#[derive(Clone)]
pub struct LinkCompletion {
    inner: Rc<CompletionInner>,
}

impl Default for LinkCompletion {
    fn default() -> Self {
        Self::new()
    }
}

impl LinkCompletion {
    pub fn new() -> Self {
        let panel = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        panel.add_css_class("hortus-completion-popover");
        panel.add_css_class("hortus-completion-panel");
        panel.set_halign(gtk4::Align::Fill);
        panel.set_valign(gtk4::Align::Start);
        panel.set_can_focus(false);
        panel.set_focusable(false);
        panel.set_visible(false);
        let list = gtk4::ListBox::new();
        list.set_selection_mode(gtk4::SelectionMode::Single);
        list.set_activate_on_single_click(true);
        list.set_focusable(false);
        panel.append(&list);

        let inner = Rc::new(CompletionInner {
            panel,
            list,
            state: RefCell::new(CompletionState::default()),
            handlers: RefCell::new(CompletionHandlers::default()),
            view: glib::WeakRef::new(),
            overlay: glib::WeakRef::new(),
            enabled: Cell::new(true),
            preedit_active: Cell::new(false),
            queries: Cell::new(0),
            tracking_popup: Cell::new(false),
        });
        {
            let weak = Rc::downgrade(&inner);
            inner.list.connect_row_activated(move |_, row| {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let idx = row.index();
                if idx < 0 {
                    return;
                }
                let idx = idx as usize;
                let valid = {
                    let mut st = inner.state.borrow_mut();
                    if idx < st.items.len() {
                        st.selected = idx;
                        true
                    } else {
                        false
                    }
                };
                if valid {
                    Self::accept_impl(&inner);
                }
            });
        }
        Self { inner }
    }

    pub fn set_handle(&self, handle: Arc<VaultHandle>) {
        self.inner.state.borrow_mut().handle = Some(handle);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.inner.enabled.set(enabled);
        if !enabled {
            Self::hide_inner(&self.inner);
        }
    }

    pub fn hide(&self) {
        Self::hide_inner(&self.inner);
    }

    pub fn is_popup_visible(&self) -> bool {
        self.inner.panel.is_visible()
    }

    pub fn set_preedit_active(&self, active: bool) {
        self.inner.preedit_active.set(active);
        if active {
            let needs_hide = self.inner.panel.is_visible()
                || self.inner.state.borrow().debounce_source.is_some();
            if needs_hide {
                let weak = Rc::downgrade(&self.inner);
                glib::idle_add_local_once(move || {
                    if let Some(inner) = weak.upgrade()
                        && inner.preedit_active.get()
                    {
                        Self::hide_inner(&inner);
                    }
                });
            }
        }
    }

    #[cfg(test)]
    pub fn is_preedit_active(&self) -> bool {
        self.inner.preedit_active.get()
    }

    #[cfg(test)]
    pub fn popover_layout_for_test(&self) -> Option<(i32, i32, i32)> {
        let overlay = self.inner.overlay.upgrade()?;
        Some((
            self.inner.panel.margin_start(),
            self.inner.panel.width(),
            overlay.width(),
        ))
    }

    #[cfg(test)]
    pub fn popover_horizontal_bounds_for_test(&self) -> Option<(f64, f64, i32)> {
        let overlay = self.inner.overlay.upgrade()?;
        let origin = self
            .inner
            .panel
            .compute_point(&overlay, &gtk4::graphene::Point::new(0.0, 0.0))?;
        Some((
            f64::from(origin.x()),
            f64::from(self.inner.panel.width()),
            overlay.width(),
        ))
    }

    pub fn teardown(&self) {
        self.inner.preedit_active.set(false);
        Self::hide_inner(&self.inner);
        self.inner.handlers.borrow_mut().disconnect_all();
        if let Some(overlay) = self.inner.overlay.upgrade()
            && self.inner.panel.parent().is_some()
        {
            overlay.remove_overlay(&self.inner.panel);
        }
        self.inner.view.set(None);
        self.inner.overlay.set(None);
        if let Some(src) = self.inner.state.borrow_mut().debounce_source.take() {
            src.remove();
        }
    }

    #[cfg(feature = "automation")]
    pub fn stats(&self) -> CompletionStats {
        let st = self.inner.state.borrow();
        CompletionStats {
            queries: self.inner.queries.get(),
            accepted: st.accepted,
        }
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn accept_selected(&self) {
        Self::accept_impl(&self.inner);
    }

    #[cfg(feature = "automation")]
    pub fn is_visible(&self) -> bool {
        self.inner.panel.is_visible()
    }

    #[cfg(feature = "automation")]
    pub fn popover_focusable(&self) -> bool {
        self.inner.panel.can_focus()
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn item_count(&self) -> usize {
        self.inner.state.borrow().items.len()
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn first_insert_target(&self) -> Option<String> {
        self.inner
            .state
            .borrow()
            .items
            .first()
            .map(|item| item.insert_target.clone())
    }

    /// 绑定编辑视图：仅捕获 `Weak<CompletionInner>`，避免关闭标签页后循环泄漏。
    pub fn bind(&self, view: &gtk4::TextView, buffer: &gtk4::TextBuffer, overlay: &gtk4::Overlay) {
        self.inner.handlers.borrow_mut().disconnect_all();
        if let Some(prev_ov) = self.inner.overlay.upgrade()
            && self.inner.panel.parent().is_some()
        {
            prev_ov.remove_overlay(&self.inner.panel);
        }
        self.inner.view.set(Some(view));
        self.inner.overlay.set(Some(overlay));
        overlay.add_overlay(&self.inner.panel);

        let mut handlers = self.inner.handlers.borrow_mut();

        if let Some(adj) = view.vadjustment() {
            let weak = Rc::downgrade(&self.inner);
            let id = adj.connect_value_changed(move |_| {
                if let Some(inner) = weak.upgrade()
                    && inner.panel.is_visible()
                    && let Some(view) = inner.view.upgrade()
                {
                    let buffer = view.buffer();
                    let glyph = view.iter_location(&buffer.iter_at_mark(&buffer.get_insert()));
                    let viewport = view.visible_rect();
                    if viewport.height() > 0
                        && (glyph.y() + glyph.height() <= viewport.y()
                            || glyph.y() >= viewport.y() + viewport.height())
                    {
                        Self::hide_inner(&inner);
                    }
                }
            });
            handlers.scroll_handler = Some((adj, id));
        }

        {
            let weak = Rc::downgrade(&self.inner);
            let id = buffer.connect_changed(move |buf| {
                if let Some(inner) = weak.upgrade() {
                    Self::refresh_for_cursor(&inner, buf);
                }
            });
            handlers.buffer_handlers.push((buffer.downgrade(), id));
        }

        {
            let weak = Rc::downgrade(&self.inner);
            let id = buffer.connect_cursor_position_notify(move |buf| {
                if let Some(inner) = weak.upgrade() {
                    Self::validate_or_hide_on_cursor_move(&inner, buf);
                }
            });
            handlers.buffer_handlers.push((buffer.downgrade(), id));
        }

        {
            let weak = Rc::downgrade(&self.inner);
            let id = view.connect_preedit_changed(move |_, preedit| {
                if let Some(inner) = weak.upgrade() {
                    let active = !preedit.is_empty();
                    inner.preedit_active.set(active);
                    if active
                        && (inner.panel.is_visible()
                            || inner.state.borrow().debounce_source.is_some())
                    {
                        let weak_hide = Rc::downgrade(&inner);
                        glib::idle_add_local_once(move || {
                            if let Some(inner) = weak_hide.upgrade()
                                && inner.preedit_active.get()
                            {
                                Self::hide_inner(&inner);
                            }
                        });
                    }
                }
            });
            handlers.view_handlers.push((view.downgrade(), id));
        }

        {
            let weak = Rc::downgrade(&self.inner);
            let id = view.connect_unmap(move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.preedit_active.set(false);
                    Self::hide_inner(&inner);
                }
            });
            handlers.view_handlers.push((view.downgrade(), id));
        }

        {
            let focus = gtk4::EventControllerFocus::new();
            let weak = Rc::downgrade(&self.inner);
            focus.connect_leave(move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.preedit_active.set(false);
                    Self::hide_inner(&inner);
                }
            });
            view.add_controller(focus.clone());
            handlers.focus_ctrl = Some((view.downgrade(), focus));
        }

        let key = gtk4::EventControllerKey::new();
        key.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let weak = Rc::downgrade(&self.inner);
            key.connect_key_pressed(move |_, keyval, _, state| {
                use gtk4::gdk::Key;
                let Some(inner) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let Some(view) = inner.view.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let view_ready = view.is_editable() && view.has_focus() && view.is_mapped();
                if !view_ready {
                    if inner.panel.is_visible() {
                        Self::hide_inner(&inner);
                    }
                    return glib::Propagation::Proceed;
                }
                if !should_handle_completion_key(
                    inner.panel.is_visible(),
                    inner.preedit_active.get(),
                    state,
                ) {
                    return glib::Propagation::Proceed;
                }
                match keyval {
                    Key::Down => {
                        Self::move_selection(&inner, true);
                        glib::Propagation::Stop
                    }
                    Key::Up => {
                        Self::move_selection(&inner, false);
                        glib::Propagation::Stop
                    }
                    Key::Return | Key::KP_Enter | Key::Tab => {
                        Self::accept_impl(&inner);
                        glib::Propagation::Stop
                    }
                    Key::Escape => {
                        Self::hide_inner(&inner);
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
        }
        view.add_controller(key.clone());
        handlers.key_ctrl = Some((view.downgrade(), key));
    }

    fn hide_inner(inner: &Rc<CompletionInner>) {
        inner.panel.set_visible(false);
        let mut st = inner.state.borrow_mut();
        if let Some(src) = st.debounce_source.take() {
            src.remove();
        }
        st.generation = st.generation.wrapping_add(1);
        st.items.clear();
        st.items_generation = None;
        st.query.clear();
        st.link_start = None;
        st.expected_cursor_char = None;
        st.is_embed = false;
    }

    fn validate_or_hide_on_cursor_move(inner: &Rc<CompletionInner>, buffer: &gtk4::TextBuffer) {
        let active = inner.state.borrow().link_start.is_some();
        if active && Self::validated_span(inner, buffer).is_none() {
            Self::hide_inner(inner);
        }
    }

    fn validated_span(
        inner: &CompletionInner,
        buffer: &gtk4::TextBuffer,
    ) -> Option<(usize, usize, bool)> {
        if inner.preedit_active.get() || buffer.has_selection() {
            return None;
        }
        let st = inner.state.borrow();
        let start = st.link_start?;
        let insert = buffer.iter_at_mark(&buffer.get_insert());
        let cursor = insert.offset() as usize;
        if st.expected_cursor_char != Some(cursor) || start > cursor {
            return None;
        }
        let start_iter = buffer.iter_at_offset(start as i32);
        if start_iter.line() != insert.line() {
            return None;
        }
        let open = if st.is_embed { "![[" } else { "[[" };
        let raw = buffer.text(&start_iter, &insert, true);
        if raw.strip_prefix(open) != Some(st.query.as_str()) {
            return None;
        }
        let mut end = insert;
        end.forward_chars(2);
        let closer = buffer.text(&insert, &end, true) == "]]";
        Some((start, cursor + if closer { 2 } else { 0 }, st.is_embed))
    }

    fn move_selection(inner: &Rc<CompletionInner>, down: bool) {
        let mut st = inner.state.borrow_mut();
        if st.items.is_empty() {
            return;
        }
        if down {
            st.selected = (st.selected + 1).min(st.items.len() - 1);
        } else {
            st.selected = st.selected.saturating_sub(1);
        }
        if let Some(row) = inner.list.row_at_index(st.selected as i32) {
            inner.list.select_row(Some(&row));
        }
    }

    fn refresh_for_cursor(inner: &Rc<CompletionInner>, buffer: &gtk4::TextBuffer) {
        const MAX_COMPLETION_LINE_BYTES: usize = 16 * 1024;
        if !inner.enabled.get() || inner.preedit_active.get() {
            Self::hide_inner(inner);
            return;
        }
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        let insert = buffer.iter_at_mark(&buffer.get_insert());
        let table = buffer.tag_table();
        if table
            .lookup("codeblock")
            .is_some_and(|tag| insert.has_tag(&tag))
            || table
                .lookup("frontmatter")
                .is_some_and(|tag| insert.has_tag(&tag))
        {
            Self::hide_inner(inner);
            return;
        }
        if insert.line_offset() > MAX_COMPLETION_LINE_BYTES as i32 {
            Self::hide_inner(inner);
            return;
        }
        let cursor_char = insert.offset().max(0) as usize;
        // 仅读取当前光标所在行切片（line_start..cursor），避免每次按键对整篇大文档构造 Vec<char>。
        let mut line_start_iter = insert;
        line_start_iter.set_line_offset(0);
        let prefix = buffer.text(&line_start_iter, &insert, true).to_string();
        if prefix.len() > MAX_COMPLETION_LINE_BYTES {
            Self::hide_inner(inner);
            return;
        }
        let Some(open) = prefix.rfind("[[") else {
            Self::hide_inner(inner);
            return;
        };
        if prefix[open..].contains("]]") {
            Self::hide_inner(inner);
            return;
        }
        let query = prefix[open + 2..].to_string();
        if query.chars().any(|c| "[]#|".contains(c)) {
            Self::hide_inner(inner);
            return;
        }
        let embed = open > 0 && prefix.as_bytes().get(open - 1) == Some(&b'!');
        let prefix_chars_before_open = prefix[..open].chars().count() - usize::from(embed);
        let link_start_char = line_start_iter.offset().max(0) as usize + prefix_chars_before_open;

        let generation = {
            let mut st = inner.state.borrow_mut();
            if st.handle.is_none() {
                return;
            }
            if let Some(old) = st.debounce_source.take() {
                old.remove();
            }
            st.generation = st.generation.wrapping_add(1);
            st.items.clear();
            st.items_generation = None;
            st.query.clone_from(&query);
            st.link_start = Some(link_start_char);
            st.expected_cursor_char = Some(cursor_char);
            st.is_embed = embed;
            st.generation
        };
        inner.panel.set_visible(false);
        inner.queries.set(inner.queries.get() + 1);

        let weak_timer = Rc::downgrade(inner);
        let view_weak = view.downgrade();
        let id = glib::timeout_add_local_once(Duration::from_millis(90), move || {
            let Some(inner) = weak_timer.upgrade() else {
                return;
            };
            inner.state.borrow_mut().debounce_source.take();
            let handle = {
                let st = inner.state.borrow();
                if st.generation != generation {
                    return;
                }
                st.handle.clone()
            };
            let Some(handle) = handle else { return };
            let Some(view) = view_weak.upgrade() else {
                return;
            };
            let buffer = view.buffer();
            let Some((_, end, _)) = Self::validated_span(&inner, &buffer) else {
                return;
            };
            let insert_now = buffer.iter_at_mark(&buffer.get_insert());
            let mut line_start_it = insert_now;
            line_start_it.set_line_offset(0);
            let mut line_end_it = insert_now;
            if !line_end_it.ends_line() {
                line_end_it.forward_to_line_end();
            }
            if line_end_it.offset().saturating_sub(line_start_it.offset())
                > MAX_COMPLETION_LINE_BYTES as i32
            {
                return;
            }
            let line_start_char = line_start_it.offset().max(0) as usize;
            if link_start_char < line_start_char || cursor_char < line_start_char {
                return;
            }
            let mut candidate = buffer.text(&line_start_it, &line_end_it, true).to_string();
            if candidate.len() > MAX_COMPLETION_LINE_BYTES {
                return;
            }
            let local_cursor_char = cursor_char - line_start_char;
            let local_link_start_char = link_start_char - line_start_char;
            let local_end = end.saturating_sub(line_start_char);
            let weak_done = Rc::downgrade(&inner);
            let view_weak = view_weak.clone();
            glib::MainContext::default().spawn_local(async move {
                let items = gio::spawn_blocking(move || {
                    let mapper = Utf16Mapper::new(&candidate);
                    let cursor_byte = mapper.char_to_byte(local_cursor_char);
                    let link_start_u16 = mapper.char_to_utf16(local_link_start_char) as u64;
                    if local_end == local_cursor_char {
                        candidate
                            .insert_str(cursor_byte, if query.is_empty() { "x]]" } else { "]]" });
                    } else if query.is_empty() {
                        candidate.insert(cursor_byte, 'x');
                    }
                    handle.link_completions_at(candidate, link_start_u16, query, 8)
                })
                .await
                .unwrap_or_default();
                let items: Vec<_> = items
                    .into_iter()
                    .filter(|item| !item.insert_target.contains(['[', ']', '#', '|']))
                    .collect();
                let Some(inner) = weak_done.upgrade() else {
                    return;
                };
                {
                    let mut st = inner.state.borrow_mut();
                    if st.generation != generation {
                        return;
                    }
                    st.items = items;
                    st.items_generation = Some(generation);
                    st.selected = 0;
                    if st.items.is_empty() {
                        drop(st);
                        inner.panel.set_visible(false);
                        return;
                    }
                    render_completion_items(&inner.list, &st);
                }
                if let Some(view) = view_weak.upgrade() {
                    Self::show_at_cursor(&inner, &view);
                }
            });
        });
        inner.state.borrow_mut().debounce_source = Some(id);
    }

    fn show_at_cursor(inner: &Rc<CompletionInner>, view: &gtk4::TextView) {
        if !inner.enabled.get()
            || inner.preedit_active.get()
            || !view.is_editable()
            || !view.has_focus()
            || !view.is_mapped()
        {
            Self::hide_inner(inner);
            return;
        }
        let Some(overlay) = inner.overlay.upgrade() else {
            return;
        };
        let buffer = view.buffer();
        let iter = buffer.iter_at_mark(&buffer.get_insert());
        if Self::validated_span(inner, &buffer).is_none() {
            Self::hide_inner(inner);
            return;
        }
        let rect = view.iter_location(&iter);
        let visible = view.visible_rect();
        if visible.height() > 0
            && (rect.y() + rect.height() <= visible.y()
                || rect.y() >= visible.y() + visible.height())
        {
            Self::hide_inner(inner);
            return;
        }
        let (x, y_bottom) = view.buffer_to_window_coords(
            gtk4::TextWindowType::Widget,
            rect.x(),
            rect.y() + rect.height(),
        );
        let (_, y_top) =
            view.buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
        let Some(point_bottom) = view.compute_point(
            &overlay,
            &gtk4::graphene::Point::new(x as f32, y_bottom as f32),
        ) else {
            return;
        };
        let point_top = view
            .compute_point(
                &overlay,
                &gtk4::graphene::Point::new(x as f32, y_top as f32),
            )
            .unwrap_or(point_bottom);
        let item_count = inner.state.borrow().items.len().clamp(1, 8) as i32;
        let est_height = (14 + item_count * 42).clamp(56, 240);
        let overlay_w = overlay.width();
        let overlay_h = overlay.height().max(est_height);
        let width = overlay_w.clamp(1, 320);
        let margin_start = (point_bottom.x().max(0.0) as i32).min((overlay_w - width).max(0));
        let margin_end = (overlay_w - width - margin_start).max(0);
        let below_y = point_bottom.y().max(0.0) as i32;
        let top_y = point_top.y().max(0.0) as i32;
        let margin_top = if below_y + est_height > overlay_h && top_y >= est_height {
            (top_y - est_height).max(0)
        } else {
            below_y.clamp(0, (overlay_h - est_height).max(0))
        };
        if inner.panel.width_request() != width {
            inner.panel.set_size_request(width, -1);
        }
        if inner.panel.margin_start() != margin_start {
            inner.panel.set_margin_start(margin_start);
        }
        if inner.panel.margin_end() != margin_end {
            inner.panel.set_margin_end(margin_end);
        }
        if inner.panel.margin_top() != margin_top {
            inner.panel.set_margin_top(margin_top);
        }
        inner.panel.set_visible(true);
        if !inner.tracking_popup.replace(true) {
            let weak = Rc::downgrade(inner);
            view.add_tick_callback(move |view, _| {
                let Some(inner) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if inner.panel.is_visible() {
                    Self::show_at_cursor(&inner, view);
                }
                if inner.panel.is_visible() {
                    glib::ControlFlow::Continue
                } else {
                    inner.tracking_popup.set(false);
                    glib::ControlFlow::Break
                }
            });
        }
    }

    fn accept_impl(inner: &Rc<CompletionInner>) {
        let target = {
            let st = inner.state.borrow();
            if st.items_generation != Some(st.generation) || inner.preedit_active.get() {
                return;
            }
            let Some(item) = st.items.get(st.selected) else {
                return;
            };
            item.insert_target.clone()
        };
        let Some(view) = inner.view.upgrade() else {
            Self::hide_inner(inner);
            return;
        };
        if !inner.enabled.get() || !view.is_editable() || !view.has_focus() || !view.is_mapped() {
            Self::hide_inner(inner);
            return;
        }
        let buffer = view.buffer();
        let Some((start_char, delete_end, embed)) = Self::validated_span(inner, &buffer) else {
            Self::hide_inner(inner);
            return;
        };
        let insert = if embed {
            format!("![[{target}]]")
        } else {
            format!("[[{target}]]")
        };
        let insert_len = insert.chars().count();
        buffer.begin_user_action();
        {
            let mut s = buffer.iter_at_offset(start_char as i32);
            let mut e = buffer.iter_at_offset(delete_end as i32);
            buffer.delete(&mut s, &mut e);
            buffer.insert(&mut buffer.iter_at_offset(start_char as i32), &insert);
        }
        buffer.end_user_action();
        Self::hide_inner(inner);
        {
            let mut st = inner.state.borrow_mut();
            st.accepted += 1;
        }
        let cursor = buffer.iter_at_offset((start_char + insert_len) as i32);
        buffer.place_cursor(&cursor);
        view.grab_focus();
    }
}

/// 实时校验 `link_start..cursor` 仍处于有效未闭合 `[[` 或 `![[` 同行上下文内，防止过期偏移误删正文。
#[cfg(test)]
fn validate_completion_span(
    text: &str,
    link_start_u16: u64,
    cursor_char: usize,
    is_embed: bool,
) -> Option<(usize, bool, usize)> {
    let mapper = Utf16Mapper::new(text);
    let start_char = mapper.utf16_to_char(link_start_u16 as usize);
    if mapper.try_char_to_utf16(start_char) != Some(link_start_u16 as usize) {
        return None;
    }
    let start_byte = mapper.try_char_to_byte(start_char)?;
    let cursor_byte = mapper.try_char_to_byte(cursor_char)?;
    let tail = text.get(start_byte..)?;
    let (embed, open_chars, open_bytes) = if tail.starts_with("![[") {
        (true, 3usize, 3usize)
    } else if !is_embed && tail.starts_with("[[") {
        (false, 2usize, 2usize)
    } else {
        return None;
    };
    if cursor_char < start_char + open_chars || cursor_byte < start_byte + open_bytes {
        return None;
    }
    let query = text.get(start_byte + open_bytes..cursor_byte)?;
    if query
        .chars()
        .any(|c| matches!(c, '[' | ']' | '#' | '|' | '\n' | '\r'))
    {
        return None;
    }
    Some((start_char, embed, cursor_byte))
}

fn should_handle_completion_key(
    visible: bool,
    preedit_active: bool,
    state: gtk4::gdk::ModifierType,
) -> bool {
    use gtk4::gdk::ModifierType;
    if !visible || preedit_active {
        return false;
    }
    let mods = state
        & (ModifierType::SHIFT_MASK
            | ModifierType::CONTROL_MASK
            | ModifierType::ALT_MASK
            | ModifierType::SUPER_MASK
            | ModifierType::META_MASK);
    mods.is_empty()
}

fn render_completion_items(list: &gtk4::ListBox, state: &CompletionState) {
    while let Some(row) = list.row_at_index(0) {
        list.remove(&row);
    }
    let mut selected_row: Option<gtk4::ListBoxRow> = None;
    for (index, item) in state.items.iter().enumerate() {
        let row = gtk4::ListBoxRow::new();
        row.set_activatable(true);
        row.set_focusable(false);
        let label = entry_row(&item.title, None, Some(&item.path));
        if let Some(path_label) = label.last_child().and_downcast::<gtk4::Label>() {
            path_label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
            path_label.set_hexpand(true);
        }
        if let Some(title_label) = label.first_child().and_downcast::<gtk4::Label>() {
            title_label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
            title_label.set_hexpand(true);
        }
        label.set_margin_start(4);
        label.set_margin_end(4);
        row.set_child(Some(&label));
        list.append(&row);
        if index == state.selected {
            selected_row = Some(row);
        }
    }
    if let Some(row) = selected_row {
        list.select_row(Some(&row));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_completion_drops_without_reference_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "link_completion_drops_without_reference_cycle",
            || {
                let overlay = gtk4::Overlay::new();
                let buffer = gtk4::TextBuffer::new(None);
                let view = gtk4::TextView::with_buffer(&buffer);
                overlay.set_child(Some(&view));

                let completion = LinkCompletion::new();
                completion.bind(&view, &buffer, &overlay);
                let weak = Rc::downgrade(&completion.inner);
                assert_eq!(weak.strong_count(), 1);
                completion.teardown();
                drop(completion);
                assert_eq!(weak.strong_count(), 0);
            },
        );
    }

    #[test]
    fn embed_completion_preserves_exclamation_prefix() {
        crate::platform::style::run_on_gtk_test_thread(
            "embed_completion_preserves_exclamation_prefix",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Target.md"), "# Target\n").unwrap();

                let core = hortus_ffi::WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let handle = core
                    .open_vault(vault.to_string_lossy().into_owned())
                    .unwrap();
                handle.update_search_index(vec!["Target.md".into()], vec![]);

                let win = gtk4::Window::builder()
                    .default_width(480)
                    .default_height(240)
                    .build();
                let overlay = gtk4::Overlay::new();
                let buffer = gtk4::TextBuffer::new(None);
                let view = gtk4::TextView::with_buffer(&buffer);
                overlay.set_child(Some(&view));
                win.set_child(Some(&overlay));
                win.present();
                view.grab_focus();

                let ctx = glib::MainContext::default();
                let ready_deadline = std::time::Instant::now() + Duration::from_secs(2);
                while std::time::Instant::now() < ready_deadline {
                    if view.is_mapped() && view.has_focus() {
                        break;
                    }
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }

                let completion = LinkCompletion::new();
                completion.set_handle(handle);
                completion.bind(&view, &buffer, &overlay);
                buffer.set_text("见 ![[Tar");
                let end = buffer.end_iter();
                buffer.place_cursor(&end);
                LinkCompletion::refresh_for_cursor(&completion.inner, &buffer);

                let deadline = std::time::Instant::now() + Duration::from_secs(2);
                while std::time::Instant::now() < deadline {
                    if !completion.inner.state.borrow().items.is_empty() {
                        break;
                    }
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(
                    !completion.inner.state.borrow().items.is_empty(),
                    "completion items should load for ![[Tar"
                );
                LinkCompletion::accept_impl(&completion.inner);
                let out = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert_eq!(out, "见 ![[Target]]");
                completion.teardown();
                win.close();
                while ctx.pending() {
                    ctx.iteration(false);
                }
            },
        );
    }

    #[test]
    fn completion_key_filter_ignores_modified_and_preedit_keys() {
        use gtk4::gdk::ModifierType;
        assert!(should_handle_completion_key(
            true,
            false,
            ModifierType::empty()
        ));
        assert!(!should_handle_completion_key(
            false,
            false,
            ModifierType::empty()
        ));
        assert!(!should_handle_completion_key(
            true,
            true,
            ModifierType::empty()
        ));
        assert!(!should_handle_completion_key(
            true,
            false,
            ModifierType::SHIFT_MASK
        ));
        assert!(!should_handle_completion_key(
            true,
            false,
            ModifierType::CONTROL_MASK
        ));
        assert!(!should_handle_completion_key(
            true,
            false,
            ModifierType::SUPER_MASK
        ));
    }

    #[test]
    fn f12_span_validation_hide_timer_cancel_and_stale_cursor_never_deletes() {
        // 1. 纯逻辑 span 校验
        assert_eq!(
            validate_completion_span("[[Tar", 0, 5, false),
            Some((0, false, 5))
        );
        assert_eq!(
            validate_completion_span("见 ![[Tar", 2, 8, true),
            Some((2, true, 10))
        );
        assert_eq!(validate_completion_span("[[Tar]] tail", 0, 12, false), None);
        assert_eq!(validate_completion_span("[[Tar\nnext", 0, 10, false), None);
        assert_eq!(validate_completion_span("[[Tar#head", 0, 10, false), None);
        assert_eq!(validate_completion_span("[[Tar|alias", 0, 11, false), None);
        assert_eq!(validate_completion_span("plain text", 0, 5, false), None);

        crate::platform::style::run_on_gtk_test_thread(
            "f12_span_validation_hide_timer_cancel_and_stale_cursor_never_deletes",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Target.md"), "# Target\n").unwrap();

                let core = hortus_ffi::WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let handle = core
                    .open_vault(vault.to_string_lossy().into_owned())
                    .unwrap();
                handle.update_search_index(vec!["Target.md".into()], vec![]);

                let win = gtk4::Window::builder()
                    .default_width(480)
                    .default_height(240)
                    .build();
                let overlay = gtk4::Overlay::new();
                let buffer = gtk4::TextBuffer::new(None);
                let view = gtk4::TextView::with_buffer(&buffer);
                overlay.set_child(Some(&view));
                win.set_child(Some(&overlay));
                win.present();
                view.grab_focus();

                let ctx = glib::MainContext::default();
                let ready = std::time::Instant::now() + Duration::from_secs(2);
                while std::time::Instant::now() < ready {
                    if view.is_mapped() && view.has_focus() {
                        break;
                    }
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }

                let completion = LinkCompletion::new();
                completion.set_handle(handle);
                completion.bind(&view, &buffer, &overlay);

                // 2. hide_inner 必须同步取消 debounce_source 并递增 generation，迟到结果绝不重弹
                buffer.set_text("[[Tar");
                let end = buffer.end_iter();
                buffer.place_cursor(&end);
                LinkCompletion::refresh_for_cursor(&completion.inner, &buffer);
                let gen_before = completion.inner.state.borrow().generation;
                assert!(completion.inner.state.borrow().debounce_source.is_some());
                completion.hide();
                assert!(completion.inner.state.borrow().debounce_source.is_none());
                assert_ne!(completion.inner.state.borrow().generation, gen_before);
                let wait_hide = std::time::Instant::now() + Duration::from_millis(220);
                while std::time::Instant::now() < wait_hide {
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(
                    !completion.is_popup_visible(),
                    "hidden completion must not reappear from cancelled timer"
                );

                // 3. 光标纯移动至同行后文立即隐藏，即使强行触发 accept_impl 也绝不删正文
                buffer.set_text("[[Tar ordinary tail");
                let at_five = buffer.iter_at_offset(5);
                buffer.place_cursor(&at_five);
                LinkCompletion::refresh_for_cursor(&completion.inner, &buffer);
                let wait_pop = std::time::Instant::now() + Duration::from_secs(2);
                while std::time::Instant::now() < wait_pop {
                    if completion.is_popup_visible()
                        && !completion.inner.state.borrow().items.is_empty()
                    {
                        break;
                    }
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(completion.is_popup_visible());

                // 模拟鼠标点击同行后文（无 changed 信号，仅 cursor-position 通知）
                let end = buffer.end_iter();
                buffer.place_cursor(&end);
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert!(
                    !completion.is_popup_visible(),
                    "moving cursor away from active [[ must hide completion immediately"
                );

                // 即使强行塞入过期 link_start 并调用 accept_impl，也不得删掉普通正文
                {
                    let mut st = completion.inner.state.borrow_mut();
                    st.link_start = Some(0);
                    st.expected_cursor_char = Some(5);
                    st.items_generation = Some(st.generation);
                    st.query = "Tar".into();
                    st.items = vec![LinkCompletionInfo {
                        path: "Target.md".into(),
                        title: "Target".into(),
                        insert_target: "Target".into(),
                        matched_alias: None,
                    }];
                    st.selected = 0;
                }
                LinkCompletion::accept_impl(&completion.inner);
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "[[Tar ordinary tail"
                );

                // 不可编辑视图同样拒绝接受
                buffer.set_text("[[Tar");
                let end = buffer.end_iter();
                buffer.place_cursor(&end);
                LinkCompletion::refresh_for_cursor(&completion.inner, &buffer);
                let wait_ro = std::time::Instant::now() + Duration::from_secs(2);
                while std::time::Instant::now() < wait_ro {
                    if !completion.inner.state.borrow().items.is_empty() {
                        break;
                    }
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }
                view.set_editable(false);
                LinkCompletion::accept_impl(&completion.inner);
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "[[Tar"
                );

                completion.teardown();
                win.close();
                while ctx.pending() {
                    ctx.iteration(false);
                }
            },
        );
    }

    #[test]
    fn l18_f39_link_completion_mouse_row_activated_and_teardown_cleanup() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l18_f39_link_completion_mouse_row_activated_and_teardown_cleanup",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("AlphaNote.md"), "# Alpha\n").unwrap();
                std::fs::write(vault.join("BetaNote.md"), "# Beta\n").unwrap();

                let core = hortus_ffi::WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let handle = core
                    .open_vault(vault.to_string_lossy().into_owned())
                    .unwrap();
                handle
                    .update_search_index(vec!["AlphaNote.md".into(), "BetaNote.md".into()], vec![]);

                let win = gtk4::Window::builder()
                    .default_width(480)
                    .default_height(240)
                    .build();
                let overlay = gtk4::Overlay::new();
                let buffer = gtk4::TextBuffer::new(None);
                let view = gtk4::TextView::with_buffer(&buffer);
                view.set_editable(true);
                overlay.set_child(Some(&view));
                win.set_child(Some(&overlay));
                win.present();
                view.grab_focus();

                let ctx = glib::MainContext::default();
                let ready_deadline = std::time::Instant::now() + Duration::from_secs(2);
                while std::time::Instant::now() < ready_deadline {
                    if view.is_mapped() && view.has_focus() {
                        break;
                    }
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }

                let completion = LinkCompletion::new();
                completion.set_handle(handle);
                completion.bind(&view, &buffer, &overlay);

                buffer.set_text("See [[Note");
                let end = buffer.end_iter();
                buffer.place_cursor(&end);
                LinkCompletion::refresh_for_cursor(&completion.inner, &buffer);

                let deadline = std::time::Instant::now() + Duration::from_secs(3);
                while std::time::Instant::now() < deadline {
                    if completion.is_popup_visible() && completion.item_count() >= 2 {
                        break;
                    }
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(completion.is_popup_visible());
                assert!(completion.item_count() >= 2);
                let second_target = completion.inner.state.borrow().items[1]
                    .insert_target
                    .clone();

                // 模拟鼠标点击第 2 行补全项：发出 ListBox row-activated 信号
                let row1 = completion
                    .inner
                    .list
                    .row_at_index(1)
                    .expect("second completion row");
                row1.activate();
                while ctx.pending() {
                    ctx.iteration(false);
                }

                let text_after = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert_eq!(
                    text_after,
                    format!("See [[{second_target}]]"),
                    "F39：鼠标点击补全列表行必须选中并插入对应双链目标"
                );
                assert!(!completion.is_popup_visible());

                // F41(7)：teardown 必须摘除 overlay 子控件并断开控制器，零循环泄漏
                let weak = Rc::downgrade(&completion.inner);
                assert!(completion.inner.panel.parent().is_some());
                completion.teardown();
                assert!(
                    completion.inner.panel.parent().is_none(),
                    "F41：LinkCompletion::teardown 必须从 Overlay 移除补全面板"
                );
                drop(completion);
                assert_eq!(weak.strong_count(), 0);

                win.close();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                eprintln!(
                    "PASS [non-skipped]: l18_f39_link_completion_mouse_row_activated_and_teardown_cleanup"
                );
            },
        );
    }

    #[test]
    fn l20a_link_completion_headerless_selected_row_and_non_focusable() {
        fn collect_texts(w: &gtk4::Widget, out: &mut Vec<String>) {
            if let Some(lbl) = w.downcast_ref::<gtk4::Label>() {
                out.push(lbl.text().to_string());
            }
            let mut c = w.first_child();
            while let Some(child) = c {
                collect_texts(&child, out);
                c = child.next_sibling();
            }
        }

        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l20a_link_completion_headerless_selected_row_and_non_focusable",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("Alpha.md"), "# Alpha\n").unwrap();
                std::fs::write(vault.join("AlphaTwo.md"), "# Alpha Two\n").unwrap();

                let core = hortus_ffi::WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let handle = core
                    .open_vault(vault.to_string_lossy().into_owned())
                    .unwrap();
                handle.update_search_index(vec!["Alpha.md".into(), "AlphaTwo.md".into()], vec![]);

                let buffer = gtk4::TextBuffer::new(None);
                let view = gtk4::TextView::with_buffer(&buffer);
                let overlay = gtk4::Overlay::new();
                overlay.set_child(Some(&view));
                let win = gtk4::Window::builder()
                    .default_width(640)
                    .default_height(420)
                    .child(&overlay)
                    .build();
                win.present();
                view.grab_focus();

                let ctx = glib::MainContext::default();
                let ready = std::time::Instant::now() + Duration::from_secs(2);
                while std::time::Instant::now() < ready {
                    if view.is_mapped() && view.has_focus() {
                        break;
                    }
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(8));
                }

                let completion = LinkCompletion::new();
                completion.set_handle(handle);
                completion.bind(&view, &buffer, &overlay);
                assert!(
                    !completion.inner.panel.is_focusable(),
                    "[[ completion panel must remain non-focusable (IME/focus safe)"
                );

                buffer.set_text("Link [[Alpha");
                let end = buffer.end_iter();
                buffer.place_cursor(&end);
                LinkCompletion::refresh_for_cursor(&completion.inner, &buffer);

                let deadline = std::time::Instant::now() + Duration::from_secs(3);
                while std::time::Instant::now() < deadline {
                    if completion.is_popup_visible() && completion.item_count() >= 2 {
                        break;
                    }
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(8));
                }
                assert!(completion.is_popup_visible());
                let sel = completion
                    .inner
                    .list
                    .selected_row()
                    .expect("completion list must highlight row 0 by default");
                assert_eq!(sel.index(), 0);

                // 无冗余 "Insert link" / "插入链接" 顶部标题
                let mut texts = Vec::new();
                collect_texts(completion.inner.panel.upcast_ref(), &mut texts);
                assert!(
                    texts.iter().all(|t| t != "Insert link" && t != "插入链接"),
                    "completion popup must omit redundant top header: {texts:?}"
                );

                completion.teardown();
                win.close();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                eprintln!(
                    "PASS [non-skipped]: l20a_link_completion_headerless_selected_row_and_non_focusable"
                );
            },
        );
    }
}
