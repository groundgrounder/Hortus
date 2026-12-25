// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 文内查找与替换：支持单编辑器缓冲区与阅读视图跨分段扫描（弱引用解环，零整篇 `Vec<char>` 分配）。

use crate::core::find_char_ranges;
use crate::reading::ReadingSurfaceHandle;
use gtk4::glib;
use gtk4::graphene;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const MAX_HIGHLIGHTS: usize = 4000;

#[derive(Clone)]
struct FindTarget {
    view: glib::WeakRef<gtk4::TextView>,
    buffer: glib::WeakRef<gtk4::TextBuffer>,
}

#[derive(Clone, Copy)]
struct FindMatch {
    target_idx: usize,
    start: usize,
    end: usize,
}

type RevealMatchCallback = Rc<dyn Fn(Option<(usize, usize)>)>;

type EditNavigation = Rc<dyn Fn(usize)>;

#[derive(Default)]
struct FindState {
    targets: Vec<FindTarget>,
    buffer_changed_handler: Option<(glib::WeakRef<gtk4::TextBuffer>, glib::SignalHandlerId)>,
    scroll_handlers: Vec<(glib::WeakRef<gtk4::Adjustment>, glib::SignalHandlerId)>,
    scroll_refresh_source: Option<glib::SourceId>,
    scrolled: glib::WeakRef<gtk4::ScrolledWindow>,
    content_box: glib::WeakRef<gtk4::Box>,
    on_reveal_match: Option<RevealMatchCallback>,
    on_before_mutate: Option<Rc<dyn Fn()>>,
    edit_navigation: Option<EditNavigation>,
    restore_focus: Option<Rc<dyn Fn()>>,
    editable: bool,
    matches: Vec<FindMatch>,
    current: usize,
    query: String,
    replaced: u32,
    searches: u32,
    buffer_change_gen: u64,
    targets_gen: u64,
    matches_valid: bool,
    matches_query: String,
    matches_buffer_gen: u64,
    matches_targets_gen: u64,
    applied_windows: Vec<Option<(usize, usize)>>,
    applied_current: Option<(usize, usize, usize)>,
    debounce_source: Option<glib::SourceId>,
}

#[cfg(feature = "automation")]
#[derive(Clone, Debug, Default)]
pub struct FindStats {
    pub open: bool,
    pub matches: usize,
    pub current: usize,
    pub current_segment: Option<usize>,
    pub segments: usize,
    pub editable: bool,
    pub replaced: u32,
    pub searches: u32,
}

struct FindBarInner {
    bar: gtk4::SearchBar,
    entry: gtk4::SearchEntry,
    replace_entry: gtk4::Entry,
    replace_box: gtk4::Box,
    status: gtk4::Label,
    before_mutate_running: Cell<bool>,
    state: RefCell<FindState>,
}

impl Drop for FindBarInner {
    fn drop(&mut self) {
        let mut st = self.state.borrow_mut();
        if let Some(src) = st.debounce_source.take() {
            src.remove();
        }
        if let Some(src) = st.scroll_refresh_source.take() {
            src.remove();
        }
        if let Some((buf_weak, handler_id)) = st.buffer_changed_handler.take()
            && let Some(buf) = buf_weak.upgrade()
        {
            buf.disconnect(handler_id);
        }
        for (adj_weak, handler_id) in st.scroll_handlers.drain(..) {
            if let Some(adj) = adj_weak.upgrade() {
                adj.disconnect(handler_id);
            }
        }
    }
}

#[derive(Clone)]
pub struct FindBar {
    inner: Rc<FindBarInner>,
}

impl Default for FindBar {
    fn default() -> Self {
        Self::new()
    }
}

impl FindBar {
    pub fn new() -> Self {
        let bar = gtk4::SearchBar::new();
        bar.add_css_class("hortus-find-bar");
        bar.set_show_close_button(true);

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let find_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let entry = gtk4::SearchEntry::builder()
            .placeholder_text(crate::i18n::tr(crate::i18n::Key::FindPlaceholder))
            .hexpand(true)
            .build();
        let status = gtk4::Label::new(Some(""));
        status.add_css_class("dim-label");
        status.add_css_class("caption");
        status.set_width_chars(10);

        let prev = gtk4::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::FindPrevTooltip))
            .build();
        prev.add_css_class("flat");
        let next = gtk4::Button::builder()
            .icon_name("go-down-symbolic")
            .tooltip_text(crate::i18n::tr(crate::i18n::Key::FindNextTooltip))
            .build();
        next.add_css_class("flat");

        find_row.append(&entry);
        find_row.append(&status);
        find_row.append(&prev);
        find_row.append(&next);

        let replace_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let replace_entry = gtk4::Entry::builder()
            .placeholder_text(crate::i18n::tr(crate::i18n::Key::ReplacePlaceholder))
            .hexpand(true)
            .build();
        let replace_one = gtk4::Button::with_label(crate::i18n::tr(crate::i18n::Key::ReplaceOne));
        replace_one.add_css_class("flat");
        let replace_all = gtk4::Button::with_label(crate::i18n::tr(crate::i18n::Key::ReplaceAll));
        replace_all.add_css_class("flat");
        replace_box.append(&replace_entry);
        replace_box.append(&replace_one);
        replace_box.append(&replace_all);
        replace_box.set_visible(false);

        root.append(&find_row);
        root.append(&replace_box);
        bar.set_child(Some(&root));

        let inner = Rc::new(FindBarInner {
            bar,
            entry,
            replace_entry,
            replace_box,
            status,
            before_mutate_running: Cell::new(false),
            state: RefCell::new(FindState::default()),
        });
        Self::bind_signals(&inner, &prev, &next, &replace_one, &replace_all);
        Self { inner }
    }

    fn bind_signals(
        inner: &Rc<FindBarInner>,
        prev: &gtk4::Button,
        next: &gtk4::Button,
        replace_one: &gtk4::Button,
        replace_all: &gtk4::Button,
    ) {
        {
            let weak = Rc::downgrade(inner);
            inner.bar.connect_search_mode_enabled_notify(move |bar| {
                if !bar.is_search_mode() {
                    let (targets, view, reveal, restore_focus) = weak
                        .upgrade()
                        .map(|inner| {
                            let mut st = inner.state.borrow_mut();
                            if let Some(old) = st.debounce_source.take() {
                                old.remove();
                            }
                            if let Some(old) = st.scroll_refresh_source.take() {
                                old.remove();
                            }
                            st.applied_windows.clear();
                            st.applied_current = None;
                            (
                                st.targets.clone(),
                                st.targets.first().and_then(|t| t.view.upgrade()),
                                st.on_reveal_match.clone(),
                                st.scrolled
                                    .upgrade()
                                    .is_none()
                                    .then(|| st.restore_focus.clone())
                                    .flatten(),
                            )
                        })
                        .unwrap_or_default();
                    Self::clear_target_highlights(&targets);
                    if let Some(cb) = reveal {
                        cb(None);
                    }
                    if let Some(restore) = restore_focus {
                        restore();
                    } else if let Some(view) = view {
                        view.grab_focus();
                    }
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.entry.connect_search_changed(move |entry| {
                let Some(inner) = weak.upgrade() else { return };
                let query = entry.text().to_string();
                {
                    let mut st = inner.state.borrow_mut();
                    st.query = query.clone();
                    if let Some(old) = st.debounce_source.take() {
                        old.remove();
                    }
                }
                let weak_timer = Rc::downgrade(&inner);
                let id = glib::timeout_add_local_once(Duration::from_millis(90), move || {
                    let Some(inner) = weak_timer.upgrade() else {
                        return;
                    };
                    inner.state.borrow_mut().debounce_source.take();
                    if !inner.bar.is_search_mode() {
                        return;
                    }
                    if inner.state.borrow().query != query {
                        return;
                    }
                    Self::recompute_inner(&inner, None, true, false, false);
                });
                inner.state.borrow_mut().debounce_source = Some(id);
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.entry.connect_activate(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::next_impl(&inner);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.entry.connect_next_match(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::next_impl(&inner);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.entry.connect_previous_match(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::prev_impl(&inner);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            inner.entry.connect_stop_search(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::close_impl(&inner);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            prev.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::prev_impl(&inner);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            next.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::next_impl(&inner);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            replace_one.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::replace_current_impl(&inner);
                }
            });
        }
        {
            let weak = Rc::downgrade(inner);
            replace_all.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::replace_all_impl(&inner);
                }
            });
        }
    }

    pub fn root(&self) -> &gtk4::SearchBar {
        &self.inner.bar
    }

    /// 设置编辑态查找命中展开回调（由实时预览控制器在跳转命中时展开隐藏标记/URL 所在行）。
    pub fn set_on_reveal_match(&self, cb: impl Fn(Option<(usize, usize)>) + 'static) {
        self.inner.state.borrow_mut().on_reveal_match = Some(Rc::new(cb));
    }

    /// 退出源码模式切回实时预览时，若查找栏处于打开且存在当前命中，立即同步恢复 `find_exposed` 展开范围。
    pub fn sync_reveal_current_match(&self) {
        if !self.inner.bar.is_search_mode() {
            return;
        }
        let (reveal, range) = {
            let st = self.inner.state.borrow();
            let range = if st.targets.len() == 1 {
                st.matches.get(st.current).map(|m| (m.start, m.end))
            } else {
                None
            };
            (st.on_reveal_match.clone(), range)
        };
        if let Some(cb) = reveal {
            cb(range);
        }
    }

    /// 设置查找/替换前同步冲刷钩子（用于在进入查询、单个替换或全部替换前先提交并收起原位编辑草稿）。
    pub(crate) fn set_edit_navigation(
        &self,
        navigate: impl Fn(usize) + 'static,
        restore_focus: impl Fn() + 'static,
    ) {
        let mut st = self.inner.state.borrow_mut();
        st.edit_navigation = Some(Rc::new(navigate));
        st.restore_focus = Some(Rc::new(restore_focus));
    }

    pub fn set_on_before_mutate(&self, cb: Option<Rc<dyn Fn()>>) {
        self.inner.state.borrow_mut().on_before_mutate = cb;
    }

    fn invoke_on_before_mutate(inner: &Rc<FindBarInner>) {
        if inner.before_mutate_running.replace(true) {
            return;
        }
        let cb = inner.state.borrow().on_before_mutate.clone();
        if let Some(cb) = cb {
            cb();
        }
        inner.before_mutate_running.set(false);
    }

    /// 绑定单一原生正文控件（编辑视图）。
    pub fn bind(&self, view: &gtk4::TextView, buffer: &gtk4::TextBuffer, editable: bool) {
        let effective_editable = editable && view.is_editable();
        let old_targets = {
            let mut st = self.inner.state.borrow_mut();
            Self::disconnect_buffer_signal(&mut st);
            Self::disconnect_scroll_signals(&mut st);
            if let Some(old) = st.debounce_source.take() {
                old.remove();
            }
            let prev = std::mem::take(&mut st.targets);
            let v_ref = glib::WeakRef::new();
            v_ref.set(Some(view));
            let b_ref = glib::WeakRef::new();
            b_ref.set(Some(buffer));
            st.targets = vec![FindTarget {
                view: v_ref,
                buffer: b_ref,
            }];
            let weak = Rc::downgrade(&self.inner);
            let handler_id = buffer.connect_changed(move |_| {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                {
                    let mut st = inner.state.borrow_mut();
                    st.buffer_change_gen = st.buffer_change_gen.wrapping_add(1);
                    st.matches_valid = false;
                }
                if inner.bar.is_search_mode() {
                    // 正文编辑触发的后台重算仅更新匹配计数与高亮，禁止滚离用户光标。
                    Self::schedule_recompute(&inner, true, false);
                }
            });
            let h_ref = glib::WeakRef::new();
            h_ref.set(Some(buffer));
            st.buffer_changed_handler = Some((h_ref, handler_id));
            if let Some(adj) = view.vadjustment() {
                Self::attach_scroll_listener(&self.inner, &mut st, &adj);
            }
            st.scrolled.set(None);
            st.content_box.set(None);
            st.editable = effective_editable;
            st.targets_gen = st.targets_gen.wrapping_add(1);
            st.matches_valid = false;
            st.applied_windows.clear();
            st.applied_current = None;
            st.matches.clear();
            st.current = 0;
            st.query = self.inner.entry.text().to_string();
            prev
        };
        Self::clear_target_highlights(&old_targets);
        self.inner.replace_box.set_visible(effective_editable);
    }

    /// 绑定分段块级阅读表面，顺序扫描全部 `TextSegment`。
    pub fn bind_reading(&self, surface: &ReadingSurfaceHandle) {
        let old_targets = {
            let mut st = self.inner.state.borrow_mut();
            Self::disconnect_buffer_signal(&mut st);
            Self::disconnect_scroll_signals(&mut st);
            if let Some(old) = st.debounce_source.take() {
                old.remove();
            }
            let prev = std::mem::take(&mut st.targets);
            st.targets = surface
                .text_views()
                .into_iter()
                .map(|(view, buffer)| {
                    let v_ref = glib::WeakRef::new();
                    v_ref.set(Some(&view));
                    let b_ref = glib::WeakRef::new();
                    b_ref.set(Some(&buffer));
                    FindTarget {
                        view: v_ref,
                        buffer: b_ref,
                    }
                })
                .collect();
            Self::attach_scroll_listener(&self.inner, &mut st, &surface.scrolled.vadjustment());
            st.scrolled.set(Some(&surface.scrolled));
            st.content_box.set(Some(&surface.content_box));
            st.editable = false;
            st.targets_gen = st.targets_gen.wrapping_add(1);
            st.matches_valid = false;
            st.applied_windows.clear();
            st.applied_current = None;
            st.matches.clear();
            st.current = 0;
            st.query = self.inner.entry.text().to_string();
            prev
        };
        Self::clear_target_highlights(&old_targets);
        self.inner.replace_box.set_visible(false);
    }

    pub fn has_targets(&self) -> bool {
        !self.inner.state.borrow().targets.is_empty()
    }

    /// 切模式等待目标表面重建前立即解绑旧视图并清理残留高亮，防止操作隐藏编辑缓冲。
    pub fn unbind_and_clear(&self) {
        let (old_targets, reveal) = {
            let mut st = self.inner.state.borrow_mut();
            Self::disconnect_buffer_signal(&mut st);
            Self::disconnect_scroll_signals(&mut st);
            if let Some(old) = st.debounce_source.take() {
                old.remove();
            }
            st.scrolled.set(None);
            st.content_box.set(None);
            st.editable = false;
            st.targets_gen = st.targets_gen.wrapping_add(1);
            st.matches_valid = false;
            st.applied_windows.clear();
            st.applied_current = None;
            st.matches.clear();
            st.current = 0;
            (std::mem::take(&mut st.targets), st.on_reveal_match.clone())
        };
        if let Some(cb) = reveal {
            cb(None);
        }
        Self::clear_target_highlights(&old_targets);
        self.inner.replace_box.set_visible(false);
    }

    fn clear_target_highlights(targets: &[FindTarget]) {
        for target in targets {
            let Some(buffer) = target.buffer.upgrade() else {
                continue;
            };
            let start = buffer.start_iter();
            let end = buffer.end_iter();
            buffer.remove_tag_by_name("find_match", &start, &end);
            buffer.remove_tag_by_name("find_current", &start, &end);
        }
    }

    fn disconnect_buffer_signal(st: &mut FindState) {
        if let Some((buf_weak, handler_id)) = st.buffer_changed_handler.take()
            && let Some(buf) = buf_weak.upgrade()
        {
            buf.disconnect(handler_id);
        }
    }

    fn disconnect_scroll_signals(st: &mut FindState) {
        if let Some(src) = st.scroll_refresh_source.take() {
            src.remove();
        }
        for (adj_weak, handler_id) in st.scroll_handlers.drain(..) {
            if let Some(adj) = adj_weak.upgrade() {
                adj.disconnect(handler_id);
            }
        }
    }

    fn attach_scroll_listener(
        inner: &Rc<FindBarInner>,
        st: &mut FindState,
        adj: &gtk4::Adjustment,
    ) {
        let weak = Rc::downgrade(inner);
        let handler_id = adj.connect_value_changed(move |_| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            if !inner.bar.is_search_mode() {
                return;
            }
            let mut st = inner.state.borrow_mut();
            if st.matches.is_empty() || st.scroll_refresh_source.is_some() {
                return;
            }
            let weak_idle = Rc::downgrade(&inner);
            st.scroll_refresh_source = Some(glib::idle_add_local_once(move || {
                let Some(inner) = weak_idle.upgrade() else {
                    return;
                };
                inner.state.borrow_mut().scroll_refresh_source = None;
                if inner.bar.is_search_mode() {
                    Self::refresh_highlights_for_viewport(&inner);
                }
            }));
        });
        let adj_weak = glib::WeakRef::new();
        adj_weak.set(Some(adj));
        st.scroll_handlers.push((adj_weak, handler_id));
    }

    fn refresh_highlights_for_viewport(inner: &Rc<FindBarInner>) {
        let (targets, matches, current) = {
            let st = inner.state.borrow();
            if st.matches.is_empty() {
                return;
            }
            (st.targets.clone(), st.matches.clone(), st.current)
        };
        Self::apply_highlights(inner, &targets, &matches, current);
    }

    fn schedule_recompute(inner: &Rc<FindBarInner>, keep_current: bool, scroll: bool) {
        if let Some(old) = inner.state.borrow_mut().debounce_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::timeout_add_local_once(Duration::from_millis(90), move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            inner.state.borrow_mut().debounce_source = None;
            if inner.bar.is_search_mode() {
                // 被动缓冲变动仅刷新匹配高亮，禁止强行打断正在进行空闲写回的原位编辑器。
                Self::recompute_inner(&inner, None, keep_current, scroll, false);
            }
        });
        inner.state.borrow_mut().debounce_source = Some(src);
    }

    pub fn open(&self, editable: bool) {
        let allow_replace = {
            let st = self.inner.state.borrow();
            let view_editable = st
                .targets
                .first()
                .and_then(|t| t.view.upgrade())
                .is_some_and(|v| v.is_editable());
            editable && st.editable && view_editable
        };
        self.inner.replace_box.set_visible(allow_replace);
        self.inner.bar.set_search_mode(true);
        self.inner.entry.grab_focus();
        self.inner.entry.select_region(0, -1);
        Self::recompute(&self.inner, true, false);
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn close(&self) {
        Self::close_impl(&self.inner);
    }

    pub fn is_open(&self) -> bool {
        self.inner.bar.is_search_mode()
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn set_query(&self, query: &str) {
        self.inner.entry.set_text(query);
        self.inner.state.borrow_mut().query = query.to_string();
        Self::recompute(&self.inner, true, true);
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn set_replacement(&self, text: &str) {
        self.inner.replace_entry.set_text(text);
    }

    /// 重载后查找条打开时按当前新缓冲重新计算匹配并刷新高亮，但不抢走当前视口滚动位置。
    pub fn refresh_highlights(&self) {
        if self.inner.bar.is_search_mode() {
            Self::recompute_inner(&self.inner, None, true, false, false);
        }
    }

    /// 表面重建或模式切换后若查找条仍处于打开状态，重算高亮但不抢走滚动锚点。
    pub fn recompute_if_open(&self) {
        if self.inner.bar.is_search_mode() {
            Self::recompute_inner(&self.inner, None, true, false, false);
        }
    }

    #[cfg(feature = "automation")]
    pub fn stats(&self) -> FindStats {
        let st = self.inner.state.borrow();
        FindStats {
            open: self.inner.bar.is_search_mode(),
            matches: st.matches.len(),
            current: st.current,
            current_segment: st.matches.get(st.current).map(|m| m.target_idx),
            segments: st.targets.len(),
            editable: st.editable,
            replaced: st.replaced,
            searches: st.searches,
        }
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn next(&self) {
        Self::next_impl(&self.inner);
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn replace_current(&self) {
        Self::replace_current_impl(&self.inner);
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn replace_all(&self) {
        Self::replace_all_impl(&self.inner);
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn searches_count_for_test(&self) -> u32 {
        self.inner.state.borrow().searches
    }

    pub fn teardown(&self) {
        let old_targets = {
            let mut st = self.inner.state.borrow_mut();
            Self::disconnect_buffer_signal(&mut st);
            Self::disconnect_scroll_signals(&mut st);
            if let Some(src) = st.debounce_source.take() {
                src.remove();
            }
            st.scrolled.set(None);
            st.content_box.set(None);
            st.on_reveal_match = None;
            st.on_before_mutate = None;
            st.edit_navigation = None;
            st.restore_focus = None;
            st.matches_valid = false;
            st.applied_windows.clear();
            st.applied_current = None;
            st.matches.clear();
            std::mem::take(&mut st.targets)
        };
        Self::clear_target_highlights(&old_targets);
    }

    fn close_impl(inner: &Rc<FindBarInner>) {
        inner.bar.set_search_mode(false);
    }

    fn next_impl(inner: &Rc<FindBarInner>) {
        Self::navigate(inner, true);
    }

    fn prev_impl(inner: &Rc<FindBarInner>) {
        Self::navigate(inner, false);
    }

    fn navigate(inner: &Rc<FindBarInner>, forward: bool) {
        let pending = inner.state.borrow_mut().debounce_source.take();
        let is_pending = pending.is_some();
        if let Some(source) = pending {
            source.remove();
        }
        // 先触发内联编辑器的待提交同步（若有改动会推进 buffer_change_gen 使缓存自动失效）。
        Self::invoke_on_before_mutate(inner);
        let entry_query = inner.entry.text().to_string();
        let cache_valid = {
            let st = inner.state.borrow();
            st.matches_valid
                && !is_pending
                && st.matches_query == entry_query
                && st.matches_buffer_gen == st.buffer_change_gen
                && st.matches_targets_gen == st.targets_gen
        };
        if !cache_valid {
            Self::recompute_inner(inner, None, true, false, false);
        }
        {
            let mut st = inner.state.borrow_mut();
            let len = st.matches.len();
            if len == 0 {
                return;
            }
            st.current = if is_pending && forward {
                0
            } else if forward {
                (st.current + 1) % len
            } else {
                (st.current + len - 1) % len
            };
            inner
                .status
                .set_label(&format!("{}/{}", st.current + 1, len));
        }
        Self::refresh_view(inner, true);
    }

    fn buffer_range_matches(
        buffer: &gtk4::TextBuffer,
        start: usize,
        end: usize,
        query: &str,
    ) -> bool {
        if query.is_empty() || start >= end {
            return false;
        }
        let char_len = buffer.char_count() as usize;
        if end > char_len {
            return false;
        }
        let s = buffer.iter_at_offset(start as i32);
        let e = buffer.iter_at_offset(end as i32);
        buffer
            .text(&s, &e, true)
            .as_str()
            .eq_ignore_ascii_case(query)
    }

    fn replace_current_impl(inner: &Rc<FindBarInner>) {
        let entry_query = inner.entry.text().to_string();
        if entry_query.is_empty() {
            return;
        }
        let change_gen_before = inner.state.borrow().buffer_change_gen;
        Self::invoke_on_before_mutate(inner);
        let flushed_changed = inner.state.borrow().buffer_change_gen != change_gen_before;
        let needs_recompute = {
            let st = inner.state.borrow();
            if !st.editable {
                return;
            }
            let view_editable = st
                .targets
                .first()
                .and_then(|t| t.view.upgrade())
                .is_some_and(|v| v.is_editable());
            if !view_editable {
                return;
            }
            if st.query != entry_query || st.matches.is_empty() || flushed_changed {
                true
            } else if let Some(&m) = st.matches.get(st.current)
                && let Some(buffer) = st
                    .targets
                    .get(m.target_idx)
                    .and_then(|t| t.buffer.upgrade())
            {
                !Self::buffer_range_matches(&buffer, m.start, m.end, &entry_query)
            } else {
                true
            }
        };
        if needs_recompute {
            Self::recompute(inner, true, false);
        }
        let (buffer, m) = {
            let st = inner.state.borrow();
            if !st.editable {
                return;
            }
            let Some(&m) = st.matches.get(st.current) else {
                return;
            };
            let Some(target) = st.targets.get(m.target_idx) else {
                return;
            };
            let (Some(view), Some(buffer)) = (target.view.upgrade(), target.buffer.upgrade())
            else {
                return;
            };
            if !view.is_editable()
                || !Self::buffer_range_matches(&buffer, m.start, m.end, &entry_query)
            {
                return;
            }
            (buffer, m)
        };
        let replacement = inner.replace_entry.text().to_string();
        let next_search_start = m.start.saturating_add(replacement.chars().count());
        buffer.begin_user_action();
        {
            let mut s = buffer.iter_at_offset(m.start as i32);
            let mut e = buffer.iter_at_offset(m.end as i32);
            buffer.delete(&mut s, &mut e);
            buffer.insert(&mut buffer.iter_at_offset(m.start as i32), &replacement);
        }
        buffer.end_user_action();
        inner.state.borrow_mut().replaced += 1;
        Self::recompute_with_selection(inner, Some((m.target_idx, next_search_start)), true, true);
        inner.entry.grab_focus();
    }

    fn replace_all_impl(inner: &Rc<FindBarInner>) {
        let entry_query = inner.entry.text().to_string();
        if entry_query.is_empty() {
            return;
        }
        Self::invoke_on_before_mutate(inner);
        let (buffer, replacement) = {
            let st = inner.state.borrow();
            if !st.editable {
                return;
            }
            let Some(target) = st.targets.first() else {
                return;
            };
            let (Some(view), Some(buffer)) = (target.view.upgrade(), target.buffer.upgrade())
            else {
                return;
            };
            if !view.is_editable() {
                return;
            }
            (buffer, inner.replace_entry.text().to_string())
        };
        // 实时全量扫描当前可编辑缓冲，不受可视高亮上限截断，也不依赖过期 90ms 缓存。
        let text = buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .to_string();
        let ranges = find_char_ranges(&text, &entry_query, usize::MAX);
        if ranges.is_empty() {
            Self::recompute(inner, true, false);
            return;
        }
        let start_all = buffer.start_iter();
        let end_all = buffer.end_iter();
        buffer.remove_tag_by_name("find_match", &start_all, &end_all);
        buffer.remove_tag_by_name("find_current", &start_all, &end_all);
        // F41：合并为最小覆盖区间 `[first_start, last_end]` 的单次 delete+insert，
        // 将大文档全量替换由 O(M*N) 降为 O(N)，并保持 DocumentSession 同步与单步撤销语义不变。
        let (span_start, span_end, replaced_span) =
            build_batch_replaced_span(&text, &ranges, &replacement);
        buffer.begin_user_action();
        let mut s = buffer.iter_at_offset(span_start as i32);
        let mut e = buffer.iter_at_offset(span_end as i32);
        buffer.delete(&mut s, &mut e);
        if !replaced_span.is_empty() {
            buffer.insert(&mut s, &replaced_span);
        }
        buffer.end_user_action();
        inner.state.borrow_mut().replaced += ranges.len() as u32;
        Self::recompute(inner, true, false);
    }

    fn recompute(inner: &Rc<FindBarInner>, keep_current: bool, scroll: bool) {
        Self::recompute_inner(inner, None, keep_current, scroll, true);
    }

    fn recompute_with_selection(
        inner: &Rc<FindBarInner>,
        advance_after: Option<(usize, usize)>,
        keep_current: bool,
        scroll: bool,
    ) {
        Self::recompute_inner(inner, advance_after, keep_current, scroll, true);
    }

    fn recompute_inner(
        inner: &Rc<FindBarInner>,
        advance_after: Option<(usize, usize)>,
        keep_current: bool,
        scroll: bool,
        flush_before: bool,
    ) {
        if flush_before {
            Self::invoke_on_before_mutate(inner);
        }
        let (buffers, query, keep, buf_gen_snap, targets_gen_snap) = {
            let st = inner.state.borrow();
            let buffers: Vec<(usize, gtk4::TextBuffer)> = st
                .targets
                .iter()
                .enumerate()
                .filter_map(|(idx, t)| t.buffer.upgrade().map(|buf| (idx, buf)))
                .collect();
            (
                buffers,
                inner.entry.text().to_string(),
                if keep_current { st.current } else { 0 },
                st.buffer_change_gen,
                st.targets_gen,
            )
        };
        if buffers.is_empty() {
            return;
        }
        let mut matches = Vec::new();
        if !query.is_empty() {
            for (target_idx, buffer) in buffers {
                let remaining = MAX_HIGHLIGHTS.saturating_sub(matches.len());
                if remaining == 0 {
                    break;
                }
                let text = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                for (start, end) in find_char_ranges(&text, &query, remaining) {
                    matches.push(FindMatch {
                        target_idx,
                        start,
                        end,
                    });
                }
            }
        }
        let (matches_len, current_idx, is_empty_query) = {
            let mut st = inner.state.borrow_mut();
            st.matches = matches;
            st.query = query.clone();
            st.searches += 1;
            st.matches_valid = true;
            st.matches_query = query;
            st.matches_buffer_gen = buf_gen_snap;
            st.matches_targets_gen = targets_gen_snap;
            st.applied_windows.clear();
            st.applied_current = None;
            if !st.matches.is_empty() {
                st.current = if let Some((target_idx, min_start)) = advance_after {
                    st.matches
                        .iter()
                        .position(|m| {
                            m.target_idx > target_idx
                                || (m.target_idx == target_idx && m.start >= min_start)
                        })
                        .unwrap_or(0)
                } else {
                    keep.min(st.matches.len() - 1)
                };
            } else {
                st.current = 0;
            }
            (st.matches.len(), st.current, st.query.is_empty())
        };
        Self::refresh_view(inner, scroll);
        if matches_len == 0 && flush_before && !scroll {
            let reveal = inner.state.borrow().on_reveal_match.clone();
            if let Some(reveal) = reveal {
                reveal(None);
            }
        }
        if matches_len == 0 {
            inner.status.set_label(if is_empty_query {
                ""
            } else {
                crate::i18n::tr(crate::i18n::Key::FindNoMatches)
            });
        } else {
            inner
                .status
                .set_label(&format!("{}/{}", current_idx + 1, matches_len));
        }
    }

    fn refresh_view(inner: &Rc<FindBarInner>, scroll: bool) {
        let (targets, matches, current, scrolled, content_box, reveal, edit_navigation) = {
            let st = inner.state.borrow();
            (
                st.targets.clone(),
                st.matches.clone(),
                st.current,
                st.scrolled.upgrade(),
                st.content_box.upgrade(),
                st.on_reveal_match.clone(),
                st.edit_navigation.clone(),
            )
        };
        if matches.is_empty() {
            Self::apply_highlights(inner, &targets, &matches, current);
            if scroll
                && scrolled.is_none()
                && let Some(cb) = reveal
            {
                cb(None);
            }
            return;
        }
        if scroll
            && let Some(m) = matches.get(current)
            && let Some(target) = targets.get(m.target_idx)
            && let (Some(view), Some(buffer)) = (target.view.upgrade(), target.buffer.upgrade())
        {
            if scrolled.is_none()
                && let Some(cb) = reveal
            {
                cb(Some((m.start, m.end)));
            }
            let mut iter = buffer.iter_at_offset(m.start as i32);
            if let (Some(scrolled), Some(content_box)) = (scrolled, content_box) {
                let rect = view.iter_location(&iter);
                let (wx, wy) =
                    view.buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
                if let Some(pt) =
                    view.compute_point(&content_box, &graphene::Point::new(wx as f32, wy as f32))
                {
                    let adj = scrolled.vadjustment();
                    let target_y = (f64::from(pt.y()) - adj.page_size() * 0.3).max(0.0);
                    let max_y = (adj.upper() - adj.page_size()).max(0.0);
                    adj.set_value(target_y.min(max_y));
                }
            } else if let Some(navigate) = edit_navigation {
                navigate(m.start);
            } else {
                view.scroll_to_iter(&mut iter, 0.2, true, 0.0, 0.3);
            }
        }
        Self::apply_highlights(inner, &targets, &matches, current);
    }

    fn viewport_highlight_window(
        view: &gtk4::TextView,
        buffer: &gtk4::TextBuffer,
        matches_len: usize,
        current_in_target: Option<FindMatch>,
    ) -> Option<(usize, usize)> {
        let total = buffer.char_count().max(0) as usize;
        if total == 0 {
            return None;
        }
        let vis = view.visible_rect();
        if vis.height() > 0 {
            let pad = vis.height();
            let y0 = vis.y().saturating_sub(pad).max(0);
            let y1 = vis.y().saturating_add(vis.height()).saturating_add(pad);
            let (start_it, _) = view.line_at_y(y0);
            let (mut end_it, _) = view.line_at_y(y1);
            if !end_it.ends_line() {
                end_it.forward_to_line_end();
            }
            let ws = (start_it.offset().max(0) as usize).min(total);
            let we = (end_it.offset().max(0) as usize).min(total).max(ws);
            return Some((ws, we));
        }
        // 未映射的小缓冲区保持全量兼容单测；大缓冲区或大量命中严格限窗，避免全缓冲 O(M) 贴标签。
        if total <= 64 * 1024 && matches_len <= 256 {
            return Some((0, total));
        }
        current_in_target.map(|m| {
            (
                m.start.saturating_sub(2048),
                m.end.saturating_add(2048).min(total),
            )
        })
    }

    fn apply_highlights(
        inner: &Rc<FindBarInner>,
        targets: &[FindTarget],
        matches: &[FindMatch],
        current: usize,
    ) {
        let (prev_windows, prev_current) = {
            let mut st = inner.state.borrow_mut();
            (
                std::mem::take(&mut st.applied_windows),
                st.applied_current.take(),
            )
        };
        let had_prev_tracking = prev_windows.len() == targets.len();
        let mut next_windows = vec![None; targets.len()];
        let current_match = matches.get(current).copied();

        if let Some((pt, ps, pe)) = prev_current
            && let Some(buf) = targets.get(pt).and_then(|t| t.buffer.upgrade())
        {
            let total = buf.char_count().max(0) as usize;
            let s = buf.iter_at_offset(ps.min(total) as i32);
            let e = buf.iter_at_offset(pe.min(total) as i32);
            buf.remove_tag_by_name("find_current", &s, &e);
        }

        for (target_idx, target) in targets.iter().enumerate() {
            let Some(buffer) = target.buffer.upgrade() else {
                continue;
            };
            let total = buffer.char_count().max(0) as usize;
            // 纯 TextTag 操作本身不进入 GTK 原生撤销历史，切勿调用 begin_irreversible_action。
            if had_prev_tracking {
                if let Some((ps, pe)) = prev_windows[target_idx] {
                    let s = buffer.iter_at_offset(ps.min(total) as i32);
                    let e = buffer.iter_at_offset(pe.min(total) as i32);
                    buffer.remove_tag_by_name("find_match", &s, &e);
                    buffer.remove_tag_by_name("find_current", &s, &e);
                }
            } else {
                let start = buffer.start_iter();
                let end = buffer.end_iter();
                buffer.remove_tag_by_name("find_match", &start, &end);
                buffer.remove_tag_by_name("find_current", &start, &end);
            }

            if matches.is_empty() {
                continue;
            }
            let target_start = matches.partition_point(|m| m.target_idx < target_idx);
            let target_end = matches.partition_point(|m| m.target_idx <= target_idx);
            if target_start >= target_end {
                continue;
            }
            let target_matches = &matches[target_start..target_end];
            let current_in_target = current_match.filter(|m| m.target_idx == target_idx);
            let window = target.view.upgrade().and_then(|view| {
                Self::viewport_highlight_window(&view, &buffer, matches.len(), current_in_target)
            });

            if let Some((ws, we)) = window {
                next_windows[target_idx] = Some((ws, we));
                let lo = target_matches.partition_point(|m| m.end <= ws);
                for (offset, m) in target_matches[lo..].iter().enumerate() {
                    if m.start > we {
                        break;
                    }
                    let global_idx = target_start + lo + offset;
                    let s = buffer.iter_at_offset(m.start.min(total) as i32);
                    let e = buffer.iter_at_offset(m.end.min(total) as i32);
                    if global_idx == current {
                        buffer.apply_tag_by_name("find_current", &s, &e);
                    } else {
                        buffer.apply_tag_by_name("find_match", &s, &e);
                    }
                }
            }

            if let Some(m) = current_in_target {
                let s = buffer.iter_at_offset(m.start.min(total) as i32);
                let e = buffer.iter_at_offset(m.end.min(total) as i32);
                buffer.apply_tag_by_name("find_current", &s, &e);
            }
        }

        {
            let mut st = inner.state.borrow_mut();
            st.applied_windows = next_windows;
            st.applied_current = current_match.map(|m| (m.target_idx, m.start, m.end));
        }
        if !matches.is_empty() {
            inner
                .status
                .set_label(&format!("{}/{}", current + 1, matches.len()));
        }
    }
}

/// 将有序不重叠字符命中区间 `ranges` 合并为最小覆盖区间 `[span_start, span_end]` 及其替换后文本，
/// 单次线性扫描 O(N) 完成，供 `Replace All` 以一次 `delete + insert` 原子写入。
fn build_batch_replaced_span(
    text: &str,
    ranges: &[(usize, usize)],
    replacement: &str,
) -> (usize, usize, String) {
    let Some(&(span_start, _)) = ranges.first() else {
        return (0, 0, String::new());
    };
    let span_end = ranges.last().map_or(span_start, |&(_, e)| e);
    let mut out = String::with_capacity(
        text.len()
            .saturating_add(replacement.len().saturating_mul(ranges.len())),
    );
    let mut range_idx = 0usize;
    let mut copy_from_byte: Option<usize> = None;

    for (char_idx, (byte_idx, _)) in text.char_indices().enumerate() {
        if char_idx >= span_end {
            if let Some(start_b) = copy_from_byte.take() {
                out.push_str(&text[start_b..byte_idx]);
            }
            return (span_start, span_end, out);
        }
        if char_idx >= span_start {
            while range_idx < ranges.len() && char_idx >= ranges[range_idx].1 {
                range_idx += 1;
            }
            if range_idx < ranges.len() && char_idx >= ranges[range_idx].0 {
                if let Some(start_b) = copy_from_byte.take() {
                    out.push_str(&text[start_b..byte_idx]);
                }
                if char_idx == ranges[range_idx].0 {
                    out.push_str(replacement);
                }
            } else if copy_from_byte.is_none() {
                copy_from_byte = Some(byte_idx);
            }
        }
    }
    if let Some(start_b) = copy_from_byte.take() {
        out.push_str(&text[start_b..]);
    }
    (span_start, span_end, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_bar_drops_without_reference_cycle() {
        crate::platform::style::run_on_gtk_test_thread(
            "find_bar_drops_without_reference_cycle",
            || {
                let find = FindBar::new();
                let weak = Rc::downgrade(&find.inner);
                assert_eq!(weak.strong_count(), 1);
                find.teardown();
                drop(find);
                assert_eq!(weak.strong_count(), 0);
            },
        );
    }

    #[test]
    fn f14_edit_does_not_steal_scroll_rebind_clears_tags_and_replace_all_uncapped() {
        crate::platform::style::run_on_gtk_test_thread(
            "f14_edit_does_not_steal_scroll_rebind_clears_tags_and_replace_all_uncapped",
            || {
                let table = crate::platform::style::create_edit_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                buffer.set_enable_undo(true);
                let mut lines = String::from("NEEDLE at line 0\n");
                for i in 1..140 {
                    lines.push_str(&format!("filler line {i:03} content here\n"));
                }
                buffer.set_text(&lines);
                let view = gtk4::TextView::with_buffer(&buffer);
                view.set_editable(true);
                let scrolled = gtk4::ScrolledWindow::builder().child(&view).build();
                let find = FindBar::new();
                let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                root_box.append(find.root());
                root_box.append(&scrolled);
                scrolled.set_vexpand(true);
                let win = gtk4::Window::builder()
                    .default_width(520)
                    .default_height(220)
                    .child(&root_box)
                    .build();
                win.present();

                let ctx = glib::MainContext::default();
                let ready = std::time::Instant::now() + Duration::from_millis(500);
                while std::time::Instant::now() < ready {
                    ctx.iteration(false);
                    if scrolled.vadjustment().upper() > scrolled.vadjustment().page_size() + 200.0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }

                // 1. 打开查找定位第 1 行后手动滚到底部编辑：90ms 重算绝不把视口拉回顶部
                find.bind(&view, &buffer, true);
                find.open(true);
                find.set_query("NEEDLE");
                while ctx.pending() {
                    ctx.iteration(false);
                }
                let adj = scrolled.vadjustment();
                let bottom = (adj.upper() - adj.page_size()).max(0.0);
                adj.set_value(bottom);
                while ctx.pending() {
                    ctx.iteration(false);
                }
                let scroll_at_bottom = adj.value();
                assert!(scroll_at_bottom > 100.0, "should be scrolled near bottom");

                // 在文末新增同 query 匹配，等待 90ms 重算完成
                let mut end = buffer.end_iter();
                buffer.insert(&mut end, "bottom edit NEEDLE\n");
                let wait_recompute = std::time::Instant::now() + Duration::from_millis(200);
                while std::time::Instant::now() < wait_recompute {
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(
                    adj.value() >= scroll_at_bottom - 40.0,
                    "background recompute on edit must not jump viewport back to top match (before={scroll_at_bottom}, after={})",
                    adj.value()
                );
                assert_eq!(find.inner.state.borrow().matches.len(), 2);

                // 2. 90ms 重算前文末追加的新匹配，立即 replace_all 也必须全量替换不漏项
                let mut end = buffer.end_iter();
                buffer.insert(&mut end, "tail NEEDLE immediate");
                find.set_replacement("DONE");
                find.replace_all();
                let after_immediate = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert!(!after_immediate.contains("NEEDLE"));
                assert_eq!(after_immediate.matches("DONE").count(), 3);

                // 3. 超过 MAX_HIGHLIGHTS（4000）的匹配量：replace_all 仍全量替换且支持一步撤销
                let total = MAX_HIGHLIGHTS + 25;
                let mut many = String::with_capacity(total * 5);
                for i in 0..total {
                    many.push_str("tok");
                    many.push(if i % 10 == 9 { '\n' } else { ' ' });
                }
                buffer.set_text(&many);
                find.set_query("tok");
                find.set_replacement("ok");
                find.replace_all();
                let after_many = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert_eq!(after_many.matches("tok").count(), 0);
                assert_eq!(after_many.matches("ok").count(), total);
                buffer.undo();
                let after_undo = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert_eq!(after_undo.matches("tok").count(), total);

                // 4. 只读视图禁止替换
                view.set_editable(false);
                find.set_query("tok");
                find.set_replacement("BLOCKED");
                find.replace_current();
                find.replace_all();
                let after_ro = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert_eq!(after_ro.matches("BLOCKED").count(), 0);
                assert_eq!(after_ro.matches("tok").count(), total);

                // 5. 重绑或解绑必须清理旧缓冲区全部查找标签
                let find_match_tag = table.lookup("find_match").unwrap();
                let find_cur_tag = table.lookup("find_current").unwrap();
                let has_any_find_tag = |buf: &gtk4::TextBuffer| {
                    let mut it = buf.start_iter();
                    loop {
                        if it.has_tag(&find_match_tag) || it.has_tag(&find_cur_tag) {
                            return true;
                        }
                        if !it.forward_to_tag_toggle(None::<&gtk4::TextTag>) {
                            return false;
                        }
                    }
                };
                assert!(has_any_find_tag(&buffer));
                find.unbind_and_clear();
                assert!(
                    !has_any_find_tag(&buffer),
                    "unbind_and_clear must remove old find tags"
                );
                assert!(!find.has_targets());

                find.teardown();
                win.close();
                while ctx.pending() {
                    ctx.iteration(false);
                }
            },
        );
    }

    #[test]
    fn l17a_f15_before_mutate_hook_fires_synchronously_before_query_and_replace() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l17a_f15_before_mutate_hook_fires_synchronously_before_query_and_replace",
            || {
                let table = crate::platform::style::create_edit_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                buffer.set_text("old cell text");
                let view = gtk4::TextView::with_buffer(&buffer);
                view.set_editable(true);

                let find = FindBar::new();
                find.bind(&view, &buffer, true);

                let pending_draft: Rc<RefCell<Option<&'static str>>> =
                    Rc::new(RefCell::new(Some("draft_needle")));
                let calls = Rc::new(Cell::new(0u32));
                {
                    let buf_cb = buffer.clone();
                    let draft_cb = Rc::clone(&pending_draft);
                    let calls_cb = Rc::clone(&calls);
                    find.set_on_before_mutate(Some(Rc::new(move || {
                        calls_cb.set(calls_cb.get() + 1);
                        if let Some(text) = draft_cb.borrow_mut().take() {
                            let mut end = buf_cb.end_iter();
                            buf_cb.insert(&mut end, " ");
                            buf_cb.insert(&mut end, text);
                        }
                    })));
                }

                // 1. 进入查询（open / set_query -> recompute）前同步触发钩子，立即搜到刚冲刷的草稿
                find.open(true);
                assert!(calls.get() >= 1);
                assert!(
                    buffer
                        .text(&buffer.start_iter(), &buffer.end_iter(), true)
                        .contains("draft_needle")
                );
                find.set_query("draft_needle");
                assert_eq!(find.inner.state.borrow().matches.len(), 1);

                // 2. replace_current 前同步触发钩子并替换最新冲刷的草稿
                *pending_draft.borrow_mut() = Some("replace_me");
                find.inner.entry.set_text("replace_me");
                find.set_replacement("REPLACED_ONE");
                let before_one = calls.get();
                find.replace_current();
                assert!(calls.get() > before_one);
                let after_one = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert!(after_one.contains("REPLACED_ONE"));
                assert!(!after_one.contains("replace_me"));

                // 3. replace_all 前同步触发钩子并全量替换新冲刷内容
                *pending_draft.borrow_mut() = Some("all_tok all_tok");
                find.inner.entry.set_text("all_tok");
                find.set_replacement("ALL_DONE");
                let before_all = calls.get();
                find.replace_all();
                assert!(calls.get() > before_all);
                let after_all = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert_eq!(after_all.matches("ALL_DONE").count(), 2);
                assert!(!after_all.contains("all_tok"));

                find.teardown();
            },
        );
    }

    #[test]
    fn l17a_f16_findbar_four_state_machine_fixes() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l17a_f16_findbar_four_state_machine_fixes",
            || {
                let table = crate::platform::style::create_edit_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                buffer.set_text("foo bar foo");
                let view = gtk4::TextView::with_buffer(&buffer);
                view.set_editable(true);

                let find = FindBar::new();
                type RevealLog = Rc<RefCell<Vec<Option<(usize, usize)>>>>;
                let reveals: RevealLog = Rc::new(RefCell::new(Vec::new()));
                {
                    let rev_cb = Rc::clone(&reveals);
                    find.set_on_reveal_match(move |span| {
                        rev_cb.borrow_mut().push(span);
                    });
                }
                find.bind(&view, &buffer, true);

                let find_match_tag = table.lookup("find_match").unwrap();
                let find_cur_tag = table.lookup("find_current").unwrap();
                let has_any_find_tag = |buf: &gtk4::TextBuffer| {
                    let mut it = buf.start_iter();
                    loop {
                        if it.has_tag(&find_match_tag) || it.has_tag(&find_cur_tag) {
                            return true;
                        }
                        if !it.forward_to_tag_toggle(None::<&gtk4::TextTag>) {
                            return false;
                        }
                    }
                };

                // 1. F16(1)：关闭查找条立即清高亮并取消 90ms 定时器，关栏后定时器不再回写高亮
                find.open(true);
                find.set_query("foo");
                assert!(has_any_find_tag(&buffer));
                // 触发 90ms 防抖并在到期前立即关栏
                find.inner.entry.set_text("bar");
                find.close();
                assert!(
                    !has_any_find_tag(&buffer),
                    "closing FindBar must immediately clear find_match/find_current tags"
                );
                reveals.borrow_mut().clear();
                let ctx = glib::MainContext::default();
                let deadline = std::time::Instant::now() + Duration::from_millis(160);
                while std::time::Instant::now() < deadline {
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(
                    !has_any_find_tag(&buffer),
                    "debounced timer must not re-apply highlights after FindBar closed"
                );
                assert!(
                    reveals.borrow().is_empty(),
                    "debounced timer must not invoke reveal after FindBar closed"
                );

                // 2. F16(2)："foo" -> "foobar" 替换推进至 m.start + replacement.chars().count()，杜绝自匹配死循环
                find.open(true);
                find.set_query("foo");
                find.set_replacement("foobar");
                find.replace_current();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "foobar bar foo"
                );
                // 当前应前进到第 2 个 "foo"（下标 1），绝不卡在刚生成的 "foobar" 头部
                assert_eq!(find.inner.state.borrow().current, 1);
                find.replace_current();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "foobar bar foobar"
                );
                // 空 matches 且 st.query == entry_query 时仍应重算并成功替换
                find.inner.state.borrow_mut().matches.clear();
                find.set_replacement("baz");
                find.replace_current();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    "bazbar bar foobar"
                );

                // 3. F16(3)：replace_all 清零匹配后即使 scroll=false 也必须调用 reveal(None) 复折行
                buffer.set_text("alpha beta alpha");
                find.set_query("alpha");
                find.set_replacement("gamma");
                reveals.borrow_mut().clear();
                find.replace_all();
                assert_eq!(
                    reveals.borrow().last().copied(),
                    Some(None),
                    "replace_all clearing all matches must call reveal(None)"
                );

                // 4. F16(4)：重载文档后 refresh_highlights 按新缓冲重算，绝不把旧偏移错贴到新文本
                buffer.set_text("0123456789 target_word end");
                find.set_query("target_word");
                assert_eq!(find.inner.state.borrow().matches.len(), 1);
                assert_eq!(find.inner.state.borrow().matches[0].start, 11);
                buffer.set_text("target_word moved to start");
                find.refresh_highlights();
                assert_eq!(find.inner.state.borrow().matches.len(), 1);
                assert_eq!(find.inner.state.borrow().matches[0].start, 0);
                assert!(buffer.start_iter().has_tag(&find_cur_tag));
                assert!(
                    !buffer.iter_at_offset(11).has_tag(&find_cur_tag),
                    "stale pre-reload offset must not stay highlighted"
                );

                find.teardown();
            },
        );
    }

    #[test]
    fn l18_f41_replace_all_batch_single_mutation_and_undo() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l18_f41_replace_all_batch_single_mutation_and_undo",
            || {
                let table = crate::platform::style::create_edit_tag_table();
                let buffer = gtk4::TextBuffer::new(Some(&table));
                buffer.set_enable_undo(true);
                let mut original = String::with_capacity(64 * 1024);
                original.push_str("前缀保留\n");
                for i in 0..1500 {
                    original.push_str(&format!("第{i}行 needle_tok 中间内容\n"));
                }
                original.push_str("尾部保留");
                buffer.set_text(&original);

                let view = gtk4::TextView::with_buffer(&buffer);
                view.set_editable(true);

                let delete_calls = Rc::new(Cell::new(0u32));
                let insert_calls = Rc::new(Cell::new(0u32));
                {
                    let dc = Rc::clone(&delete_calls);
                    buffer.connect_delete_range(move |_, _, _| {
                        dc.set(dc.get() + 1);
                    });
                    let ic = Rc::clone(&insert_calls);
                    buffer.connect_insert_text(move |_, _, _| {
                        ic.set(ic.get() + 1);
                    });
                }

                let find = FindBar::new();
                find.bind(&view, &buffer, true);
                find.open(true);
                find.set_query("needle_tok");
                find.set_replacement("REPLACED_TOK");

                let started = std::time::Instant::now();
                find.replace_all();
                let elapsed = started.elapsed();

                assert_eq!(
                    delete_calls.get(),
                    1,
                    "F41：Replace All 应合并为单次 delete_range 信号而非逐命中 M 次"
                );
                assert_eq!(
                    insert_calls.get(),
                    1,
                    "F41：Replace All 应合并为单次 insert_text 信号而非逐命中 M 次"
                );
                let replaced = buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .to_string();
                assert_eq!(replaced.matches("REPLACED_TOK").count(), 1500);
                assert!(!replaced.contains("needle_tok"));
                assert!(replaced.starts_with("前缀保留\n"));
                assert!(replaced.ends_with("尾部保留"));
                assert!(
                    elapsed < Duration::from_secs(2),
                    "1500 次批量替换耗时不应退化: {elapsed:?}"
                );

                // 单步原生 Undo/Redo 必须完整还原/重放全部 1500 处替换
                assert!(buffer.can_undo());
                buffer.undo();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    original,
                    "单步 Undo 必须完整还原 Replace All"
                );
                assert!(buffer.can_redo());
                buffer.redo();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), true),
                    replaced,
                    "单步 Redo 必须完整重放 Replace All"
                );

                find.teardown();
                eprintln!(
                    "PASS [non-skipped]: l18_f41_replace_all_batch_single_mutation_and_undo (1500 matches in {:?})",
                    elapsed
                );
            },
        );
    }
}
