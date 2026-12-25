// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑模式第 1 阶段按行实时预览控制器：
//! - 复用内核 `SourceStyleRun` 掩码，零改底层 `edit_buffer`、零插 `TextChildAnchor`、零污染撤销栈；
//! - 切行采用对称差集 O(1) 局部更新，`Ctrl+A` / 大选区采用单次区间 `remove_tag` 快路径；
//! - 仅对白名单语法施加 `live_hidden` / `live_masked`，严禁一刀切隐藏 `mask & 1`；
//! - 全程仅持有控件 `WeakRef`，确保关闭标签页时零引用循环。

use crate::core::task_toggle_at;
use crate::editor::live_preview_math::{
    EditInlineMathItem, changed_inline_math_spans, compute_math_slot_width_px,
    compute_math_vpad_params, get_or_create_math_vpad_tag, get_or_create_math_w_tag,
    inline_math_for_line, measure_dollar_and_baseline, quantize_math_extra_px,
    remove_pooled_math_tags_on_range, shift_inline_math_for_delete, shift_inline_math_for_insert,
};
#[cfg(test)]
use crate::editor::live_preview_overlay::cached_callout_cards_for_test;
use crate::editor::live_preview_overlay::{
    CachedOverlayGeometry, draw_live_preview_overlay_cached, sample_live_preview_overlay_cache,
};
use crate::editor::viewport_anchor::EditViewportAnchor;
use crate::platform::source_styles::MASK_CALLOUT_BLOCK;
use crate::platform::style::shift_applied_runs_for_delete;
use crate::platform::typography::{
    BASE_FONT_SIZE, ListMarkerKind, MonotonicListStack, ParsedListLine, apply_edit_tab_stops,
    apply_tag_table_typography, bullet_slot_letter_spacing_pango, edit_list_extra_left_margin,
    edit_task_checked_letter_spacing_pango, edit_task_unchecked_letter_spacing_pango,
    inspect_line_quote_and_indent, measure_prefix_width_px_with_spacing, parse_list_line,
    quantize_edit_hang_px, sync_first_line_no_top_pad, unified_list_above_px,
    unified_prose_above_px,
};
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

pub(crate) const MASK_MARKER: u32 = 1;
pub(crate) const MASK_STRONG: u32 = 2;
pub(crate) const MASK_EMPHASIS: u32 = 4;
pub(crate) const MASK_STRIKE: u32 = 8;
pub(crate) const MASK_INLINE_CODE: u32 = 16;
pub(crate) const MASK_CODE_BLOCK: u32 = 32;
pub(crate) const MASK_QUOTE: u32 = 64;
pub(crate) const MASK_LINK: u32 = 128;
pub(crate) const MASK_IMAGE: u32 = 256;
pub(crate) const MASK_TAG: u32 = 512;
pub(crate) const MASK_HIGHLIGHT: u32 = 1024;
pub(crate) const MASK_COMMENT: u32 = 2048;
pub(crate) const MASK_CALLOUT: u32 = 4096;
pub(crate) const MASK_FOOTNOTE: u32 = 8192;
pub(crate) const MASK_FRONTMATTER: u32 = 16384;
pub(crate) const MASK_RULE: u32 = 32768;
pub(crate) const MASK_FENCED_CODE: u32 = 65536;
pub(crate) const MASK_WIKI: u32 = 1 << 18;

pub(crate) const PROTECTED_BLOCK_MASK: u32 = MASK_CODE_BLOCK | MASK_FENCED_CODE | MASK_FRONTMATTER;
const LARGE_RANGE_LINE_THRESHOLD: usize = 64;
const MAX_LIST_TAG_POOL: usize = 96;
const MAX_PREFIX_WIDTH_CACHE: usize = 512;

#[cfg(test)]
thread_local! {
    static TYPOGRAPHY_FULL_SCAN_COUNT: Cell<usize> = const { Cell::new(0) };
    static INLINE_MATH_REFRESH_LINES: RefCell<Vec<(usize, usize)>> = const { RefCell::new(Vec::new()) };
    static LAST_MATH_SLOT_WIDTH: Cell<i32> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_live_preview_probes_for_test() {
    TYPOGRAPHY_FULL_SCAN_COUNT.with(|c| c.set(0));
    INLINE_MATH_REFRESH_LINES.with(|log| log.borrow_mut().clear());
    LAST_MATH_SLOT_WIDTH.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn typography_full_scan_count_for_test() -> usize {
    TYPOGRAPHY_FULL_SCAN_COUNT.with(Cell::get)
}

#[cfg(test)]
pub(crate) fn inline_math_refresh_lines_for_test() -> Vec<(usize, usize)> {
    INLINE_MATH_REFRESH_LINES.with(|log| log.borrow().clone())
}

#[cfg(test)]
pub(crate) fn reset_math_slot_width_probe_for_test() {
    LAST_MATH_SLOT_WIDTH.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn last_math_slot_width_for_test() -> i32 {
    LAST_MATH_SLOT_WIDTH.with(Cell::get)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineDecoration {
    pub is_h1: bool,
    pub is_quote: bool,
    pub is_callout_header: bool,
    pub is_rule: bool,
    pub bullet_char: Option<usize>,
    pub task_box: Option<(usize, bool)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinePreviewPlan {
    pub hidden_ranges: Vec<(usize, usize)>,
    pub masked_ranges: Vec<(usize, usize)>,
    pub math_fallback_ranges: Vec<(usize, usize)>,
    pub decoration: LineDecoration,
}

pub(crate) type VisibilitySnapshot = (bool, bool, Option<(usize, usize)>, Option<(usize, usize)>);

#[derive(Clone, Copy, Debug)]
pub enum LivePreviewBlockEvent {
    SyncVisibility {
        enabled: bool,
        preedit_active: bool,
        active_lines: Option<(usize, usize)>,
        find_exposed: Option<(usize, usize)>,
    },
    Refolded {
        enabled: bool,
        preedit_active: bool,
        active_lines: Option<(usize, usize)>,
        find_exposed: Option<(usize, usize)>,
    },
    InlineLayoutChanged,
    BufferLinesEdited {
        first_line: usize,
        last_affected_line: usize,
        line_delta: isize,
    },
}

type BlockEventCallback = Rc<dyn Fn(LivePreviewBlockEvent)>;
type PreeditListener = Rc<dyn Fn(bool)>;
type PrefixWidthCache = HashMap<(String, Option<(usize, usize)>, Option<(usize, usize, i32)>), i32>;

struct LivePreviewState {
    enabled: bool,
    preedit_active: bool,
    preedit_gen: u64,
    preedit_line_range: Option<(usize, usize)>,
    preedit_sync_source: Option<glib::SourceId>,
    pending_deferred_dirty_lines: Option<(usize, usize)>,
    pending_deferred_inline_math: Vec<usize>,
    pending_deferred_refold: bool,
    preedit_listeners: Vec<PreeditListener>,
    overlay_cache: CachedOverlayGeometry,
    overlay_layout_gen: u64,
    overlay_resample_source: Option<glib::SourceId>,
    typography_resample_source: Option<glib::SourceId>,
    runs: Vec<(usize, usize, u32)>,
    inline_math: Vec<EditInlineMathItem>,
    known_char_count: usize,
    active_lines: Option<(usize, usize)>,
    find_exposed: Option<(usize, usize)>,
    pending_delete: Option<(usize, usize, usize)>,
    folded_any: bool,
    owned_block_ranges: Vec<(usize, usize)>,
    block_event_cb: Option<BlockEventCallback>,
    font_size: f64,
    last_col_w: i32,
    max_cached_prefix_w: i32,
    max_cached_math_w: i32,
    list_tag_pool: HashMap<(i32, i32, i32), gtk4::TextTag>,
    math_w_tag_pool: HashMap<i32, gtk4::TextTag>,
    math_vpad_tag_pool: HashMap<(i32, i32, i32), gtk4::TextTag>,
    dollar_metrics_cache: [Option<(i32, f64, f64)>; 7],
    prefix_width_cache: PrefixWidthCache,
}

impl Default for LivePreviewState {
    fn default() -> Self {
        Self {
            enabled: false,
            preedit_active: false,
            preedit_gen: 0,
            preedit_line_range: None,
            preedit_sync_source: None,
            pending_deferred_dirty_lines: None,
            pending_deferred_inline_math: Vec::new(),
            pending_deferred_refold: false,
            preedit_listeners: Vec::new(),
            overlay_cache: CachedOverlayGeometry::default(),
            overlay_layout_gen: 0,
            overlay_resample_source: None,
            typography_resample_source: None,
            runs: Vec::new(),
            inline_math: Vec::new(),
            known_char_count: 0,
            active_lines: None,
            find_exposed: None,
            pending_delete: None,
            folded_any: false,
            owned_block_ranges: Vec::new(),
            block_event_cb: None,
            font_size: BASE_FONT_SIZE,
            last_col_w: 0,
            max_cached_prefix_w: 0,
            max_cached_math_w: 0,
            list_tag_pool: HashMap::new(),
            math_w_tag_pool: HashMap::new(),
            math_vpad_tag_pool: HashMap::new(),
            dollar_metrics_cache: [None; 7],
            prefix_width_cache: HashMap::new(),
        }
    }
}

#[derive(Default)]
struct LivePreviewHandlers {
    buffer_handlers: Vec<(glib::WeakRef<gtk4::TextBuffer>, glib::SignalHandlerId)>,
    view_handlers: Vec<(glib::WeakRef<gtk4::TextView>, glib::SignalHandlerId)>,
    vadj_handlers: Vec<(glib::WeakRef<gtk4::Adjustment>, glib::SignalHandlerId)>,
    focus_ctrl: Option<(glib::WeakRef<gtk4::TextView>, gtk4::EventControllerFocus)>,
}

impl LivePreviewHandlers {
    fn disconnect_all(&mut self) {
        for (weak, id) in self.buffer_handlers.drain(..) {
            if let Some(obj) = weak.upgrade() {
                obj.disconnect(id);
            }
        }
        for (weak, id) in self.view_handlers.drain(..) {
            if let Some(obj) = weak.upgrade() {
                obj.disconnect(id);
            }
        }
        for (weak, id) in self.vadj_handlers.drain(..) {
            if let Some(obj) = weak.upgrade() {
                obj.disconnect(id);
            }
        }
        if let Some((weak_v, ctrl)) = self.focus_ctrl.take()
            && let Some(v) = weak_v.upgrade()
        {
            v.remove_controller(&ctrl);
        }
    }
}

pub(crate) type ListBoundaries = RefCell<BTreeMap<usize, usize>>;

struct LivePreviewInner {
    host_column_width: Cell<i32>,
    view: glib::WeakRef<gtk4::TextView>,
    buffer: glib::WeakRef<gtk4::TextBuffer>,
    overlay_area: glib::WeakRef<gtk4::DrawingArea>,
    live_hidden: glib::WeakRef<gtk4::TextTag>,
    live_masked: glib::WeakRef<gtk4::TextTag>,
    blank_line: glib::WeakRef<gtk4::TextTag>,
    codeblock_tag: glib::WeakRef<gtk4::TextTag>,
    frontmatter_tag: glib::WeakRef<gtk4::TextTag>,
    live_bullet_spacing: glib::WeakRef<gtk4::TextTag>,
    live_task_unchecked_spacing: glib::WeakRef<gtk4::TextTag>,
    live_task_checked_spacing: glib::WeakRef<gtk4::TextTag>,
    live_math_fallback: glib::WeakRef<gtk4::TextTag>,
    callout_icon_indent: glib::WeakRef<gtk4::TextTag>,
    task_done_text: glib::WeakRef<gtk4::TextTag>,
    list_boundaries: ListBoundaries,
    state: RefCell<LivePreviewState>,
    handlers: RefCell<LivePreviewHandlers>,
    reentrant_guard: Cell<bool>,
    viewport_anchor: Rc<EditViewportAnchor>,
    pause_cursor_reflow: Cell<bool>,
    #[cfg(test)]
    in_preedit_callback: Cell<bool>,
    #[cfg(test)]
    preedit_sync_reentrant_ops: Cell<usize>,
    #[cfg(test)]
    last_preedit_dirty_line_count: Cell<usize>,
}

impl Drop for LivePreviewInner {
    fn drop(&mut self) {
        self.handlers.borrow_mut().disconnect_all();
        {
            let mut st = self.state.borrow_mut();
            if let Some(src) = st.preedit_sync_source.take() {
                src.remove();
            }
            if let Some(src) = st.overlay_resample_source.take() {
                src.remove();
            }
            if let Some(src) = st.typography_resample_source.take() {
                src.remove();
            }
            st.preedit_listeners.clear();
            st.overlay_cache.clear();
        }
        if let Some(area) = self.overlay_area.upgrade() {
            area.unset_draw_func();
        }
    }
}

struct LiveLineTagSet {
    hidden: Option<gtk4::TextTag>,
    masked: Option<gtk4::TextTag>,
    blank: Option<gtk4::TextTag>,
    bullet_sp: Option<gtk4::TextTag>,
    task_un_sp: Option<gtk4::TextTag>,
    task_ck_sp: Option<gtk4::TextTag>,
    math_fb: Option<gtk4::TextTag>,
    callout_icon_indent: Option<gtk4::TextTag>,
    task_done_text: Option<gtk4::TextTag>,
}

impl LiveLineTagSet {
    fn from_inner(inner: &LivePreviewInner) -> Self {
        Self {
            hidden: inner.live_hidden.upgrade(),
            masked: inner.live_masked.upgrade(),
            blank: inner.blank_line.upgrade(),
            bullet_sp: inner.live_bullet_spacing.upgrade(),
            task_un_sp: inner.live_task_unchecked_spacing.upgrade(),
            task_ck_sp: inner.live_task_checked_spacing.upgrade(),
            math_fb: inner.live_math_fallback.upgrade(),
            callout_icon_indent: inner.callout_icon_indent.upgrade(),
            task_done_text: inner.task_done_text.upgrade(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn clear_range(
        &self,
        buffer: &gtk4::TextBuffer,
        start: &gtk4::TextIter,
        end_incl_nl: &gtk4::TextIter,
        clear_blank: bool,
        large_range: bool,
        math_w_tag_pool: &HashMap<i32, gtk4::TextTag>,
        math_vpad_tag_pool: &HashMap<(i32, i32, i32), gtk4::TextTag>,
    ) {
        if let Some(ref tag) = self.hidden {
            buffer.remove_tag(tag, start, end_incl_nl);
        }
        if let Some(ref tag) = self.masked {
            buffer.remove_tag(tag, start, end_incl_nl);
        }
        if clear_blank && let Some(ref tag) = self.blank {
            buffer.remove_tag(tag, start, end_incl_nl);
        }
        if let Some(ref tag) = self.bullet_sp {
            buffer.remove_tag(tag, start, end_incl_nl);
        }
        if let Some(ref tag) = self.task_un_sp {
            buffer.remove_tag(tag, start, end_incl_nl);
        }
        if let Some(ref tag) = self.task_ck_sp {
            buffer.remove_tag(tag, start, end_incl_nl);
        }
        if let Some(ref tag) = self.math_fb {
            buffer.remove_tag(tag, start, end_incl_nl);
        }
        if let Some(ref tag) = self.callout_icon_indent {
            buffer.remove_tag(tag, start, end_incl_nl);
        }
        if let Some(ref tag) = self.task_done_text {
            buffer.remove_tag(tag, start, end_incl_nl);
        }
        remove_pooled_math_tags_on_range(
            buffer,
            start,
            end_incl_nl,
            large_range,
            math_w_tag_pool,
            math_vpad_tag_pool,
        );
    }
}

fn merge_dirty_lines(range: &mut Option<(usize, usize)>, first: usize, last: usize) {
    *range = Some(range.map_or((first, last), |(a, b)| (a.min(first), b.max(last))));
}

fn shift_line_range_for_insert(
    range: &mut Option<(usize, usize)>,
    edited_line: usize,
    added_nl: usize,
) {
    if added_nl == 0 {
        return;
    }
    if let Some((a0, a1)) = *range {
        if edited_line < a0 {
            *range = Some((a0 + added_nl, a1 + added_nl));
        } else if edited_line <= a1 {
            *range = Some((a0, a1 + added_nl));
        }
    }
}

fn shift_line_range_for_delete(
    range: &mut Option<(usize, usize)>,
    del_line: usize,
    del_nl: usize,
    max_line: usize,
) {
    if del_nl == 0 {
        return;
    }
    if let Some((a0, a1)) = *range {
        if del_line < a0 {
            let new_a0 = a0.saturating_sub(del_nl).max(del_line).min(max_line);
            let new_a1 = a1
                .saturating_sub(del_nl)
                .max(del_line)
                .min(max_line)
                .max(new_a0);
            *range = Some((new_a0, new_a1));
        } else if del_line <= a1 {
            let new_a1 = a1.saturating_sub(del_nl).max(a0).min(max_line);
            *range = Some((a0.min(max_line), new_a1));
        }
    }
}

#[derive(Clone)]
pub struct LivePreviewController {
    inner: Rc<LivePreviewInner>,
}

impl Default for LivePreviewController {
    fn default() -> Self {
        Self::new()
    }
}

impl LivePreviewController {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(LivePreviewInner {
                host_column_width: Cell::new(0),
                view: glib::WeakRef::new(),
                buffer: glib::WeakRef::new(),
                overlay_area: glib::WeakRef::new(),
                live_hidden: glib::WeakRef::new(),
                live_masked: glib::WeakRef::new(),
                blank_line: glib::WeakRef::new(),
                codeblock_tag: glib::WeakRef::new(),
                frontmatter_tag: glib::WeakRef::new(),
                live_bullet_spacing: glib::WeakRef::new(),
                live_task_unchecked_spacing: glib::WeakRef::new(),
                live_task_checked_spacing: glib::WeakRef::new(),
                live_math_fallback: glib::WeakRef::new(),
                callout_icon_indent: glib::WeakRef::new(),
                task_done_text: glib::WeakRef::new(),
                list_boundaries: ListBoundaries::default(),
                state: RefCell::new(LivePreviewState::default()),
                handlers: RefCell::new(LivePreviewHandlers::default()),
                reentrant_guard: Cell::new(false),
                viewport_anchor: Rc::new(EditViewportAnchor::default()),
                pause_cursor_reflow: Cell::new(false),
                #[cfg(test)]
                in_preedit_callback: Cell::new(false),
                #[cfg(test)]
                preedit_sync_reentrant_ops: Cell::new(0),
                #[cfg(test)]
                last_preedit_dirty_line_count: Cell::new(0),
            }),
        }
    }

    pub fn bind(
        &self,
        view: &gtk4::TextView,
        buffer: &gtk4::TextBuffer,
        overlay_area: &gtk4::DrawingArea,
        scrolled: &gtk4::ScrolledWindow,
    ) {
        self.teardown();

        self.inner.view.set(Some(view));
        self.inner.viewport_anchor.bind(view, scrolled);
        self.inner.buffer.set(Some(buffer));
        self.inner.overlay_area.set(Some(overlay_area));
        let table = buffer.tag_table();
        self.inner
            .live_hidden
            .set(table.lookup("live_hidden").as_ref());
        self.inner
            .live_masked
            .set(table.lookup("live_masked").as_ref());
        self.inner
            .blank_line
            .set(table.lookup("blank_line").as_ref());
        self.inner
            .codeblock_tag
            .set(table.lookup("codeblock").as_ref());
        self.inner
            .frontmatter_tag
            .set(table.lookup("frontmatter").as_ref());
        self.inner
            .live_bullet_spacing
            .set(table.lookup("live_bullet_spacing").as_ref());
        self.inner
            .live_task_unchecked_spacing
            .set(table.lookup("live_task_unchecked_spacing").as_ref());
        self.inner
            .live_task_checked_spacing
            .set(table.lookup("live_task_checked_spacing").as_ref());
        self.inner
            .live_math_fallback
            .set(table.lookup("live_math_fallback").as_ref());
        self.inner
            .callout_icon_indent
            .set(table.lookup("callout_icon_indent").as_ref());
        self.inner
            .task_done_text
            .set(table.lookup("task_done_text").as_ref());
        let font_size = {
            let mut st = self.inner.state.borrow_mut();
            st.known_char_count = buffer.char_count().max(0) as usize;
            st.last_col_w = current_edit_column_width(&self.inner, view);
            st.font_size
        };
        apply_edit_tab_stops(view, font_size);
        if let Some(tag) = self.inner.live_bullet_spacing.upgrade() {
            tag.set_letter_spacing(bullet_slot_letter_spacing_pango(view, "- ", font_size));
        }
        sync_first_line_no_top_pad(buffer);

        let mut handlers = self.inner.handlers.borrow_mut();

        // 1. mark-set：监听 insert 与 selection_bound 移动，驱动 O(1) 切行展开/折叠
        {
            let weak = Rc::downgrade(&self.inner);
            let id = buffer.connect_mark_set(move |buf, _iter, mark| {
                let name = mark.name();
                if !matches!(name.as_deref(), Some("insert" | "selection_bound")) {
                    return;
                }
                let Some(inner) = weak.upgrade() else { return };
                if buf.char_count().max(0) as usize != inner.state.borrow().known_char_count {
                    return;
                }
                Self::sync_active_lines_inner(&inner);
            });
            handlers.buffer_handlers.push((buffer.downgrade(), id));
        }

        // 2. notify::cursor-position：兜底光标变化同步
        {
            let weak = Rc::downgrade(&self.inner);
            let id = buffer.connect_cursor_position_notify(move |buf| {
                let Some(inner) = weak.upgrade() else { return };
                if buf.char_count().max(0) as usize != inner.state.borrow().known_char_count {
                    return;
                }
                Self::sync_active_lines_inner(&inner);
            });
            handlers.buffer_handlers.push((buffer.downgrade(), id));
        }

        // 3. insert-text (after)：仅在未被 stop_signal_emission 拦截（如 CRLF 归一）后同步平移 runs
        {
            let weak = Rc::downgrade(&self.inner);
            let id = buffer.connect_local("insert-text", true, move |values| {
                let inner = weak.upgrade()?;
                let Ok(buf) = values[0].get::<gtk4::TextBuffer>() else {
                    return None;
                };
                let Ok(location) = values[1].get::<gtk4::TextIter>() else {
                    return None;
                };
                let Ok(text) = values[2].get::<&str>() else {
                    return None;
                };
                Self::on_after_insert(&inner, &buf, &location, text);
                None
            });
            handlers.buffer_handlers.push((buffer.downgrade(), id));
        }

        // 4. delete-range (before + after)：删除前捕获区间与换行数，删除后同步平移 runs 与活动行
        {
            let weak = Rc::downgrade(&self.inner);
            let id = buffer.connect_delete_range(move |buf, start, end| {
                let Some(inner) = weak.upgrade() else { return };
                let s = start.offset().max(0) as usize;
                let e = end.offset().max(0) as usize;
                if e > s {
                    let deleted_nl = buf
                        .text(start, end, true)
                        .bytes()
                        .filter(|&b| b == b'\n')
                        .count();
                    inner.state.borrow_mut().pending_delete = Some((s, e, deleted_nl));
                }
            });
            handlers.buffer_handlers.push((buffer.downgrade(), id));
        }
        {
            let weak = Rc::downgrade(&self.inner);
            let id = buffer.connect_local("delete-range", true, move |values| {
                let inner = weak.upgrade()?;
                let Ok(buf) = values[0].get::<gtk4::TextBuffer>() else {
                    return None;
                };
                Self::on_after_delete(&inner, &buf);
                None
            });
            handlers.buffer_handlers.push((buffer.downgrade(), id));
        }

        // 5. preedit-changed（F-IME1/2）：信号回调内禁止同步改标签或强验布局，仅轻量记录状态并合并投递 idle；
        //    同时在 focus-out 与 unmap 强制归零 preedit_active，绝不永久滞留。
        {
            let weak = Rc::downgrade(&self.inner);
            let id = view.connect_preedit_changed(move |_, preedit| {
                let Some(inner) = weak.upgrade() else { return };
                Self::set_preedit_active_inner(&inner, !preedit.is_empty());
            });
            handlers.view_handlers.push((view.downgrade(), id));
        }
        {
            let weak = Rc::downgrade(&self.inner);
            let id = view.connect_unmap(move |_| {
                if let Some(inner) = weak.upgrade() {
                    {
                        let mut st = inner.state.borrow_mut();
                        st.overlay_cache.invalidate();
                        if let Some(src) = st.overlay_resample_source.take() {
                            src.remove();
                        }
                    }
                    Self::force_reset_preedit_inner(&inner);
                }
            });
            handlers.view_handlers.push((view.downgrade(), id));
        }
        {
            let focus = gtk4::EventControllerFocus::new();
            let weak = Rc::downgrade(&self.inner);
            focus.connect_leave(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::force_reset_preedit_inner(&inner);
                }
            });
            view.add_controller(focus.clone());
            handlers.focus_ctrl = Some((view.downgrade(), focus));
        }

        // 6. 窗口映射或缩放改变编辑列宽留白时先同步失效旧覆盖层缓存，再按需同步真实 Pango 列表缩进与行内公式槽宽
        {
            let weak = Rc::downgrade(&self.inner);
            let id = view.connect_map(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::invalidate_overlay_cache_inner(&inner, true);
                    let (refresh_lists, refresh_math) = {
                        let mut st = inner.state.borrow_mut();
                        st.prefix_width_cache.clear();
                        st.max_cached_prefix_w = 0;
                        st.dollar_metrics_cache = [None; 7];
                        st.max_cached_math_w = 0;
                        let active = st.enabled && st.folded_any;
                        (
                            active && !st.list_tag_pool.is_empty(),
                            active && !st.inline_math.is_empty(),
                        )
                    };
                    if let Some(buffer) = inner.buffer.upgrade() {
                        if refresh_lists {
                            let total_lines = buffer.line_count().max(1) as usize;
                            Self::refresh_hang_all_lines(&inner, &buffer, 0, total_lines - 1);
                        }
                        if refresh_math {
                            Self::refresh_inline_math_lines(&inner, &buffer);
                        }
                    }
                    Self::queue_draw_inner(&inner);
                }
            });
            handlers.view_handlers.push((view.downgrade(), id));
        }
        {
            let weak = Rc::downgrade(&self.inner);
            let id = view.connect_left_margin_notify(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::invalidate_overlay_cache_inner(&inner, true);
                    Self::on_column_width_maybe_changed(&inner, None);
                    Self::queue_draw_inner(&inner);
                }
            });
            handlers.view_handlers.push((view.downgrade(), id));
        }
        {
            let weak = Rc::downgrade(&self.inner);
            let id = view.connect_right_margin_notify(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::invalidate_overlay_cache_inner(&inner, true);
                    Self::on_column_width_maybe_changed(&inner, None);
                    Self::queue_draw_inner(&inner);
                }
            });
            handlers.view_handlers.push((view.downgrade(), id));
        }

        // 7. 垂直滚动 / 视口尺寸变化时先用缓存重绘当前帧，并在空闲周期增量重采样过扫描窗口
        let vadj = scrolled.vadjustment();
        {
            let weak = Rc::downgrade(&self.inner);
            let id = vadj.connect_value_changed(move |_| {
                if let Some(inner) = weak.upgrade() {
                    if let Some(area) = inner.overlay_area.upgrade() {
                        area.queue_draw();
                    }
                    inner.viewport_anchor.settle_soon();
                    Self::schedule_overlay_resample_inner(&inner);
                }
            });
            handlers.vadj_handlers.push((vadj.downgrade(), id));
        }
        {
            let weak = Rc::downgrade(&self.inner);
            let upper = Cell::new(vadj.upper());
            let id = vadj.connect_changed(move |adj| {
                if let Some(inner) = weak.upgrade() {
                    if (adj.upper() - upper.get()).abs() > 1.0 {
                        upper.set(adj.upper());
                        Self::invalidate_overlay_cache_inner(&inner, true);
                    }
                    inner.viewport_anchor.settle_soon();
                    Self::schedule_overlay_resample_inner(&inner);
                }
            });
            handlers.vadj_handlers.push((vadj.downgrade(), id));
        }

        // 8. 覆盖层绘制函数（F-IME3）：Paint/Snapshot 阶段严格只读缓存几何，零调用 line_at_y/line_yrange/iter_location/cursor_locations
        {
            let weak = Rc::downgrade(&self.inner);
            overlay_area.set_draw_func(move |area, cr, width, height| {
                let Some(inner) = weak.upgrade() else { return };
                let Some(view) = inner.view.upgrade() else {
                    return;
                };
                let needs_resample = {
                    let Ok(st) = inner.state.try_borrow() else {
                        return;
                    };
                    if !st.enabled {
                        return;
                    }
                    !draw_live_preview_overlay_cached(
                        area,
                        cr,
                        width,
                        height,
                        &view,
                        &st.overlay_cache,
                        st.overlay_layout_gen,
                    )
                };
                if needs_resample {
                    Self::schedule_overlay_resample_inner(&inner);
                }
            });
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        let changed = {
            let mut st = self.inner.state.borrow_mut();
            if st.enabled == enabled {
                false
            } else {
                st.enabled = enabled;
                true
            }
        };
        if !changed {
            return;
        }
        self.inner.viewport_anchor.cancel();
        // 切入/退出源码模式时强制归零 preedit_active，防止组合态滞留
        Self::clear_preedit_flag_now(&self.inner);
        if !enabled {
            {
                let mut st = self.inner.state.borrow_mut();
                st.active_lines = None;
                st.find_exposed = None;
                st.folded_any = false;
                st.owned_block_ranges.clear();
                st.pending_deferred_dirty_lines = None;
                st.pending_deferred_inline_math.clear();
                st.pending_deferred_refold = false;
                st.overlay_cache.clear();
                if let Some(src) = st.overlay_resample_source.take() {
                    src.remove();
                }
            }
            // P-02：先通知块控制器提交并关闭活动内层编辑器、把光标/选区换算落位到外层 edit_buffer 并归还焦点、
            // 卸载全部 slot 与作废旧块池，再全缓冲清理所有 Live Preview 标签，杜绝焦点悬空与标签重贴。
            Self::emit_block_event(
                &self.inner,
                LivePreviewBlockEvent::SyncVisibility {
                    enabled: false,
                    preedit_active: false,
                    active_lines: None,
                    find_exposed: None,
                },
            );
            if let Some(buffer) = self.inner.buffer.upgrade() {
                Self::clear_all_live_tags(&self.inner, &buffer);
            }
            if let Some(area) = self.inner.overlay_area.upgrade() {
                area.queue_draw();
            }
        } else {
            if let (Some(view), Some(tag)) = (
                self.inner.view.upgrade(),
                self.inner.live_bullet_spacing.upgrade(),
            ) {
                let font_size = self.inner.state.borrow().font_size;
                tag.set_letter_spacing(bullet_slot_letter_spacing_pango(&view, "- ", font_size));
            }
            Self::invalidate_overlay_cache_inner(&self.inner, true);
            Self::refold_all_non_active(&self.inner);
            Self::queue_draw_inner(&self.inner);
        }
    }

    pub fn set_owned_block_ranges(&self, ranges: Vec<(usize, usize)>) {
        let changed = {
            let mut st = self.inner.state.borrow_mut();
            if st.owned_block_ranges == ranges {
                false
            } else {
                st.owned_block_ranges = ranges;
                true
            }
        };
        if changed {
            self.inner.list_boundaries.borrow_mut().clear();
            Self::invalidate_overlay_cache_inner(&self.inner, true);
            Self::queue_draw_inner(&self.inner);
        }
    }

    pub fn set_block_event_callback(&self, cb: Option<BlockEventCallback>) {
        self.inner.state.borrow_mut().block_event_cb = cb;
    }

    pub fn add_preedit_listener(&self, listener: PreeditListener) {
        self.inner
            .state
            .borrow_mut()
            .preedit_listeners
            .push(listener);
    }

    pub fn snapshot_visibility(&self) -> VisibilitySnapshot {
        let st = self.inner.state.borrow();
        (
            st.enabled,
            st.preedit_active,
            st.active_lines,
            st.find_exposed,
        )
    }

    pub fn is_enabled(&self) -> bool {
        self.inner.state.borrow().enabled
    }

    pub fn is_preedit_active(&self) -> bool {
        self.inner.state.borrow().preedit_active
    }

    /// 在失焦、`unmap`、切标签或切模式时强制归零组合态并合并补刷暂缓的样式/块同步。
    pub fn reset_preedit(&self) {
        Self::force_reset_preedit_inner(&self.inner);
    }

    /// 供单元测试模拟输入法组合态（与 `preedit-changed` 行为完全一致）。
    #[cfg(test)]
    pub fn set_preedit_active(&self, active: bool) {
        Self::set_preedit_active_inner(&self.inner, active);
    }

    #[cfg(test)]
    pub fn preedit_sync_reentrant_ops(&self) -> usize {
        self.inner.preedit_sync_reentrant_ops.get()
    }

    #[cfg(test)]
    pub fn reset_preedit_sync_reentrant_ops(&self) {
        self.inner.preedit_sync_reentrant_ops.set(0);
    }

    #[cfg(test)]
    pub(crate) fn last_preedit_dirty_line_count(&self) -> usize {
        self.inner.last_preedit_dirty_line_count.get()
    }

    #[cfg(test)]
    pub fn resample_overlay_now_for_test(&self) {
        Self::rebuild_overlay_cache_inner(&self.inner);
    }

    /// 在 `apply_source_styles_diff_timed` 完成后更新样式缓存并增量刷新受影响的非活动行。
    pub fn set_runs(&self, new_runs: &[(usize, usize, u32)]) {
        let Some(buffer) = self.inner.buffer.upgrade() else {
            return;
        };
        let total_chars = buffer.char_count().max(0) as usize;
        let (enabled, preedit, was_folded, dirty_char_span) = {
            let mut st = self.inner.state.borrow_mut();
            st.known_char_count = total_chars;
            let dirty = if !st.folded_any {
                Some((0, total_chars))
            } else {
                diff_runs_char_span(&st.runs, new_runs)
            };
            st.runs.clear();
            st.runs.extend_from_slice(new_runs);
            (st.enabled, st.preedit_active, st.folded_any, dirty)
        };
        if let Some((start, _)) = dirty_char_span {
            let line = buffer.iter_at_offset(start.min(total_chars) as i32).line() as usize;
            drop(self.inner.list_boundaries.borrow_mut().split_off(&line));
        }
        if !enabled {
            sync_first_line_no_top_pad(&buffer);
            return;
        }
        if preedit {
            if let Some((first, last)) = dirty_char_span {
                let line_at = |offset| buffer.iter_at_offset(offset as i32).line() as usize;
                merge_dirty_lines(
                    &mut self.inner.state.borrow_mut().pending_deferred_dirty_lines,
                    line_at(first.min(total_chars)),
                    line_at(last.min(total_chars)),
                );
            }
            return;
        }
        sync_first_line_no_top_pad(&buffer);
        if !was_folded {
            Self::invalidate_overlay_cache_inner(&self.inner, true);
            Self::refold_all_non_active(&self.inner);
        } else if let Some((dirty_start, dirty_end)) = dirty_char_span {
            Self::invalidate_overlay_cache_inner(&self.inner, true);
            let total_lines = buffer.line_count().max(1) as usize;
            let first_line = (buffer
                .iter_at_offset(dirty_start.min(total_chars) as i32)
                .line()
                .max(0) as usize)
                .min(total_lines - 1);
            let last_line = (buffer
                .iter_at_offset(dirty_end.min(total_chars) as i32)
                .line()
                .max(0) as usize)
                .min(total_lines - 1);
            Self::sync_active_lines_inner(&self.inner);
            Self::refresh_non_active_line_range(&self.inner, &buffer, first_line, last_line);
        }
        Self::queue_draw_inner(&self.inner);
    }

    /// 更新编辑态行内公式缓存（含同行混排 `$$...$$`），仅增量刷新差异区间内的非活动行。
    pub fn set_inline_math(&self, new_items: Vec<EditInlineMathItem>) {
        let Some(buffer) = self.inner.buffer.upgrade() else {
            self.inner.state.borrow_mut().inline_math = new_items;
            return;
        };
        let total = buffer.char_count() as usize;
        let lines = {
            let mut st = self.inner.state.borrow_mut();
            let spans = changed_inline_math_spans(&st.inline_math, &new_items);
            if spans.is_empty() {
                return;
            }
            st.inline_math = new_items;
            st.max_cached_math_w = 0;
            if !st.enabled || !st.folded_any {
                return;
            }
            let line_at =
                |offset: usize| buffer.iter_at_offset(offset.min(total) as i32).line() as usize;
            let mut lines: Vec<_> = spans
                .into_iter()
                .flat_map(|(start, end)| line_at(start)..=line_at(end.saturating_sub(1).max(start)))
                .collect();
            lines.sort_unstable();
            lines.dedup();
            if st.preedit_active {
                st.pending_deferred_inline_math.extend(lines);
                return;
            }
            lines
        };
        Self::preserve_viewport_inner(&self.inner, None);
        Self::invalidate_overlay_cache_inner(&self.inner, true);
        for line in lines {
            Self::refresh_non_active_line_range(&self.inner, &buffer, line, line);
        }
        Self::queue_draw_inner(&self.inner);
    }

    /// 立即清空所有缓存的行内公式并清理其占位标签。
    pub fn clear_inline_math(&self) {
        self.set_inline_math(Vec::new());
    }

    #[cfg(test)]
    pub fn preedit_listener_count_for_test(&self) -> usize {
        self.inner.state.borrow().preedit_listeners.len()
    }

    #[cfg(test)]
    pub fn callout_cards_for_test(&self) -> Vec<(i32, i32, crate::platform::callout::CalloutKind)> {
        let st = self.inner.state.borrow();
        cached_callout_cards_for_test(&st.overlay_cache)
    }

    #[cfg(test)]
    pub fn inline_math_items_for_test(&self) -> Vec<EditInlineMathItem> {
        self.inner.state.borrow().inline_math.clone()
    }

    #[cfg(test)]
    pub fn inline_math_snapshot(&self) -> Vec<(usize, usize, String, bool)> {
        self.inner
            .state
            .borrow()
            .inline_math
            .iter()
            .map(|m| (m.char_start, m.char_end, m.latex.clone(), m.math.is_some()))
            .collect()
    }

    #[cfg(test)]
    pub fn math_w_tag_names(&self) -> Vec<String> {
        self.inner
            .state
            .borrow()
            .math_w_tag_pool
            .keys()
            .map(|px| format!("live_math_w_{px}"))
            .collect()
    }

    /// 字号或字体变更及初始化时同步更新编辑态标题段距、紧凑制表位、列表负值悬挂缩进与行内公式槽宽；
    /// 并追加一次轻量 idle 重算以待 GTK4 CSS 字体级联生效后用新字体重新测量字宽与覆盖层胶囊坐标。
    pub fn refresh_typography(&self, font_size: f64) {
        Self::preserve_viewport_inner(&self.inner, None);
        Self::apply_typography_now(&self.inner, font_size);
        {
            let mut st = self.inner.state.borrow_mut();
            if let Some(old) = st.typography_resample_source.take() {
                old.remove();
            }
            let weak = Rc::downgrade(&self.inner);
            st.typography_resample_source = Some(glib::idle_add_local_once(move || {
                let Some(inner) = weak.upgrade() else { return };
                let enabled = {
                    let mut st = inner.state.borrow_mut();
                    st.typography_resample_source = None;
                    st.prefix_width_cache.clear();
                    st.max_cached_prefix_w = 0;
                    st.dollar_metrics_cache = [None; 7];
                    st.max_cached_math_w = 0;
                    if st.preedit_active {
                        st.pending_deferred_refold = true;
                        return;
                    }
                    st.enabled && st.folded_any
                };
                if enabled && let Some(buffer) = inner.buffer.upgrade() {
                    let total = buffer.line_count().max(1) as usize;
                    Self::refresh_hang_all_lines(&inner, &buffer, 0, total - 1);
                    Self::refresh_inline_math_lines(&inner, &buffer);
                }
                Self::invalidate_overlay_cache_inner(&inner, true);
                Self::queue_draw_inner(&inner);
            }));
        }
    }

    fn apply_typography_now(inner: &Rc<LivePreviewInner>, font_size: f64) {
        inner.state.borrow_mut().font_size = font_size;
        if let Some(view) = inner.view.upgrade() {
            apply_edit_tab_stops(&view, font_size);
            if view.has_css_class("hortus-plain-text-view") {
                view.set_pixels_above_lines(0);
            } else {
                view.set_pixels_above_lines(unified_prose_above_px(font_size, false));
            }
            view.set_pixels_below_lines(0);
        }
        if let Some(buffer) = inner.buffer.upgrade() {
            apply_tag_table_typography(&buffer.tag_table(), false, font_size, false);
            if let (Some(view), Some(tag)) =
                (inner.view.upgrade(), inner.live_bullet_spacing.upgrade())
            {
                tag.set_letter_spacing(bullet_slot_letter_spacing_pango(&view, "- ", font_size));
            }
            sync_first_line_no_top_pad(&buffer);
        }
        Self::invalidate_overlay_cache_inner(inner, true);
        Self::queue_draw_inner(inner);
    }

    /// 供 `FindBar` 在跳转命中时临时展开命中所在行（含被隐藏的 URL/标记），关闭或移走后自动恢复。
    pub fn set_exposed_char_range(&self, range: Option<(usize, usize)>) {
        let Some(buffer) = self.inner.buffer.upgrade() else {
            return;
        };
        let next_exposed = range.and_then(|(start, end)| {
            if !self.inner.state.borrow().enabled {
                return None;
            }
            let total_chars = buffer.char_count().max(0) as usize;
            let s = start.min(total_chars);
            let e = end.min(total_chars);
            let s_it = buffer.iter_at_offset(s as i32);
            let e_it = buffer.iter_at_offset(e as i32);
            let first = s_it.line().max(0) as usize;
            let last = if e > s && e_it.line_offset() == 0 && e_it.line() > s_it.line() {
                (e_it.line() - 1).max(0) as usize
            } else {
                e_it.line().max(0) as usize
            };
            Some((first, last.max(first)))
        });
        let (enabled, preedit, prev_exposed, active) = {
            let mut st = self.inner.state.borrow_mut();
            if !st.enabled {
                st.find_exposed = None;
                return;
            }
            let prev = st.find_exposed;
            if prev == next_exposed {
                return;
            }
            st.find_exposed = next_exposed;
            (st.enabled, st.preedit_active, prev, st.active_lines)
        };
        if !enabled {
            return;
        }
        Self::invalidate_overlay_cache_inner(&self.inner, true);
        Self::emit_block_event(
            &self.inner,
            LivePreviewBlockEvent::SyncVisibility {
                enabled,
                preedit_active: preedit,
                active_lines: active,
                find_exposed: next_exposed,
            },
        );
        if let Some((n0, n1)) = next_exposed {
            Self::unfold_line_range(&self.inner, &buffer, n0, n1);
        }
        if let Some((p0, p1)) = prev_exposed {
            let total_lines = buffer.line_count().max(1) as usize;
            let end_line = p1.min(total_lines.saturating_sub(1));
            for line in p0..=end_line {
                if !is_line_expanded(line, active, next_exposed) {
                    Self::fold_single_line(&self.inner, &buffer, line);
                }
            }
        }
        Self::queue_draw_inner(&self.inner);
    }

    pub(crate) fn viewport_anchor(&self) -> &Rc<EditViewportAnchor> {
        &self.inner.viewport_anchor
    }

    pub(crate) fn preserve_viewport(&self) {
        if self.is_enabled() {
            Self::preserve_viewport_inner(&self.inner, None);
        }
    }

    pub(crate) fn pause_cursor_reflow(&self, pause: bool) {
        self.inner.pause_cursor_reflow.set(pause);
        if !pause {
            Self::sync_active_lines_inner(&self.inner);
        }
    }

    fn preserve_viewport_inner(inner: &Rc<LivePreviewInner>, iter: Option<&gtk4::TextIter>) {
        let occupied = inner.state.borrow().owned_block_ranges.clone();
        inner.viewport_anchor.preserve(iter, &occupied);
    }

    /// 命中首视觉行的任务框，源码模式和保护区交给原生光标处理。
    pub fn hit_test_task_checkbox(&self, x: f64, y: f64) -> Option<usize> {
        let view = self.inner.view.upgrade()?;
        let buffer = self.inner.buffer.upgrade()?;
        let (bx, by) =
            view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
        let (line_iter, _) = view.line_at_y(by.max(0));
        let (y_top, line_h) = view.line_yrange(&line_iter);
        if by < y_top || by > y_top + line_h {
            return None;
        }
        let line_idx = line_iter.line().max(0) as usize;
        let (line_start, _, line_text) = line_text_without_newline(&buffer, &line_iter);
        let (start_local, end_local, _) = task_toggle_at(&line_text, 0)?;
        let box_local = line_text
            .chars()
            .skip(start_local)
            .position(|c| c == '[')
            .map(|rel| start_local + rel)?;

        let (active, exposed) = {
            let st = self.inner.state.borrow();
            if !st.enabled
                || is_line_in_ranges(line_idx, &st.owned_block_ranges)
                || is_line_in_protected_block(
                    runs_for_line(&st.runs, line_start, line_start + line_text.chars().count()),
                    &line_iter,
                    self.inner.codeblock_tag.upgrade().as_ref(),
                    self.inner.frontmatter_tag.upgrade().as_ref(),
                )
            {
                return None;
            }
            (st.active_lines, st.find_exposed)
        };
        let expanded = is_line_expanded(line_idx, active, exposed);
        let (left_char, right_char) = if expanded {
            (
                line_start + start_local,
                line_start + (box_local + 3).min(end_local),
            )
        } else {
            // GTK4 TextLayout 在行首存在 invisible(true) 字符（前导空白 + `- ` / `> `）时，iter_location 按可见字符偏移定位。
            let line_end = line_start + line_text.chars().count();
            let hidden_before = {
                let st = self.inner.state.borrow();
                let line_runs = runs_for_line(&st.runs, line_start, line_end);
                let plan = analyze_line_live_preview(line_start, &line_text, line_runs);
                let abs_box = line_start + box_local;
                plan.hidden_ranges
                    .iter()
                    .map(|&(hs, he)| he.min(abs_box).saturating_sub(hs.min(abs_box)))
                    .sum::<usize>()
            };
            let vis_start = (line_start + box_local).saturating_sub(hidden_before);
            (vis_start, vis_start + 3)
        };
        let r_left = view.iter_location(&buffer.iter_at_offset(left_char as i32));
        let r_right = view.iter_location(&buffer.iter_at_offset(right_char as i32));
        let min_x = r_left.x() - 4;
        let max_x = if r_right.y() == r_left.y() && r_right.x() > r_left.x() {
            r_right.x() + 4
        } else {
            r_left.x() + r_left.height().max(18) + 6
        };
        if (min_x..=max_x).contains(&bx)
            && (r_left.y() - 2..=r_left.y() + r_left.height() + 2).contains(&by)
        {
            Some(line_start + box_local)
        } else {
            None
        }
    }

    pub fn queue_draw(&self) {
        Self::invalidate_overlay_cache_inner(&self.inner, true);
        Self::queue_draw_inner(&self.inner);
    }

    /// 返回弱引用版查找命中展开回调，供 `FindBar::set_on_reveal_match` 使用，杜绝组件间循环引用。
    pub fn reveal_match_callback(&self) -> impl Fn(Option<(usize, usize)>) + 'static {
        let weak = Rc::downgrade(&self.inner);
        move |range| {
            if let Some(inner) = weak.upgrade() {
                let ctrl = LivePreviewController { inner };
                ctrl.set_exposed_char_range(range);
            }
        }
    }

    pub fn teardown(&self) {
        self.inner.viewport_anchor.unbind();
        self.inner.handlers.borrow_mut().disconnect_all();
        if let Some(area) = self.inner.overlay_area.upgrade() {
            area.unset_draw_func();
        }
        if let Some(buffer) = self.inner.buffer.upgrade() {
            let start = buffer.start_iter();
            let end = buffer.end_iter();
            let table = buffer.tag_table();
            let st = self.inner.state.borrow();
            for tag in st.list_tag_pool.values() {
                buffer.remove_tag(tag, &start, &end);
                if let Some(name) = tag.name()
                    && table.lookup(name.as_str()).is_some()
                {
                    table.remove(tag);
                }
            }
            for tag in st.math_w_tag_pool.values() {
                buffer.remove_tag(tag, &start, &end);
                if let Some(name) = tag.name()
                    && table.lookup(name.as_str()).is_some()
                {
                    table.remove(tag);
                }
            }
            for tag in st.math_vpad_tag_pool.values() {
                buffer.remove_tag(tag, &start, &end);
                if let Some(name) = tag.name()
                    && table.lookup(name.as_str()).is_some()
                {
                    table.remove(tag);
                }
            }
        }
        self.inner.view.set(None);
        self.inner.buffer.set(None);
        self.inner.overlay_area.set(None);
        self.inner.live_hidden.set(None);
        self.inner.live_masked.set(None);
        self.inner.blank_line.set(None);
        self.inner.codeblock_tag.set(None);
        self.inner.frontmatter_tag.set(None);
        self.inner.live_bullet_spacing.set(None);
        self.inner.live_task_unchecked_spacing.set(None);
        self.inner.live_task_checked_spacing.set(None);
        self.inner.live_math_fallback.set(None);
        self.inner.callout_icon_indent.set(None);
        self.inner.task_done_text.set(None);
        self.inner.list_boundaries.borrow_mut().clear();
        let mut st = self.inner.state.borrow_mut();
        if let Some(src) = st.preedit_sync_source.take() {
            src.remove();
        }
        if let Some(src) = st.overlay_resample_source.take() {
            src.remove();
        }
        if let Some(src) = st.typography_resample_source.take() {
            src.remove();
        }
        st.preedit_active = false;
        st.preedit_line_range = None;
        st.pending_deferred_dirty_lines = None;
        st.pending_deferred_inline_math.clear();
        st.pending_deferred_refold = false;
        st.preedit_listeners.clear();
        st.overlay_cache.clear();
        st.runs.clear();
        st.inline_math.clear();
        st.active_lines = None;
        st.find_exposed = None;
        st.pending_delete = None;
        st.folded_any = false;
        st.owned_block_ranges.clear();
        st.block_event_cb = None;
        st.list_tag_pool.clear();
        st.math_w_tag_pool.clear();
        st.math_vpad_tag_pool.clear();
        st.dollar_metrics_cache = [None; 7];
        st.prefix_width_cache.clear();
        st.max_cached_prefix_w = 0;
        st.max_cached_math_w = 0;
        st.last_col_w = 0;
    }

    #[cfg(test)]
    pub(crate) fn active_lines(&self) -> Option<(usize, usize)> {
        self.inner.state.borrow().active_lines
    }

    #[cfg(test)]
    pub(crate) fn weak_strong_count(&self) -> usize {
        Rc::strong_count(&self.inner)
    }

    fn note_preedit_reentrant_op(inner: &LivePreviewInner) {
        #[cfg(test)]
        if inner.in_preedit_callback.get() {
            inner
                .preedit_sync_reentrant_ops
                .set(inner.preedit_sync_reentrant_ops.get().saturating_add(1));
        }
        #[cfg(not(test))]
        let _ = inner;
    }

    fn invalidate_overlay_cache_inner(inner: &Rc<LivePreviewInner>, queue_area_redraw: bool) {
        let was_valid = {
            let mut st = inner.state.borrow_mut();
            let prev = st.overlay_cache.valid;
            st.overlay_layout_gen = st.overlay_layout_gen.wrapping_add(1);
            st.overlay_cache.invalidate();
            prev
        };
        if queue_area_redraw
            && was_valid
            && let Some(area) = inner.overlay_area.upgrade()
        {
            area.queue_draw();
        }
    }

    fn queue_draw_inner(inner: &Rc<LivePreviewInner>) {
        Self::schedule_overlay_resample_inner(inner);
    }

    fn schedule_overlay_resample_inner(inner: &Rc<LivePreviewInner>) {
        {
            let st = inner.state.borrow();
            if st.overlay_resample_source.is_some() || st.preedit_active {
                return;
            }
        }
        let weak = Rc::downgrade(inner);
        let src = glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            inner.state.borrow_mut().overlay_resample_source = None;
            if inner.state.borrow().preedit_active {
                return;
            }
            Self::rebuild_overlay_cache_inner(&inner);
            if let Some(area) = inner.overlay_area.upgrade() {
                area.queue_draw();
            }
        });
        inner.state.borrow_mut().overlay_resample_source = Some(src);
    }

    fn rebuild_overlay_cache_inner(inner: &Rc<LivePreviewInner>) {
        Self::note_preedit_reentrant_op(inner);
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        let (vis_char_start, vis_char_end) = {
            let vis = view.visible_rect();
            let vh = view.height().max(vis.height()).max(240);
            let overscan = (vh / 2).clamp(120, 600);
            let (first_it, _) = view.line_at_y((vis.y() - overscan).max(0));
            let (last_it, _) = view.line_at_y((vis.y() + vis.height().max(vh) + overscan).max(0));
            let total_lines = buffer.line_count().max(1);
            let s_line = first_it.line().saturating_sub(2).max(0);
            let e_line = (last_it.line() + 2).min(total_lines - 1);
            let s_char = buffer
                .iter_at_line(s_line)
                .map(|it| it.offset().max(0) as usize)
                .unwrap_or(0);
            let mut e_it = buffer
                .iter_at_line(e_line)
                .unwrap_or_else(|| buffer.end_iter());
            if !e_it.ends_line() {
                e_it.forward_to_line_end();
            }
            (s_char, e_it.offset().max(0) as usize + 1)
        };
        let (mut cache, runs, inline_math, active_lines, find_exposed, owned, generation) = {
            let mut st = inner.state.borrow_mut();
            if !st.enabled {
                st.overlay_cache.clear();
                return;
            }
            let cache = std::mem::take(&mut st.overlay_cache);
            let r_lo = st
                .runs
                .partition_point(|&(_, e, _)| e < vis_char_start.saturating_sub(4096));
            let r_hi = st.runs.partition_point(|&(s, _, _)| s <= vis_char_end);
            let m_lo = st
                .inline_math
                .partition_point(|m| m.char_end < vis_char_start);
            let m_hi = st
                .inline_math
                .partition_point(|m| m.char_start <= vis_char_end);
            (
                cache,
                st.runs[r_lo..r_hi].to_vec(),
                st.inline_math[m_lo..m_hi].to_vec(),
                st.active_lines,
                st.find_exposed,
                st.owned_block_ranges.clone(),
                st.overlay_layout_gen,
            )
        };
        sample_live_preview_overlay_cache(
            &mut cache,
            &view,
            &buffer,
            &runs,
            &inline_math,
            active_lines,
            find_exposed,
            &owned,
            Some(&inner.list_boundaries),
        );
        cache.layout_key.layout_gen = generation;
        let mut st = inner.state.borrow_mut();
        if st.enabled && generation == st.overlay_layout_gen {
            st.overlay_cache = cache;
        }
    }

    fn emit_block_event(inner: &Rc<LivePreviewInner>, event: LivePreviewBlockEvent) {
        Self::note_preedit_reentrant_op(inner);
        let cb = inner.state.borrow().block_event_cb.clone();
        if let Some(cb) = cb {
            cb(event);
        }
    }

    fn notify_preedit_listeners(inner: &Rc<LivePreviewInner>, active: bool) {
        let listeners = inner.state.borrow().preedit_listeners.clone();
        for cb in listeners {
            cb(active);
        }
    }

    fn clear_preedit_flag_now(inner: &Rc<LivePreviewInner>) {
        let was_active = {
            let mut st = inner.state.borrow_mut();
            if let Some(src) = st.preedit_sync_source.take() {
                src.remove();
            }
            st.preedit_gen = st.preedit_gen.wrapping_add(1);
            st.preedit_line_range = None;
            std::mem::replace(&mut st.preedit_active, false)
        };
        if was_active {
            Self::notify_preedit_listeners(inner, false);
        }
    }

    fn force_reset_preedit_inner(inner: &Rc<LivePreviewInner>) {
        if !inner.state.borrow().preedit_active {
            return;
        }
        Self::set_preedit_active_inner(inner, false);
    }

    /// F-IME1：`GtkTextView::preedit-changed` 回调内禁止任何同步 `apply_tag`/`remove_tag`、
    /// `reconcile_visibility_inner`/`reposition_all_inner`/`line_yrange`/`move_overlay`/`queue_resize`，
    /// 仅轻量记录组合态、当前组合行与递增代号，并将实际重同步合并投递到 `idle_add_local_once`。
    fn set_preedit_active_inner(inner: &Rc<LivePreviewInner>, active: bool) {
        #[cfg(test)]
        let prev_in_cb = inner.in_preedit_callback.replace(true);
        struct PreeditCbGuard<'a> {
            inner: &'a LivePreviewInner,
            #[cfg(test)]
            prev: bool,
        }
        impl Drop for PreeditCbGuard<'_> {
            fn drop(&mut self) {
                #[cfg(test)]
                self.inner.in_preedit_callback.set(self.prev);
                #[cfg(not(test))]
                let _ = self.inner;
            }
        }
        let _cb_guard = PreeditCbGuard {
            inner,
            #[cfg(test)]
            prev: prev_in_cb,
        };

        let cur_line_range = if active {
            inner
                .buffer
                .upgrade()
                .map(|buf| current_active_line_range(&buf))
        } else {
            None
        };

        let (changed, preedit_gen) = {
            let mut st = inner.state.borrow_mut();
            let changed = st.preedit_active != active;
            st.preedit_active = active;
            if let Some(range) = cur_line_range {
                st.preedit_line_range = Some(match st.preedit_line_range {
                    Some((p0, p1)) => (p0.min(range.0), p1.max(range.1)),
                    None => range,
                });
            }
            if !changed {
                return;
            }
            st.preedit_gen = st.preedit_gen.wrapping_add(1);
            if let Some(old) = st.preedit_sync_source.take() {
                old.remove();
            }
            if active && let Some(old_ov) = st.overlay_resample_source.take() {
                old_ov.remove();
            }
            (true, st.preedit_gen)
        };
        if !changed {
            return;
        }
        Self::notify_preedit_listeners(inner, active);

        let weak = Rc::downgrade(inner);
        let src = glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            Self::flush_preedit_sync_idle(&inner, preedit_gen);
        });
        inner.state.borrow_mut().preedit_sync_source = Some(src);
    }

    fn flush_preedit_sync_idle(inner: &Rc<LivePreviewInner>, expected_gen: u64) {
        let (active, enabled, composing_range, deferred_runs, deferred_math, deferred_refold) = {
            let mut st = inner.state.borrow_mut();
            st.preedit_sync_source = None;
            if st.preedit_gen != expected_gen {
                return;
            }
            let active = st.preedit_active;
            let range = if active {
                st.preedit_line_range
            } else {
                st.preedit_line_range.take()
            };
            let (dr, dm, dref) = if !active {
                (
                    st.pending_deferred_dirty_lines.take(),
                    std::mem::take(&mut st.pending_deferred_inline_math),
                    std::mem::take(&mut st.pending_deferred_refold),
                )
            } else {
                (None, Vec::new(), false)
            };
            (active, st.enabled, range, dr, dm, dref)
        };
        if !enabled {
            return;
        }
        let Some(buffer) = inner.buffer.upgrade() else {
            return;
        };

        if active {
            let cur_range = composing_range.unwrap_or_else(|| current_active_line_range(&buffer));
            let (active_lines, find_exposed) = {
                let mut st = inner.state.borrow_mut();
                let next = Some(match st.active_lines {
                    Some((p0, p1)) => (p0.min(cur_range.0), p1.max(cur_range.1)),
                    None => cur_range,
                });
                st.active_lines = next;
                (next, st.find_exposed)
            };
            Self::emit_block_event(
                inner,
                LivePreviewBlockEvent::SyncVisibility {
                    enabled: true,
                    preedit_active: true,
                    active_lines,
                    find_exposed,
                },
            );
            Self::unfold_line_range(inner, &buffer, cur_range.0, cur_range.1);
        } else {
            let (active_lines, find_exposed) = {
                let st = inner.state.borrow();
                (st.active_lines, st.find_exposed)
            };
            Self::emit_block_event(
                inner,
                LivePreviewBlockEvent::SyncVisibility {
                    enabled: true,
                    preedit_active: false,
                    active_lines,
                    find_exposed,
                },
            );
            #[cfg(test)]
            inner.last_preedit_dirty_line_count.set(if deferred_refold {
                buffer.line_count() as usize
            } else {
                deferred_runs.map_or(0, |(first, last)| last - first + 1)
            });
            if deferred_refold {
                Self::refold_all_non_active(inner);
            } else {
                Self::sync_active_lines_inner(inner);
                if let Some((first, last)) = deferred_runs {
                    Self::preserve_viewport_inner(inner, None);
                    if first == 0 {
                        sync_first_line_no_top_pad(&buffer);
                    }
                    Self::refresh_non_active_line_range(inner, &buffer, first, last);
                    Self::emit_block_event(inner, LivePreviewBlockEvent::InlineLayoutChanged);
                }
                let mut math = deferred_math;
                math.sort_unstable();
                math.dedup();
                for line in math {
                    Self::refresh_non_active_line_range(inner, &buffer, line, line);
                }
            }
            Self::queue_draw_inner(inner);
        }
    }

    fn on_after_insert(
        inner: &Rc<LivePreviewInner>,
        buffer: &gtk4::TextBuffer,
        location_after: &gtk4::TextIter,
        text: &str,
    ) {
        let inserted_chars = text.chars().count();
        let insert_pos = (location_after.offset().max(0) as usize).saturating_sub(inserted_chars);
        let added_nl = text.bytes().filter(|&b| b == b'\n').count();
        let edited_line = buffer.iter_at_offset(insert_pos as i32).line().max(0) as usize;
        drop(inner.list_boundaries.borrow_mut().split_off(&edited_line));
        let (enabled, preedit, should_refold_edited) = {
            let mut st = inner.state.borrow_mut();
            st.known_char_count = buffer.char_count().max(0) as usize;
            if inserted_chars > 0 {
                shift_runs_for_insert_preserve(&mut st.runs, insert_pos, inserted_chars);
                shift_inline_math_for_insert(&mut st.inline_math, insert_pos, inserted_chars, text);
            }
            shift_line_range_for_insert(&mut st.active_lines, edited_line, added_nl);
            shift_line_range_for_insert(&mut st.find_exposed, edited_line, added_nl);
            if st.enabled && st.preedit_active {
                shift_line_range_for_insert(
                    &mut st.pending_deferred_dirty_lines,
                    edited_line,
                    added_nl,
                );
                merge_dirty_lines(
                    &mut st.pending_deferred_dirty_lines,
                    edited_line,
                    edited_line + added_nl,
                );
            }
            let non_active_edit =
                st.enabled && !is_line_expanded(edited_line, st.active_lines, st.find_exposed);
            (st.enabled, st.preedit_active, non_active_edit)
        };
        if edited_line == 0 && !preedit {
            sync_first_line_no_top_pad(buffer);
        }
        if !enabled {
            return;
        }
        Self::emit_block_event(
            inner,
            LivePreviewBlockEvent::BufferLinesEdited {
                first_line: edited_line,
                last_affected_line: edited_line + added_nl,
                line_delta: added_nl as isize,
            },
        );
        if preedit {
            return;
        }
        Self::invalidate_overlay_cache_inner(inner, true);
        let last_edited = edited_line + added_nl;
        if should_refold_edited {
            // 例如在非活动行一键点击切换任务复选框或程序化调整父级缩进：立即重应用该行隐藏/遮罩，避免等待 260ms 闪现源码
            for line in edited_line..=last_edited {
                Self::fold_single_line(inner, buffer, line);
            }
            if added_nl <= LARGE_RANGE_LINE_THRESHOLD {
                Self::sync_following_list_block(inner, buffer, last_edited + 1);
            }
        } else if added_nl <= LARGE_RANGE_LINE_THRESHOLD {
            for line in edited_line..=last_edited {
                Self::sync_hang_single_line(inner, buffer, line, true, None);
            }
            // 父级列表缩进改动（Tab / 空格 / 回车）：自动同步后续连续列表项的深度与缩进
            Self::sync_following_list_block(inner, buffer, last_edited + 1);
        }
        Self::sync_active_lines_inner(inner);
        Self::queue_draw_inner(inner);
    }

    fn on_after_delete(inner: &Rc<LivePreviewInner>, buffer: &gtk4::TextBuffer) {
        let total_chars = buffer.char_count().max(0) as usize;
        let (enabled, preedit, deleted_span) = {
            let mut st = inner.state.borrow_mut();
            st.known_char_count = total_chars;
            let mut span = None;
            if let Some((del_start, del_end, del_nl)) = st.pending_delete.take() {
                if total_chars == 0 {
                    st.runs.clear();
                    st.inline_math.clear();
                    st.active_lines = None;
                    st.find_exposed = None;
                    st.folded_any = false;
                    span = Some((0usize, del_nl, -(del_nl as isize)));
                } else {
                    shift_applied_runs_for_delete(&mut st.runs, del_start, del_end);
                    shift_inline_math_for_delete(&mut st.inline_math, del_start, del_end);
                    let del_line = buffer.iter_at_offset(del_start as i32).line().max(0) as usize;
                    span = Some((del_line, del_line + del_nl, -(del_nl as isize)));
                    if del_nl > 0 {
                        let max_line = buffer.line_count().max(1) as usize - 1;
                        shift_line_range_for_delete(
                            &mut st.active_lines,
                            del_line,
                            del_nl,
                            max_line,
                        );
                        shift_line_range_for_delete(
                            &mut st.find_exposed,
                            del_line,
                            del_nl,
                            max_line,
                        );
                    }
                }
            }
            if let Some((line, _, _)) = span {
                drop(inner.list_boundaries.borrow_mut().split_off(&line));
            }
            if st.enabled
                && st.preedit_active
                && let Some((line, _, delta)) = span
            {
                let max_line = buffer.line_count().max(1) as usize - 1;
                shift_line_range_for_delete(
                    &mut st.pending_deferred_dirty_lines,
                    line,
                    delta.unsigned_abs(),
                    max_line,
                );
                merge_dirty_lines(&mut st.pending_deferred_dirty_lines, line, line);
            }
            (st.enabled, st.preedit_active, span)
        };
        if deleted_span.is_some_and(|(first_line, _, _)| first_line == 0) && !preedit {
            sync_first_line_no_top_pad(buffer);
        }
        if !enabled {
            return;
        }
        if let Some((first_line, last_affected_line, line_delta)) = deleted_span {
            Self::emit_block_event(
                inner,
                LivePreviewBlockEvent::BufferLinesEdited {
                    first_line,
                    last_affected_line,
                    line_delta,
                },
            );
            if preedit {
                return;
            }
            Self::invalidate_overlay_cache_inner(inner, true);
            if total_chars > 0 {
                let expanded = {
                    let st = inner.state.borrow();
                    is_line_expanded(first_line, st.active_lines, st.find_exposed)
                };
                if expanded {
                    Self::sync_hang_single_line(inner, buffer, first_line, true, None);
                } else {
                    Self::fold_single_line(inner, buffer, first_line);
                }
                Self::sync_following_list_block(inner, buffer, first_line + 1);
            }
        }
        Self::sync_active_lines_inner(inner);
        Self::queue_draw_inner(inner);
    }

    fn sync_active_lines_inner(inner: &Rc<LivePreviewInner>) {
        if inner.reentrant_guard.get() || inner.pause_cursor_reflow.get() {
            return;
        }
        let Some(buffer) = inner.buffer.upgrade() else {
            return;
        };
        let next = current_active_line_range(&buffer);
        let (enabled, preedit, prev, exposed) = {
            let mut st = inner.state.borrow_mut();
            if !st.enabled {
                return;
            }
            if st.preedit_active {
                // 输入法组合态期间不折叠任何已展开行，仅确保当前光标行处于展开态
                let prev = st.active_lines;
                let expanded_union = match prev {
                    Some((p0, p1)) => (p0.min(next.0), p1.max(next.1)),
                    None => next,
                };
                st.active_lines = Some(expanded_union);
                (true, true, prev, st.find_exposed)
            } else {
                let prev = st.active_lines;
                if prev == Some(next) {
                    return;
                }
                st.active_lines = Some(next);
                (true, false, prev, st.find_exposed)
            }
        };
        if !enabled {
            return;
        }
        if !preedit {
            let caret = buffer.iter_at_mark(&buffer.get_insert());
            Self::preserve_viewport_inner(inner, Some(&caret));
            Self::invalidate_overlay_cache_inner(inner, true);
        }
        inner.reentrant_guard.set(true);

        let effective_active = inner.state.borrow().active_lines;
        Self::emit_block_event(
            inner,
            LivePreviewBlockEvent::SyncVisibility {
                enabled,
                preedit_active: preedit,
                active_lines: effective_active,
                find_exposed: exposed,
            },
        );

        if preedit {
            Self::unfold_line_range(inner, &buffer, next.0, next.1);
            inner.reentrant_guard.set(false);
            Self::queue_draw_inner(inner);
            return;
        }

        let total_lines = buffer.line_count().max(1) as usize;
        let max_line = total_lines - 1;
        let (n0, n1) = (next.0.min(max_line), next.1.min(max_line));

        // 1. 展开新进入活动区间的行（大选区 / Ctrl+A 走单次区间 remove_tag 快路径）
        match prev {
            None => {
                Self::unfold_line_range(inner, &buffer, n0, n1);
            }
            Some((raw_p0, raw_p1)) => {
                let p0 = raw_p0.min(max_line);
                let p1 = raw_p1.min(max_line).max(p0);
                let next_span = n1.saturating_sub(n0) + 1;
                if next_span > LARGE_RANGE_LINE_THRESHOLD {
                    // Ctrl+A 或大跨行选区：单次区间移除标签，避免逐行循环
                    Self::unfold_line_range(inner, &buffer, n0, n1);
                } else {
                    // 仅展开 next \ prev
                    if n0 < p0 {
                        let hi = n1.min(p0 - 1);
                        Self::unfold_line_range(inner, &buffer, n0, hi);
                    }
                    if n1 > p1 {
                        let lo = n0.max(p1 + 1);
                        Self::unfold_line_range(inner, &buffer, lo, n1);
                    }
                }

                // 2. 折叠退出活动区间的行（prev \ next）
                let mut fold_segments: [(usize, usize); 2] = [(1, 0), (1, 0)];
                let mut seg_count = 0usize;
                if p0 < n0 {
                    let hi = p1.min(n0 - 1);
                    fold_segments[seg_count] = (p0, hi);
                    seg_count += 1;
                }
                if p1 > n1 {
                    let lo = p0.max(n1 + 1);
                    fold_segments[seg_count] = (lo, p1);
                    seg_count += 1;
                }
                for &(f0, f1) in &fold_segments[..seg_count] {
                    let count = f1.saturating_sub(f0) + 1;
                    if count > LARGE_RANGE_LINE_THRESHOLD {
                        Self::fold_line_range_sequential(inner, &buffer, f0, f1);
                    } else {
                        for line in f0..=f1 {
                            if !is_line_expanded(line, Some((n0, n1)), exposed) {
                                Self::fold_single_line(inner, &buffer, line);
                            }
                        }
                    }
                }
            }
        }

        inner.reentrant_guard.set(false);
        Self::emit_block_event(inner, LivePreviewBlockEvent::InlineLayoutChanged);
        inner.viewport_anchor.settle_soon();
        Self::queue_draw_inner(inner);
    }

    fn refold_all_non_active(inner: &Rc<LivePreviewInner>) {
        let Some(buffer) = inner.buffer.upgrade() else {
            return;
        };
        let active = current_active_line_range(&buffer);
        let (enabled, preedit, exposed) = {
            let mut st = inner.state.borrow_mut();
            st.known_char_count = buffer.char_count().max(0) as usize;
            st.active_lines = Some(active);
            if st.preedit_active {
                st.pending_deferred_refold = true;
                return;
            }
            st.folded_any = true;
            (st.enabled, st.preedit_active, st.find_exposed)
        };
        Self::clear_all_live_tags(inner, &buffer);
        let total_lines = buffer.line_count().max(1) as usize;
        Self::fold_line_range_sequential(inner, &buffer, 0, total_lines - 1);
        Self::emit_block_event(
            inner,
            LivePreviewBlockEvent::Refolded {
                enabled,
                preedit_active: preedit,
                active_lines: Some(active),
                find_exposed: exposed,
            },
        );
    }

    fn refresh_non_active_line_range(
        inner: &Rc<LivePreviewInner>,
        buffer: &gtk4::TextBuffer,
        first_line: usize,
        last_line: usize,
    ) {
        #[cfg(test)]
        INLINE_MATH_REFRESH_LINES.with(|log| log.borrow_mut().push((first_line, last_line)));
        let total_lines = buffer.line_count().max(1) as usize;
        let f0 = first_line.min(total_lines - 1);
        let f1 = last_line.min(total_lines - 1);
        if f1 < f0 {
            return;
        }
        let span = f1 - f0 + 1;
        let (active, exposed) = {
            let st = inner.state.borrow();
            (st.active_lines, st.find_exposed)
        };
        if span <= LARGE_RANGE_LINE_THRESHOLD {
            for line in f0..=f1 {
                if !is_line_expanded(line, active, exposed) {
                    Self::fold_single_line(inner, buffer, line);
                } else {
                    Self::sync_hang_single_line(inner, buffer, line, true, None);
                }
            }
        } else {
            Self::fold_line_range_sequential(inner, buffer, f0, f1);
        }
    }

    fn clear_all_live_tags(inner: &Rc<LivePreviewInner>, buffer: &gtk4::TextBuffer) {
        Self::note_preedit_reentrant_op(inner);
        let start = buffer.start_iter();
        let end = buffer.end_iter();
        if let Some(tag) = inner.live_hidden.upgrade() {
            buffer.remove_tag(&tag, &start, &end);
        }
        if let Some(tag) = inner.live_masked.upgrade() {
            buffer.remove_tag(&tag, &start, &end);
        }
        if let Some(tag) = inner.blank_line.upgrade() {
            buffer.remove_tag(&tag, &start, &end);
        }
        if let Some(tag) = inner.live_bullet_spacing.upgrade() {
            buffer.remove_tag(&tag, &start, &end);
        }
        if let Some(tag) = inner.live_task_unchecked_spacing.upgrade() {
            buffer.remove_tag(&tag, &start, &end);
        }
        if let Some(tag) = inner.live_task_checked_spacing.upgrade() {
            buffer.remove_tag(&tag, &start, &end);
        }
        if let Some(tag) = inner.live_math_fallback.upgrade() {
            buffer.remove_tag(&tag, &start, &end);
        }
        if let Some(tag) = inner.callout_icon_indent.upgrade() {
            buffer.remove_tag(&tag, &start, &end);
        }
        if let Some(tag) = inner.task_done_text.upgrade() {
            buffer.remove_tag(&tag, &start, &end);
        }
        let (list_tags, math_w_tags, math_vpad_tags): (
            Vec<gtk4::TextTag>,
            Vec<gtk4::TextTag>,
            Vec<gtk4::TextTag>,
        ) = {
            let st = inner.state.borrow();
            (
                st.list_tag_pool.values().cloned().collect(),
                st.math_w_tag_pool.values().cloned().collect(),
                st.math_vpad_tag_pool.values().cloned().collect(),
            )
        };
        for tag in list_tags {
            buffer.remove_tag(&tag, &start, &end);
        }
        for tag in math_w_tags {
            buffer.remove_tag(&tag, &start, &end);
        }
        for tag in math_vpad_tags {
            buffer.remove_tag(&tag, &start, &end);
        }
    }

    fn unfold_line_range(
        inner: &Rc<LivePreviewInner>,
        buffer: &gtk4::TextBuffer,
        first_line: usize,
        last_line: usize,
    ) {
        Self::note_preedit_reentrant_op(inner);
        if last_line < first_line {
            return;
        }
        let total_lines = buffer.line_count().max(1) as usize;
        let f0 = first_line.min(total_lines - 1);
        let f1 = last_line.min(total_lines - 1);
        let Some(start) = buffer.iter_at_line(f0 as i32) else {
            return;
        };
        let Some(mut end) = buffer.iter_at_line(f1 as i32) else {
            return;
        };
        if !end.ends_line() {
            let _ = end.forward_to_line_end();
        }
        let mut end_incl_nl = end;
        if !end_incl_nl.is_end() && end_incl_nl.char() == '\n' {
            let _ = end_incl_nl.forward_char();
        }
        let tags = LiveLineTagSet::from_inner(inner);
        let large_range = f1 - f0 >= LARGE_RANGE_LINE_THRESHOLD;
        {
            let st = inner.state.borrow();
            tags.clear_range(
                buffer,
                &start,
                &end_incl_nl,
                true,
                large_range,
                &st.math_w_tag_pool,
                &st.math_vpad_tag_pool,
            );
        }
        if !large_range {
            for line in f0..=f1 {
                Self::sync_hang_single_line(inner, buffer, line, true, None);
            }
        }
    }

    fn fold_single_line(inner: &Rc<LivePreviewInner>, buffer: &gtk4::TextBuffer, line_idx: usize) {
        Self::note_preedit_reentrant_op(inner);
        if is_line_in_ranges(line_idx, &inner.state.borrow().owned_block_ranges) {
            return;
        }
        let Some(line_start_iter) = buffer.iter_at_line(line_idx as i32) else {
            return;
        };
        let (line_start, line_end_iter, line_text) =
            line_text_without_newline(buffer, &line_start_iter);
        let mut line_end_incl_nl = line_end_iter;
        if !line_end_incl_nl.is_end() && line_end_incl_nl.char() == '\n' {
            let _ = line_end_incl_nl.forward_char();
        }
        let tags = LiveLineTagSet::from_inner(inner);
        let codeblock_tag = inner.codeblock_tag.upgrade();
        let frontmatter_tag = inner.frontmatter_tag.upgrade();
        {
            let st = inner.state.borrow();
            tags.clear_range(
                buffer,
                &line_start_iter,
                &line_end_incl_nl,
                true,
                false,
                &st.math_w_tag_pool,
                &st.math_vpad_tag_pool,
            );
        }
        if line_text.trim().is_empty() {
            apply_list_tag_to_line(buffer, &line_start_iter, &line_end_iter, None);
            let end_nl_off = line_end_incl_nl.offset().max(0) as usize;
            let st = inner.state.borrow();
            let in_protected = is_line_in_protected_block(
                runs_for_line(&st.runs, line_start, end_nl_off),
                &line_start_iter,
                codeblock_tag.as_ref(),
                frontmatter_tag.as_ref(),
            );
            apply_blank_line_tag_if_needed(
                buffer,
                tags.blank.as_ref(),
                &line_start_iter,
                &line_end_incl_nl,
                false,
                in_protected,
            );
            return;
        }
        let line_end = line_start + line_text.chars().count();
        let view_opt = inner.view.upgrade();
        let col_w = view_opt
            .as_ref()
            .map(|view| current_edit_column_width(inner, view))
            .unwrap_or(720);
        let plan = {
            let mut st = inner.state.borrow_mut();
            let LivePreviewState {
                ref runs,
                ref inline_math,
                ref mut math_w_tag_pool,
                ref mut math_vpad_tag_pool,
                ref mut dollar_metrics_cache,
                ref mut max_cached_math_w,
                ..
            } = *st;
            let line_runs = runs_for_line(runs, line_start, line_end);
            let line_math = inline_math_for_line(inline_math, line_start, line_end);
            let plan =
                analyze_line_live_preview_with_math(line_start, &line_text, line_runs, line_math);
            apply_line_plan_tags(
                buffer,
                &line_start_iter,
                &line_end_iter,
                line_start,
                &plan,
                tags.hidden.as_ref(),
                tags.masked.as_ref(),
                tags.bullet_sp.as_ref(),
                tags.task_un_sp.as_ref(),
                tags.task_ck_sp.as_ref(),
                tags.math_fb.as_ref(),
                tags.callout_icon_indent.as_ref(),
                tags.task_done_text.as_ref(),
            );
            if !line_math.is_empty()
                && let Some(ref view) = view_opt
            {
                apply_line_math_tags(
                    view,
                    buffer,
                    &line_start_iter,
                    &line_end_iter,
                    line_idx,
                    line_start,
                    line_end,
                    col_w,
                    line_runs,
                    line_math,
                    math_w_tag_pool,
                    math_vpad_tag_pool,
                    dollar_metrics_cache,
                    max_cached_math_w,
                );
            }
            plan
        };
        Self::sync_hang_single_line(inner, buffer, line_idx, false, Some(&plan));
    }

    /// 顺序单游标扫描折叠区间：避免在大文档初载或大选区收缩时反复调用 `iter_at_line` 与二分查找。
    fn fold_line_range_sequential(
        inner: &Rc<LivePreviewInner>,
        buffer: &gtk4::TextBuffer,
        first_line: usize,
        last_line: usize,
    ) {
        let total_lines = buffer.line_count().max(1) as usize;
        let f0 = first_line.min(total_lines - 1);
        let f1 = last_line.min(total_lines - 1);
        if f1 < f0 {
            return;
        }
        let Some(mut line_iter) = buffer.iter_at_line(f0 as i32) else {
            return;
        };
        let view_opt = inner.view.upgrade();
        let col_w = view_opt
            .as_ref()
            .map(|view| current_edit_column_width(inner, view))
            .unwrap_or(720);
        let tags = LiveLineTagSet::from_inner(inner);
        let codeblock_tag = inner.codeblock_tag.upgrade();
        let frontmatter_tag = inner.frontmatter_tag.upgrade();
        let mut st = inner.state.borrow_mut();
        st.last_col_w = col_w;
        let LivePreviewState {
            active_lines,
            find_exposed,
            font_size,
            ref runs,
            ref inline_math,
            ref owned_block_ranges,
            ref mut list_tag_pool,
            ref mut math_w_tag_pool,
            ref mut math_vpad_tag_pool,
            ref mut dollar_metrics_cache,
            ref mut prefix_width_cache,
            ref mut max_cached_prefix_w,
            ref mut max_cached_math_w,
            ..
        } = *st;
        let mut list_stack = seed_list_stack_before_line(
            buffer,
            runs,
            owned_block_ranges,
            f0,
            Some(&inner.list_boundaries),
        );
        let first_char = line_iter.offset().max(0) as usize;
        let mut run_cursor = runs.partition_point(|&(_, e, _)| e <= first_char);
        let mut math_cursor = inline_math.partition_point(|m| m.char_end <= first_char);

        for line_idx in f0..=f1 {
            let line_start = line_iter.offset().max(0) as usize;
            let mut line_end_iter = line_iter;
            if !line_end_iter.ends_line() {
                let _ = line_end_iter.forward_to_line_end();
            }
            let line_end = line_end_iter.offset().max(0) as usize;
            let mut line_end_incl_nl = line_end_iter;
            if !line_end_incl_nl.is_end() && line_end_incl_nl.char() == '\n' {
                let _ = line_end_incl_nl.forward_char();
            }
            let line_end_nl_off = line_end_incl_nl.offset().max(0) as usize;

            while run_cursor < runs.len() && runs[run_cursor].1 <= line_start {
                run_cursor += 1;
            }
            let mut run_end = run_cursor;
            while run_end < runs.len() && runs[run_end].0 < line_end {
                run_end += 1;
            }
            let mut run_end_nl = run_end;
            while run_end_nl < runs.len() && runs[run_end_nl].0 < line_end_nl_off {
                run_end_nl += 1;
            }
            while math_cursor < inline_math.len() && inline_math[math_cursor].char_end <= line_start
            {
                math_cursor += 1;
            }
            let mut math_end = math_cursor;
            while math_end < inline_math.len() && inline_math[math_end].char_start < line_end {
                math_end += 1;
            }

            let owned = is_line_in_ranges(line_idx, owned_block_ranges);
            let expanded = is_line_expanded(line_idx, active_lines, find_exposed);

            if owned {
                list_stack.reset();
                if let Some(ref btag) = tags.blank {
                    buffer.remove_tag(btag, &line_iter, &line_end_incl_nl);
                }
            } else if line_end > line_start {
                let line_runs = &runs[run_cursor..run_end];
                let line_math = &inline_math[math_cursor..math_end];
                let line_text = buffer.text(&line_iter, &line_end_iter, true);
                let in_protected = is_line_in_protected_block(
                    &runs[run_cursor..run_end_nl],
                    &line_iter,
                    codeblock_tag.as_ref(),
                    frontmatter_tag.as_ref(),
                );
                if line_text.trim().is_empty() {
                    let _ = list_stack.feed_line(line_text.as_str(), in_protected, None);
                    apply_list_tag_to_line(buffer, &line_iter, &line_end_iter, None);
                    tags.clear_range(
                        buffer,
                        &line_iter,
                        &line_end_incl_nl,
                        true,
                        false,
                        math_w_tag_pool,
                        math_vpad_tag_pool,
                    );
                    apply_blank_line_tag_if_needed(
                        buffer,
                        tags.blank.as_ref(),
                        &line_iter,
                        &line_end_incl_nl,
                        expanded,
                        in_protected,
                    );
                    if line_idx < f1 && !line_iter.forward_line() {
                        break;
                    }
                    continue;
                }
                if let Some(ref btag) = tags.blank {
                    buffer.remove_tag(btag, &line_iter, &line_end_incl_nl);
                }
                let list_info = list_stack.feed_line(line_text.as_str(), in_protected, None);

                let plan = if !expanded {
                    tags.clear_range(
                        buffer,
                        &line_iter,
                        &line_end_incl_nl,
                        false,
                        false,
                        math_w_tag_pool,
                        math_vpad_tag_pool,
                    );
                    if run_end > run_cursor || list_info.is_some() || !line_math.is_empty() {
                        let p = analyze_line_live_preview_with_math(
                            line_start,
                            line_text.as_str(),
                            line_runs,
                            line_math,
                        );
                        apply_line_plan_tags(
                            buffer,
                            &line_iter,
                            &line_end_iter,
                            line_start,
                            &p,
                            tags.hidden.as_ref(),
                            tags.masked.as_ref(),
                            tags.bullet_sp.as_ref(),
                            tags.task_un_sp.as_ref(),
                            tags.task_ck_sp.as_ref(),
                            tags.math_fb.as_ref(),
                            tags.callout_icon_indent.as_ref(),
                            tags.task_done_text.as_ref(),
                        );
                        if !line_math.is_empty()
                            && let Some(ref view) = view_opt
                        {
                            apply_line_math_tags(
                                view,
                                buffer,
                                &line_iter,
                                &line_end_iter,
                                line_idx,
                                line_start,
                                line_end,
                                col_w,
                                line_runs,
                                line_math,
                                math_w_tag_pool,
                                math_vpad_tag_pool,
                                dollar_metrics_cache,
                                max_cached_math_w,
                            );
                        }
                        Some(p)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(ref view) = view_opt {
                    apply_edit_list_hang_tag(
                        view,
                        buffer,
                        &line_iter,
                        &line_end_iter,
                        font_size,
                        col_w,
                        line_start,
                        line_text.as_str(),
                        list_info,
                        line_runs,
                        expanded,
                        plan.as_ref(),
                        list_tag_pool,
                        prefix_width_cache,
                        max_cached_prefix_w,
                    );
                }
            } else {
                let in_protected = is_line_in_protected_block(
                    &runs[run_cursor..run_end_nl],
                    &line_iter,
                    codeblock_tag.as_ref(),
                    frontmatter_tag.as_ref(),
                );
                let _ = list_stack.feed_line("", in_protected, None);
                apply_list_tag_to_line(buffer, &line_iter, &line_end_iter, None);
                tags.clear_range(
                    buffer,
                    &line_iter,
                    &line_end_incl_nl,
                    true,
                    false,
                    math_w_tag_pool,
                    math_vpad_tag_pool,
                );
                apply_blank_line_tag_if_needed(
                    buffer,
                    tags.blank.as_ref(),
                    &line_iter,
                    &line_end_incl_nl,
                    expanded,
                    in_protected,
                );
            }

            if line_idx < f1 && !line_iter.forward_line() {
                break;
            }
        }
    }

    fn refresh_inline_math_lines(inner: &Rc<LivePreviewInner>, buffer: &gtk4::TextBuffer) {
        let total_chars = buffer.char_count().max(0) as usize;
        let total_lines = buffer.line_count().max(1) as usize;
        let (active, exposed, lines_to_fold) = {
            let st = inner.state.borrow();
            let mut lines = Vec::new();
            for item in &st.inline_math {
                let l = (buffer
                    .iter_at_offset(item.char_start.min(total_chars) as i32)
                    .line()
                    .max(0) as usize)
                    .min(total_lines - 1);
                if lines.last() != Some(&l) {
                    lines.push(l);
                }
            }
            (st.active_lines, st.find_exposed, lines)
        };
        for line in lines_to_fold {
            if !is_line_expanded(line, active, exposed) {
                Self::fold_single_line(inner, buffer, line);
            }
        }
    }

    pub(crate) fn column_width_callback(&self) -> impl Fn(i32) + use<> {
        let weak = Rc::downgrade(&self.inner);
        move |width| {
            if let Some(inner) = weak.upgrade() {
                inner.host_column_width.set(width);
                Self::on_column_width_maybe_changed(&inner, Some(width));
            }
        }
    }

    fn on_column_width_maybe_changed(inner: &Rc<LivePreviewInner>, width: Option<i32>) {
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        let col_w = width.unwrap_or_else(|| current_edit_column_width(inner, &view));
        let (needs_list_refresh, needs_math_refresh, invalidated) = {
            let mut st = inner.state.borrow_mut();
            let prev = st.last_col_w;
            let was_valid = st.overlay_cache.valid;
            let width_changed = col_w != prev;
            if st.enabled && width_changed {
                st.overlay_cache.invalidate();
            }
            if !st.enabled || !st.folded_any || (col_w - prev).abs() < 8 {
                (false, false, st.enabled && width_changed && was_valid)
            } else {
                st.last_col_w = col_w;
                let prev_cap = (f64::from(prev.max(120)) * 0.45).round() as i32;
                let next_cap = (f64::from(col_w.max(120)) * 0.45).round() as i32;
                let list_refresh = st.max_cached_prefix_w > prev_cap.min(next_cap)
                    || !st.list_tag_pool.is_empty() && (prev < 420 || col_w < 420);
                let prev_math_cap = (prev - 16).max(80);
                let next_math_cap = (col_w - 16).max(80);
                let math_refresh = !st.inline_math.is_empty()
                    && st.max_cached_math_w >= prev_math_cap.min(next_math_cap);
                (list_refresh, math_refresh, was_valid)
            }
        };
        if invalidated && let Some(area) = inner.overlay_area.upgrade() {
            area.queue_draw();
        }
        if needs_list_refresh || needs_math_refresh {
            Self::preserve_viewport_inner(inner, None);
        }
        if let Some(buffer) = inner.buffer.upgrade() {
            if needs_list_refresh {
                let total_lines = buffer.line_count().max(1) as usize;
                Self::refresh_hang_all_lines(inner, &buffer, 0, total_lines - 1);
            }
            if needs_math_refresh {
                Self::refresh_inline_math_lines(inner, &buffer);
            }
        }
    }

    fn refresh_hang_all_lines(
        inner: &Rc<LivePreviewInner>,
        buffer: &gtk4::TextBuffer,
        first_line: usize,
        last_line: usize,
    ) {
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        let total_lines = buffer.line_count().max(1) as usize;
        #[cfg(test)]
        if first_line == 0 && last_line.saturating_add(1) >= total_lines {
            TYPOGRAPHY_FULL_SCAN_COUNT.with(|c| c.set(c.get() + 1));
        }
        let f0 = first_line.min(total_lines - 1);
        let f1 = last_line.min(total_lines - 1);
        if f1 < f0 {
            return;
        }
        let Some(mut line_iter) = buffer.iter_at_line(f0 as i32) else {
            return;
        };
        let col_w = current_edit_column_width(inner, &view);
        let mut st = inner.state.borrow_mut();
        st.last_col_w = col_w;
        let LivePreviewState {
            active_lines,
            find_exposed,
            font_size,
            ref runs,
            ref owned_block_ranges,
            ref mut list_tag_pool,
            ref mut prefix_width_cache,
            ref mut max_cached_prefix_w,
            ..
        } = *st;
        let mut list_stack = seed_list_stack_before_line(
            buffer,
            runs,
            owned_block_ranges,
            f0,
            Some(&inner.list_boundaries),
        );
        let first_char = line_iter.offset().max(0) as usize;
        let mut run_cursor = runs.partition_point(|&(_, e, _)| e <= first_char);

        for line_idx in f0..=f1 {
            let line_start = line_iter.offset().max(0) as usize;
            let mut line_end_iter = line_iter;
            if !line_end_iter.ends_line() {
                let _ = line_end_iter.forward_to_line_end();
            }
            let line_end = line_end_iter.offset().max(0) as usize;
            while run_cursor < runs.len() && runs[run_cursor].1 <= line_start {
                run_cursor += 1;
            }
            let mut run_end = run_cursor;
            while run_end < runs.len() && runs[run_end].0 < line_end {
                run_end += 1;
            }
            if is_line_in_ranges(line_idx, owned_block_ranges) {
                list_stack.reset();
            } else if line_end > line_start {
                let line_text = buffer.text(&line_iter, &line_end_iter, true);
                let line_runs = &runs[run_cursor..run_end];
                let in_protected = line_runs
                    .iter()
                    .any(|&(_, _, m)| (m & PROTECTED_BLOCK_MASK) != 0);
                let list_info = list_stack.feed_line(line_text.as_str(), in_protected, None);
                let expanded = is_line_expanded(line_idx, active_lines, find_exposed);
                let plan = if !expanded && list_info.is_some() {
                    Some(analyze_line_live_preview(
                        line_start,
                        line_text.as_str(),
                        line_runs,
                    ))
                } else {
                    None
                };
                apply_edit_list_hang_tag(
                    &view,
                    buffer,
                    &line_iter,
                    &line_end_iter,
                    font_size,
                    col_w,
                    line_start,
                    line_text.as_str(),
                    list_info,
                    line_runs,
                    expanded,
                    plan.as_ref(),
                    list_tag_pool,
                    prefix_width_cache,
                    max_cached_prefix_w,
                );
            } else {
                let _ = list_stack.feed_line("", false, None);
                apply_list_tag_to_line(buffer, &line_iter, &line_end_iter, None);
            }
            if line_idx < f1 && !line_iter.forward_line() {
                break;
            }
        }
    }

    fn sync_following_list_block(
        inner: &Rc<LivePreviewInner>,
        buffer: &gtk4::TextBuffer,
        start_line: usize,
    ) {
        let total_lines = buffer.line_count().max(1) as usize;
        if start_line >= total_lines {
            return;
        }
        let mut last_list_line = None;
        for line in start_line..total_lines {
            if is_line_in_ranges(line, &inner.state.borrow().owned_block_ranges) {
                break;
            }
            let Some(it) = buffer.iter_at_line(line as i32) else {
                break;
            };
            let (_, _, txt) = line_text_without_newline(buffer, &it);
            if parse_list_line(&txt).is_some() {
                last_list_line = Some(line);
                continue;
            }
            let (_, indent_cols, is_blank) = inspect_line_quote_and_indent(&txt);
            if is_blank || indent_cols > 0 {
                continue;
            }
            break;
        }
        if let Some(end_line) = last_list_line {
            Self::refresh_hang_all_lines(inner, buffer, start_line, end_line);
        }
    }

    fn sync_hang_single_line(
        inner: &Rc<LivePreviewInner>,
        buffer: &gtk4::TextBuffer,
        line_idx: usize,
        expanded: bool,
        plan_hint: Option<&LinePreviewPlan>,
    ) {
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        let Some(line_start_iter) = buffer.iter_at_line(line_idx as i32) else {
            return;
        };
        let (line_start, line_end_iter, line_text) =
            line_text_without_newline(buffer, &line_start_iter);
        if line_text.is_empty() {
            apply_list_tag_to_line(buffer, &line_start_iter, &line_end_iter, None);
            return;
        }
        let col_w = current_edit_column_width(inner, &view);
        let line_end = line_start + line_text.chars().count();
        let mut st = inner.state.borrow_mut();
        if is_line_in_ranges(line_idx, &st.owned_block_ranges) {
            return;
        }
        let LivePreviewState {
            font_size,
            ref runs,
            ref owned_block_ranges,
            ref mut list_tag_pool,
            ref mut prefix_width_cache,
            ref mut max_cached_prefix_w,
            ..
        } = *st;
        let line_runs = runs_for_line(runs, line_start, line_end);
        let in_protected = line_runs
            .iter()
            .any(|&(_, _, m)| (m & PROTECTED_BLOCK_MASK) != 0);
        let parsed_opt = if in_protected {
            None
        } else {
            parse_list_line(&line_text)
        };
        let list_info = parsed_opt.map(|parsed| {
            let depth = compute_edit_list_depth_at_line(
                buffer,
                runs,
                owned_block_ranges,
                line_idx,
                &parsed,
                &inner.list_boundaries,
            );
            (parsed, depth)
        });
        let owned_plan;
        let plan_ref = if expanded || list_info.is_none() {
            None
        } else if let Some(hint) = plan_hint {
            Some(hint)
        } else {
            owned_plan = analyze_line_live_preview(line_start, &line_text, line_runs);
            Some(&owned_plan)
        };
        apply_edit_list_hang_tag(
            &view,
            buffer,
            &line_start_iter,
            &line_end_iter,
            font_size,
            col_w,
            line_start,
            &line_text,
            list_info,
            line_runs,
            expanded,
            plan_ref,
            list_tag_pool,
            prefix_width_cache,
            max_cached_prefix_w,
        );
    }
}

fn is_line_in_protected_block(
    line_runs: &[(usize, usize, u32)],
    line_iter: &gtk4::TextIter,
    codeblock_tag: Option<&gtk4::TextTag>,
    frontmatter_tag: Option<&gtk4::TextTag>,
) -> bool {
    line_runs
        .iter()
        .any(|&(_, _, m)| (m & PROTECTED_BLOCK_MASK) != 0)
        || codeblock_tag.is_some_and(|t| line_iter.has_tag(t))
        || frontmatter_tag.is_some_and(|t| line_iter.has_tag(t))
}

fn apply_blank_line_tag_if_needed(
    buffer: &gtk4::TextBuffer,
    blank_tag: Option<&gtk4::TextTag>,
    line_start_iter: &gtk4::TextIter,
    line_end_incl_nl: &gtk4::TextIter,
    expanded: bool,
    in_protected: bool,
) {
    if let Some(btag) = blank_tag
        && !expanded
        && !in_protected
        && line_end_incl_nl.offset() > line_start_iter.offset()
    {
        buffer.apply_tag(btag, line_start_iter, line_end_incl_nl);
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_edit_list_hang_tag(
    view: &gtk4::TextView,
    buffer: &gtk4::TextBuffer,
    line_start_iter: &gtk4::TextIter,
    line_end_iter: &gtk4::TextIter,
    font_size: f64,
    col_w: i32,
    line_start: usize,
    line_text: &str,
    list_info: Option<(ParsedListLine, usize)>,
    line_runs: &[(usize, usize, u32)],
    expanded: bool,
    plan: Option<&LinePreviewPlan>,
    list_tag_pool: &mut HashMap<(i32, i32, i32), gtk4::TextTag>,
    prefix_width_cache: &mut PrefixWidthCache,
    max_cached_prefix_w: &mut i32,
) {
    let list_params = list_info.and_then(|(parsed, depth)| {
        compute_edit_list_tag_params(
            view,
            font_size,
            col_w,
            line_start,
            line_text,
            &parsed,
            depth,
            line_runs,
            expanded,
            plan,
            prefix_width_cache,
            max_cached_prefix_w,
        )
    });
    let list_tag = list_params.and_then(|p| get_or_create_list_tag(buffer, list_tag_pool, p));
    apply_list_tag_to_line(buffer, line_start_iter, line_end_iter, list_tag.as_ref());
}

pub(crate) fn seed_list_stack_before_line(
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    owned_block_ranges: &[(usize, usize)],
    first_line: usize,
    boundaries: Option<&ListBoundaries>,
) -> MonotonicListStack {
    let mut stack = MonotonicListStack::new();
    if first_line == 0 {
        return stack;
    }
    let mut cache = boundaries.map(RefCell::borrow_mut);
    let mut start_line = first_line;
    while start_line > 0 {
        if let Some(&boundary) = cache.as_ref().and_then(|known| known.get(&start_line)) {
            start_line = boundary;
            break;
        }
        let prev = start_line - 1;
        if is_line_in_ranges(prev, owned_block_ranges) {
            break;
        }
        let Some(it) = buffer.iter_at_line(prev as i32) else {
            break;
        };
        let (ls, _, txt) = line_text_without_newline(buffer, &it);
        let le = ls + txt.chars().count();
        if runs_for_line(runs, ls, le)
            .iter()
            .any(|&(_, _, m)| (m & PROTECTED_BLOCK_MASK) != 0)
        {
            break;
        }
        if let Some(p) = parse_list_line(&txt) {
            start_line = prev;
            if p.indent_cols == 0 {
                break;
            }
            continue;
        }
        let (_, indent_cols, is_blank) = inspect_line_quote_and_indent(&txt);
        if is_blank || indent_cols > 0 {
            start_line = prev;
            continue;
        }
        break;
    }
    if let Some(known) = &mut cache {
        if known.len() > 4096 {
            known.clear();
        }
        for line in (start_line..=first_line).step_by(64) {
            known.insert(line, start_line);
        }
        known.insert(first_line, start_line);
    }
    for line_idx in start_line..first_line {
        if is_line_in_ranges(line_idx, owned_block_ranges) {
            stack.reset();
            continue;
        }
        let Some(it) = buffer.iter_at_line(line_idx as i32) else {
            continue;
        };
        let (ls, _, txt) = line_text_without_newline(buffer, &it);
        let le = ls + txt.chars().count();
        let in_protected = runs_for_line(runs, ls, le)
            .iter()
            .any(|&(_, _, m)| (m & PROTECTED_BLOCK_MASK) != 0);
        let _ = stack.feed_line(&txt, in_protected, None);
    }
    stack
}

fn compute_edit_list_depth_at_line(
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    owned_block_ranges: &[(usize, usize)],
    line_idx: usize,
    parsed: &ParsedListLine,
    boundaries: &ListBoundaries,
) -> usize {
    // O(1) 快路径：无前导缩进的顶层列表项深度恒为 0，无需任何向上回溯
    if parsed.indent_cols == 0 {
        return 0;
    }
    let mut stack =
        seed_list_stack_before_line(buffer, runs, owned_block_ranges, line_idx, Some(boundaries));
    let Some(it) = buffer.iter_at_line(line_idx as i32) else {
        return 0;
    };
    let (_, _, txt) = line_text_without_newline(buffer, &it);
    stack.feed_line(&txt, false, None).map_or(0, |(_, d)| d)
}

fn current_edit_column_width(inner: &LivePreviewInner, view: &gtk4::TextView) -> i32 {
    let width = inner.host_column_width.get();
    if width > 0 {
        width
    } else {
        crate::platform::viewport::edit_column_width(view, 720)
    }
}

fn measure_prefix_cached(
    view: &gtk4::TextView,
    prefix: &str,
    semibold_span: Option<(usize, usize)>,
    spacing_span: Option<(usize, usize, i32)>,
    width_cache: &mut PrefixWidthCache,
    max_cached_prefix_w: &mut i32,
) -> i32 {
    if prefix.is_empty() {
        return 0;
    }
    let key = (prefix.to_string(), semibold_span, spacing_span);
    if let Some(&cached) = width_cache.get(&key) {
        return cached;
    }
    let measured = measure_prefix_width_px_with_spacing(view, &key.0, key.1, key.2, true);
    if width_cache.len() >= MAX_PREFIX_WIDTH_CACHE {
        width_cache.clear();
    }
    width_cache.insert(key, measured);
    *max_cached_prefix_w = (*max_cached_prefix_w).max(measured);
    measured
}

#[allow(clippy::too_many_arguments)]
fn compute_edit_list_tag_params(
    view: &gtk4::TextView,
    font_size: f64,
    col_w: i32,
    line_start: usize,
    line_text: &str,
    parsed: &ParsedListLine,
    depth: usize,
    line_runs: &[(usize, usize, u32)],
    expanded: bool,
    plan: Option<&LinePreviewPlan>,
    width_cache: &mut PrefixWidthCache,
    max_cached_prefix_w: &mut i32,
) -> Option<(i32, i32, i32)> {
    let raw_prefix = &line_text[..parsed.content_byte_start];
    if raw_prefix.is_empty() {
        return None;
    }
    let has_callout_block = line_runs
        .iter()
        .any(|&(_, _, m)| (m & (MASK_CALLOUT | MASK_CALLOUT_BLOCK)) != 0);
    let has_quote_block =
        !has_callout_block && line_runs.iter().any(|&(_, _, m)| (m & MASK_QUOTE) != 0);
    let quote_extra = if has_callout_block {
        16
    } else if has_quote_block {
        18
    } else {
        0
    };
    let target_list_left =
        edit_list_extra_left_margin(font_size, f64::from(col_w), depth, quote_extra);
    // 编辑态列表使用 pixels_above_lines（首行归零）+ pixels_below_lines(0)，
    // 保持相邻列表项 5px 视觉间距同时规避 GTK4 4.22 GNOME/gtk#8346 底距命中崩溃。
    let above_px = if line_start == 0 {
        0
    } else {
        unified_list_above_px(font_size, false)
    };
    let is_task = matches!(parsed.kind, ListMarkerKind::Task { .. });

    if !expanded && let Some(plan) = plan {
        let hidden_ranges = &plan.hidden_ranges;
        let mut vis = String::with_capacity(raw_prefix.len());
        let mut semi_start: Option<usize> = None;
        let mut semi_end: Option<usize> = None;
        let mut spacing_span: Option<(usize, usize, i32)> = None;
        let mut bullet_sp_start: Option<usize> = None;
        let mut task_sp_start: Option<(usize, i32)> = None;
        for (ci, (_, ch)) in raw_prefix.char_indices().enumerate() {
            let abs_char = line_start + ci;
            if hidden_ranges
                .iter()
                .any(|&(hs, he)| abs_char >= hs && abs_char < he)
            {
                continue;
            }
            let b0 = vis.len();
            vis.push(ch);
            let b1 = vis.len();
            if plan.decoration.bullet_char == Some(abs_char) {
                let sp = bullet_slot_letter_spacing_pango(view, "- ", font_size);
                bullet_sp_start = Some(b0);
                spacing_span = Some((b0, b1, sp));
            } else if let Some(bs) = bullet_sp_start.take() {
                let sp = bullet_slot_letter_spacing_pango(view, "- ", font_size);
                spacing_span = Some((bs, b1, sp));
            } else if let Some((box_char, checked)) = plan.decoration.task_box {
                if abs_char == box_char {
                    semi_start = Some(b0);
                } else if abs_char == box_char + 2 {
                    semi_end = Some(b1);
                    let sp = if checked {
                        edit_task_checked_letter_spacing_pango(font_size)
                    } else {
                        edit_task_unchecked_letter_spacing_pango(font_size)
                    };
                    task_sp_start = Some((b0, sp));
                    spacing_span = Some((b0, b1, sp));
                } else if let Some((ts, sp)) = task_sp_start.take() {
                    spacing_span = Some((ts, b1, sp));
                }
            }
        }
        let semi = semi_start.zip(semi_end);
        let raw_w = measure_prefix_cached(
            view,
            &vis,
            semi,
            spacing_span,
            width_cache,
            max_cached_prefix_w,
        );
        let hang_px = quantize_edit_hang_px(raw_w, col_w);
        Some((target_list_left, hang_px, above_px))
    } else {
        // 活动行：展开前导空白时令 active_left = target_list_left - raw_before_marker_px，确保标记 X 坐标横跳 <= 2px
        let before_marker = &line_text[..parsed.marker_byte_start];
        let raw_before_px = measure_prefix_cached(
            view,
            before_marker,
            None,
            None,
            width_cache,
            max_cached_prefix_w,
        );
        let active_left = target_list_left.saturating_sub(raw_before_px);
        let semi = if is_task {
            raw_prefix
                .find('[')
                .and_then(|s| raw_prefix[s..].find(']').map(|rel| (s, s + rel + 1)))
        } else {
            None
        };
        let raw_full_w = measure_prefix_cached(
            view,
            raw_prefix,
            semi,
            None,
            width_cache,
            max_cached_prefix_w,
        );
        let hang_px = quantize_edit_hang_px(raw_full_w, col_w);
        Some((active_left, hang_px, above_px))
    }
}

fn get_or_create_list_tag(
    buffer: &gtk4::TextBuffer,
    pool: &mut HashMap<(i32, i32, i32), gtk4::TextTag>,
    params: (i32, i32, i32),
) -> Option<gtk4::TextTag> {
    let (left, hang, above) = params;
    if left <= 0 && hang <= 0 && above <= 0 {
        return None;
    }
    if let Some(tag) = pool.get(&params) {
        return Some(tag.clone());
    }
    if pool.len() >= MAX_LIST_TAG_POOL {
        return pool
            .iter()
            .min_by_key(|&(&(l, h, a), _)| {
                (l - left).abs() * 2 + (h - hang).abs() + (a - above).abs()
            })
            .map(|(_, tag)| tag.clone());
    }
    let name = format!("live_list_m{left}_h{hang}_a{above}");
    let table = buffer.tag_table();
    let tag = if let Some(existing) = table.lookup(&name) {
        existing
    } else {
        // 严守 F03：凡启用 left_margin 的编辑态列表标签必须同时 accumulative_margin(true)，绝不覆盖居中列宽；
        // 显式 pixels_below_lines(0) 避免 GTK4 4.22 在 bottom_margin 命中含 live_hidden 列表行崩溃。
        let mut builder = gtk4::TextTag::builder()
            .name(&name)
            .pixels_above_lines(above)
            .pixels_below_lines(0);
        if left > 0 {
            builder = builder.accumulative_margin(true).left_margin(left);
        }
        if hang > 0 {
            builder = builder.indent(-hang);
        }
        let created = builder.build();
        table.add(&created);
        if let Some(find_match) = table.lookup("find_match") {
            let p = find_match.priority();
            if p > 0 {
                created.set_priority(p - 1);
            }
        }
        created
    };
    pool.insert(params, tag.clone());
    Some(tag)
}

fn apply_list_tag_to_line(
    buffer: &gtk4::TextBuffer,
    line_start_iter: &gtk4::TextIter,
    line_end_iter: &gtk4::TextIter,
    desired_tag: Option<&gtk4::TextTag>,
) {
    let mut already_exact = false;
    let mut stale: Vec<gtk4::TextTag> = Vec::new();
    for tag in line_start_iter.tags() {
        if tag.name().is_some_and(|n| n.starts_with("live_list_")) {
            if desired_tag.is_some_and(|d| d == &tag) {
                already_exact = true;
            } else {
                stale.push(tag);
            }
        }
    }
    for tag in stale {
        buffer.remove_tag(&tag, line_start_iter, line_end_iter);
    }
    if let Some(tag) = desired_tag
        && !already_exact
    {
        if line_end_iter.offset() > line_start_iter.offset() {
            buffer.apply_tag(tag, line_start_iter, line_end_iter);
        } else if !line_end_iter.is_end() {
            let mut next = *line_start_iter;
            let _ = next.forward_char();
            buffer.apply_tag(tag, line_start_iter, &next);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_line_plan_tags(
    buffer: &gtk4::TextBuffer,
    line_start_iter: &gtk4::TextIter,
    line_end_iter: &gtk4::TextIter,
    line_start: usize,
    plan: &LinePreviewPlan,
    hidden_tag: Option<&gtk4::TextTag>,
    masked_tag: Option<&gtk4::TextTag>,
    bullet_sp_tag: Option<&gtk4::TextTag>,
    task_un_sp_tag: Option<&gtk4::TextTag>,
    task_ck_sp_tag: Option<&gtk4::TextTag>,
    math_fallback_tag: Option<&gtk4::TextTag>,
    callout_icon_indent_tag: Option<&gtk4::TextTag>,
    task_done_text_tag: Option<&gtk4::TextTag>,
) {
    if let Some(tag) = hidden_tag {
        for &(s, e) in &plan.hidden_ranges {
            if e > s && s >= line_start {
                let mut si = *line_start_iter;
                let _ = si.forward_chars((s - line_start) as i32);
                let mut ei = si;
                let _ = ei.forward_chars((e - s) as i32);
                buffer.apply_tag(tag, &si, &ei);
            }
        }
    }
    if let Some(tag) = masked_tag {
        for &(s, e) in &plan.masked_ranges {
            if e > s && s >= line_start {
                let mut si = *line_start_iter;
                let _ = si.forward_chars((s - line_start) as i32);
                let mut ei = si;
                let _ = ei.forward_chars((e - s) as i32);
                buffer.apply_tag(tag, &si, &ei);
            }
        }
    }
    if let Some(tag) = math_fallback_tag {
        for &(s, e) in &plan.math_fallback_ranges {
            if e > s && s >= line_start {
                let mut si = *line_start_iter;
                let _ = si.forward_chars((s - line_start) as i32);
                let mut ei = si;
                let _ = ei.forward_chars((e - s) as i32);
                buffer.apply_tag(tag, &si, &ei);
            }
        }
    }
    if let (Some(tag), Some(b_char)) = (bullet_sp_tag, plan.decoration.bullet_char)
        && b_char >= line_start
    {
        let mut si = *line_start_iter;
        let _ = si.forward_chars((b_char - line_start) as i32);
        let mut ei = si;
        let _ = ei.forward_char();
        if !ei.ends_line() && matches!(ei.char(), ' ' | '\t') {
            let _ = ei.forward_char();
        }
        buffer.apply_tag(tag, &si, &ei);
    }
    if let Some((box_char, checked)) = plan.decoration.task_box
        && box_char >= line_start
    {
        let sp_tag = if checked {
            task_ck_sp_tag
        } else {
            task_un_sp_tag
        };
        if let Some(tag) = sp_tag {
            let mut si = *line_start_iter;
            let _ = si.forward_chars((box_char + 2 - line_start) as i32);
            let mut ei = si;
            let _ = ei.forward_char();
            if !ei.ends_line() && matches!(ei.char(), ' ' | '\t') {
                let _ = ei.forward_char();
            }
            buffer.apply_tag(tag, &si, &ei);
        }
        if checked && let Some(done_tag) = task_done_text_tag {
            let mut content_it = *line_start_iter;
            let _ = content_it.forward_chars((box_char + 3 - line_start) as i32);
            while !content_it.ends_line() && matches!(content_it.char(), ' ' | '\t') {
                let _ = content_it.forward_char();
            }
            if line_end_iter.offset() > content_it.offset() {
                buffer.apply_tag(done_tag, &content_it, line_end_iter);
            }
        }
    }
    if plan.decoration.is_callout_header
        && let Some(indent_tag) = callout_icon_indent_tag
        && line_end_iter.offset() > line_start_iter.offset()
    {
        buffer.apply_tag(indent_tag, line_start_iter, line_end_iter);
    }
}

fn get_cached_dollar_metrics(
    view: &gtk4::TextView,
    cache: &mut [Option<(i32, f64, f64)>; 7],
    heading_level: u8,
) -> (i32, f64, f64) {
    let idx = (heading_level as usize).min(6);
    if let Some(cached) = cache[idx] {
        return cached;
    }
    let measured = measure_dollar_and_baseline(view, idx as u8);
    cache[idx] = Some(measured);
    measured
}

#[allow(clippy::too_many_arguments)]
fn apply_line_math_tags(
    view: &gtk4::TextView,
    buffer: &gtk4::TextBuffer,
    line_start_iter: &gtk4::TextIter,
    line_end_iter: &gtk4::TextIter,
    line_idx: usize,
    line_start: usize,
    line_end: usize,
    col_w: i32,
    line_runs: &[(usize, usize, u32)],
    line_math: &[EditInlineMathItem],
    math_w_pool: &mut HashMap<i32, gtk4::TextTag>,
    math_vpad_pool: &mut HashMap<(i32, i32, i32), gtk4::TextTag>,
    dollar_metrics_cache: &mut [Option<(i32, f64, f64)>; 7],
    max_cached_math_w: &mut i32,
) {
    if line_math.is_empty()
        || line_runs
            .iter()
            .any(|&(_, _, m)| (m & PROTECTED_BLOCK_MASK) != 0)
    {
        return;
    }
    let line_heading_level = line_runs
        .iter()
        .map(|&(_, _, m)| ((m >> 24) & 0xff) as u8)
        .find(|&h| (1..=6).contains(&h))
        .unwrap_or(0);

    for item in line_math {
        if item.char_start < line_start
            || item.char_end > line_end
            || item.char_end <= item.char_start
        {
            continue;
        }
        let Some(ref math) = item.math else { continue };
        let lvl = if item.heading_level() > 0 {
            item.heading_level()
        } else {
            line_heading_level
        };
        let (dollar_w, _, _) = get_cached_dollar_metrics(view, dollar_metrics_cache, lvl);
        let slot_w = compute_math_slot_width_px(math, col_w);
        #[cfg(test)]
        LAST_MATH_SLOT_WIDTH.with(|c| c.set(slot_w));
        *max_cached_math_w = (*max_cached_math_w).max(slot_w);
        let q_px = quantize_math_extra_px(slot_w, dollar_w);
        if let Some(tag) = get_or_create_math_w_tag(buffer, math_w_pool, q_px) {
            let mut si = *line_start_iter;
            let _ = si.forward_chars((item.char_start - line_start) as i32);
            let mut ei = si;
            let _ = ei.forward_char();
            if ei.offset() > si.offset() {
                buffer.apply_tag(&tag, &si, &ei);
            }
        }
    }

    let (_, unspaced_h, baseline_0) =
        get_cached_dollar_metrics(view, dollar_metrics_cache, line_heading_level);
    if let Some(vpad) = compute_math_vpad_params(
        line_math,
        unspaced_h,
        baseline_0,
        line_heading_level > 0,
        line_idx == 0,
    ) && let Some(vtag) = get_or_create_math_vpad_tag(buffer, math_vpad_pool, vpad)
        && line_end_iter.offset() > line_start_iter.offset()
    {
        buffer.apply_tag(&vtag, line_start_iter, line_end_iter);
    }
}

/// 计算当前光标与选区覆盖的活动物理行闭区间 `(first_line, last_line)`。
/// 若存在非空选区且末尾恰好落在某行第 0 列，则不误展开下一行。
pub(crate) fn current_active_line_range(buffer: &gtk4::TextBuffer) -> (usize, usize) {
    let insert = buffer.iter_at_mark(&buffer.get_insert());
    let bound = buffer.iter_at_mark(&buffer.selection_bound());
    let (start, end) = if insert.offset() <= bound.offset() {
        (insert, bound)
    } else {
        (bound, insert)
    };
    let first = start.line().max(0) as usize;
    let last =
        if end.offset() > start.offset() && end.line_offset() == 0 && end.line() > start.line() {
            (end.line() - 1).max(0) as usize
        } else {
            end.line().max(0) as usize
        };
    (first, last.max(first))
}

pub(crate) fn is_line_expanded(
    line: usize,
    active_lines: Option<(usize, usize)>,
    find_exposed: Option<(usize, usize)>,
) -> bool {
    active_lines.is_some_and(|(a, b)| line >= a && line <= b)
        || find_exposed.is_some_and(|(a, b)| line >= a && line <= b)
}

pub(crate) fn is_line_in_ranges(line: usize, ranges: &[(usize, usize)]) -> bool {
    let idx = ranges.partition_point(|&(_, end)| end < line);
    ranges
        .get(idx)
        .is_some_and(|&(start, end)| line >= start && line <= end)
}

pub(crate) fn line_text_without_newline(
    buffer: &gtk4::TextBuffer,
    line_start_iter: &gtk4::TextIter,
) -> (usize, gtk4::TextIter, String) {
    let line_start = line_start_iter.offset().max(0) as usize;
    let mut line_end_iter = *line_start_iter;
    if !line_end_iter.ends_line() {
        let _ = line_end_iter.forward_to_line_end();
    }
    let text = buffer
        .text(line_start_iter, &line_end_iter, true)
        .to_string();
    (line_start, line_end_iter, text)
}

pub(crate) fn runs_for_line(
    runs: &[(usize, usize, u32)],
    line_start: usize,
    line_end: usize,
) -> &[(usize, usize, u32)] {
    if line_end <= line_start || runs.is_empty() {
        return &[];
    }
    let first = runs.partition_point(|&(_, e, _)| e <= line_start);
    let mut last = first;
    while last < runs.len() && runs[last].0 < line_end {
        last += 1;
    }
    &runs[first..last]
}

pub(crate) fn line_is_quote_like(
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    line_idx: usize,
) -> bool {
    let Some(start_iter) = buffer.iter_at_line(line_idx as i32) else {
        return false;
    };
    let (line_start, _, line_text) = line_text_without_newline(buffer, &start_iter);
    if line_text.is_empty() {
        return false;
    }
    let line_end = line_start + line_text.chars().count();
    let line_runs = runs_for_line(runs, line_start, line_end);
    let plan = analyze_line_live_preview(line_start, &line_text, line_runs);
    plan.decoration.is_quote || plan.decoration.is_callout_header
}

pub(crate) fn line_has_callout_header(
    buffer: &gtk4::TextBuffer,
    runs: &[(usize, usize, u32)],
    line_idx: usize,
) -> bool {
    let Some(start_iter) = buffer.iter_at_line(line_idx as i32) else {
        return false;
    };
    let (line_start, _, line_text) = line_text_without_newline(buffer, &start_iter);
    if line_text.is_empty() {
        return false;
    }
    let line_end = line_start + line_text.chars().count();
    runs_for_line(runs, line_start, line_end)
        .iter()
        .any(|&(_, _, m)| m & MASK_CALLOUT != 0)
}

/// 文本插入后同步平移实时预览缓存的样式区间（若插入发生在同 mask 区间内，例如替换任务复选框 `[ ]`→`[x]`，保持原 mask 避免闪烁）。
fn shift_runs_for_insert_preserve(
    runs: &mut Vec<(usize, usize, u32)>,
    pos: usize,
    inserted_chars: usize,
) {
    if inserted_chars == 0 {
        return;
    }
    let mut out: Vec<(usize, usize, u32)> = Vec::with_capacity(runs.len() + 1);
    for (s, e, m) in runs.drain(..) {
        if e <= pos {
            push_merged(&mut out, s, e, m);
        } else if s >= pos {
            push_merged(&mut out, s + inserted_chars, e + inserted_chars, m);
        } else {
            // 插入落在现有 run 内部：切分并留空，交由后续 restyle 刷新
            push_merged(&mut out, s, pos, m);
            push_merged(&mut out, pos + inserted_chars, e + inserted_chars, m);
        }
    }
    *runs = out;
}

fn push_merged(out: &mut Vec<(usize, usize, u32)>, s: usize, e: usize, m: u32) {
    if e <= s || m == 0 {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.1 == s
        && last.2 == m
    {
        last.1 = e;
    } else {
        out.push((s, e, m));
    }
}

/// 计算新旧 runs 发生变化的最小字符闭区间 `(min_char, max_char)`，无差异返回 `None`。
fn diff_runs_char_span(
    old_runs: &[(usize, usize, u32)],
    new_runs: &[(usize, usize, u32)],
) -> Option<(usize, usize)> {
    let mut prefix = 0usize;
    let common = old_runs.len().min(new_runs.len());
    while prefix < common && old_runs[prefix] == new_runs[prefix] {
        prefix += 1;
    }
    if prefix == old_runs.len() && prefix == new_runs.len() {
        return None;
    }
    let mut old_end = old_runs.len();
    let mut new_end = new_runs.len();
    while old_end > prefix && new_end > prefix && old_runs[old_end - 1] == new_runs[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }
    let mut lo = usize::MAX;
    let mut hi = 0usize;
    for &(s, e, _) in &old_runs[prefix..old_end] {
        lo = lo.min(s);
        hi = hi.max(e);
    }
    for &(s, e, _) in &new_runs[prefix..new_end] {
        lo = lo.min(s);
        hi = hi.max(e);
    }
    if lo == usize::MAX {
        None
    } else {
        Some((lo, hi))
    }
}

/// 按白名单规则分析单个物理行在非活动态的隐藏/遮罩区间与覆盖层装饰元数据。
pub fn analyze_line_live_preview(
    line_start: usize,
    line_text: &str,
    line_runs: &[(usize, usize, u32)],
) -> LinePreviewPlan {
    analyze_line_live_preview_with_math(line_start, line_text, line_runs, &[])
}

/// 带行内公式保护与占位的按行实时预览分析：确保公式内 `*`/`_`/`~`/`=`/`[`/`]` 绝不被行内 Markdown 规则误隐藏。
pub fn analyze_line_live_preview_with_math(
    line_start: usize,
    line_text: &str,
    line_runs: &[(usize, usize, u32)],
    line_math: &[EditInlineMathItem],
) -> LinePreviewPlan {
    let mut plan = LinePreviewPlan::default();
    if line_text.is_empty() {
        return plan;
    }

    let chars: Vec<(usize, char)> = line_text.char_indices().collect();
    let line_len = chars.len();
    let line_end = line_start + line_len;

    // 裁剪至当前行局部字符坐标 [0..line_len)
    let mut local_runs: Vec<(usize, usize, u32)> = Vec::with_capacity(line_runs.len());
    for &(s, e, m) in line_runs {
        if m == 0 || e <= line_start || s >= line_end {
            continue;
        }
        let ls = s.saturating_sub(line_start);
        let le = e.min(line_end).saturating_sub(line_start);
        if le > ls {
            local_runs.push((ls, le, m));
        }
    }
    if local_runs.is_empty() && line_math.is_empty() {
        // 纯有序列表项可能没有任何内核语义 run（OrderedList => 0），仍需隐藏其前导缩进空白以交由 live_list_* 台阶对齐
        if let Some(parsed) = parse_list_line(line_text)
            && parsed.kind == ListMarkerKind::Ordered
            && parsed.quote_depth == 0
            && parsed.indent_char_end > parsed.indent_char_start
        {
            plan.hidden_ranges.push((
                line_start + parsed.indent_char_start,
                line_start + parsed.indent_char_end,
            ));
        }
        return plan;
    }

    // 围栏/缩进代码块、Frontmatter 整行保留可见
    if local_runs
        .iter()
        .any(|&(_, _, m)| m & PROTECTED_BLOCK_MASK != 0)
    {
        return plan;
    }

    let byte_of = |ci: usize| -> usize {
        if ci < line_len {
            chars[ci].0
        } else {
            line_text.len()
        }
    };
    let slice_local = |s: usize, e: usize| -> &str { &line_text[byte_of(s)..byte_of(e)] };
    let mask_at = |ci: usize| -> u32 {
        for &(rs, re, m) in &local_runs {
            if ci >= rs && ci < re {
                return m;
            }
            if rs > ci {
                break;
            }
        }
        0
    };

    let mut pos = 0usize;
    let mut inline_end = line_len;

    // 1. 块引用前缀 `> `（支持嵌套 `> > `）
    while pos < line_len {
        let mut scan = pos;
        while scan < line_len && chars[scan].1 == ' ' {
            scan += 1;
        }
        if scan < line_len && chars[scan].1 == '>' {
            let m = mask_at(scan);
            if m & MASK_MARKER != 0
                && m & (PROTECTED_BLOCK_MASK | MASK_COMMENT) == 0
                && !slice_local(pos, line_len).trim_start().starts_with("<!--")
            {
                let mut end = scan + 1;
                if end < line_len && chars[end].1 == ' ' && (mask_at(end) & MASK_MARKER != 0) {
                    end += 1;
                }
                plan.decoration.is_quote = true;
                plan.hidden_ranges
                    .push((line_start + pos, line_start + end));
                pos = end;
                continue;
            }
        }
        break;
    }
    if !plan.decoration.is_quote
        && local_runs
            .iter()
            .any(|&(_, _, m)| m & (MASK_QUOTE | MASK_CALLOUT_BLOCK) != 0)
    {
        plan.decoration.is_quote = true;
    }

    // 2. Callout 标题行 `> [!type] Title` / `> [!type]`
    if pos < line_len && (mask_at(pos) & MASK_CALLOUT != 0) {
        plan.decoration.is_callout_header = true;
        let rest = slice_local(pos, line_len);
        if rest.starts_with("[!")
            && let Some(close_rel_byte) = rest[2..].find(']')
        {
            let close_byte = byte_of(pos) + 2 + close_rel_byte;
            if let Some(close_ci) = chars.iter().position(|&(b, _)| b == close_byte)
                && (mask_at(close_ci) & (MASK_CALLOUT | MASK_MARKER)
                    == (MASK_CALLOUT | MASK_MARKER))
            {
                let after_bracket = close_ci + 1;
                let title_tail = slice_local(after_bracket, line_len);
                if !title_tail.trim().is_empty() {
                    let hide_end = if after_bracket < line_len && chars[after_bracket].1 == ' ' {
                        after_bracket + 1
                    } else {
                        after_bracket
                    };
                    plan.hidden_ranges
                        .push((line_start + pos, line_start + hide_end));
                    pos = hide_end;
                } else if close_ci > pos + 2 {
                    plan.hidden_ranges
                        .push((line_start + pos, line_start + pos + 2));
                    plan.hidden_ranges
                        .push((line_start + close_ci, line_start + close_ci + 1));
                    pos = after_bracket;
                }
            }
        }
    }

    // 3. 水平分隔线 `---` / `***` / `___`（使用 live_masked 占位，不坍缩行高）
    let mut has_rule = false;
    for &(rs, re, m) in &local_runs {
        if m & MASK_RULE != 0 && re > pos {
            let s = rs.max(pos);
            plan.masked_ranges.push((line_start + s, line_start + re));
            has_rule = true;
        }
    }
    if has_rule {
        plan.decoration.is_rule = true;
        return plan;
    }

    // 4. ATX 标题前缀 `# `..`###### ` 与闭合尾部 ` ##`
    let heading_level = local_runs
        .iter()
        .filter(|&&(rs, re, _)| re > pos && rs < inline_end)
        .map(|&(_, _, m)| (m >> 24) & 0xff)
        .find(|&h| (1..=6).contains(&h))
        .unwrap_or(0);
    if heading_level == 1 {
        plan.decoration.is_h1 = true;
    }
    if heading_level > 0 {
        let mut scan = pos;
        while scan < inline_end && chars[scan].1 == ' ' {
            scan += 1;
        }
        if scan < inline_end
            && chars[scan].1 == '#'
            && ((mask_at(scan) >> 24) & 0xff) == heading_level
            && (mask_at(scan) & MASK_MARKER != 0)
        {
            let mut end = scan;
            while end < inline_end && chars[end].1 == '#' {
                end += 1;
            }
            while end < inline_end
                && matches!(chars[end].1, ' ' | '\t')
                && (mask_at(end) & MASK_MARKER != 0)
            {
                end += 1;
            }
            plan.hidden_ranges
                .push((line_start + pos, line_start + end));
            pos = end;
        }
        // 闭合尾部 ` ##`
        let mut tail = inline_end;
        while tail > pos && matches!(chars[tail - 1].1, ' ' | '\t') {
            tail -= 1;
        }
        let hash_end = tail;
        while tail > pos && chars[tail - 1].1 == '#' {
            tail -= 1;
        }
        if tail < hash_end
            && tail > pos
            && matches!(chars[tail - 1].1, ' ' | '\t')
            && ((mask_at(tail) >> 24) & 0xff) == heading_level
            && (mask_at(tail) & MASK_MARKER != 0)
        {
            let close_start = tail - 1;
            plan.hidden_ranges
                .push((line_start + close_start, line_start + inline_end));
            inline_end = close_start;
        }
    }

    // 5. 无序列表前缀 `- ` / `* ` / `+ `、任务列表 `- [ ] ` / `- [x] ` 与有序列表 `1. ` 前导缩进隐藏
    let mut bullet_pos = pos;
    while bullet_pos < inline_end && matches!(chars[bullet_pos].1, ' ' | '\t') {
        bullet_pos += 1;
    }
    if bullet_pos + 1 < inline_end
        && matches!(chars[bullet_pos].1, '-' | '*' | '+')
        && matches!(chars[bullet_pos + 1].1, ' ' | '\t')
    {
        let bm = mask_at(bullet_pos);
        if bm & MASK_MARKER != 0 && bm & (PROTECTED_BLOCK_MASK | MASK_COMMENT | MASK_RULE) == 0 {
            if bullet_pos > pos {
                plan.hidden_ranges
                    .push((line_start + pos, line_start + bullet_pos));
            }
            let mut after_ws = bullet_pos + 1;
            while after_ws < inline_end && matches!(chars[after_ws].1, ' ' | '\t') {
                after_ws += 1;
            }
            let is_task_syntax = after_ws + 3 <= inline_end
                && chars[after_ws].1 == '['
                && matches!(chars[after_ws + 1].1, ' ' | 'x' | 'X')
                && chars[after_ws + 2].1 == ']'
                && (after_ws + 3 == inline_end || matches!(chars[after_ws + 3].1, ' ' | '\t'))
                && (mask_at(after_ws) & MASK_MARKER != 0);

            if is_task_syntax {
                let checked = chars[after_ws + 1].1 != ' ';
                plan.hidden_ranges
                    .push((line_start + bullet_pos, line_start + after_ws));
                plan.masked_ranges
                    .push((line_start + after_ws, line_start + after_ws + 3));
                plan.decoration.task_box = Some((line_start + after_ws, checked));
                pos = after_ws + 3;
            } else {
                plan.masked_ranges
                    .push((line_start + bullet_pos, line_start + bullet_pos + 1));
                plan.decoration.bullet_char = Some(line_start + bullet_pos);
                pos = after_ws;
            }
        }
    } else if bullet_pos < inline_end && chars[bullet_pos].1.is_ascii_digit() {
        let mut digit_end = bullet_pos;
        while digit_end < inline_end
            && chars[digit_end].1.is_ascii_digit()
            && digit_end - bullet_pos < 9
        {
            digit_end += 1;
        }
        if digit_end > bullet_pos
            && digit_end + 1 < inline_end
            && matches!(chars[digit_end].1, '.' | ')')
            && matches!(chars[digit_end + 1].1, ' ' | '\t')
            && (mask_at(bullet_pos) & (PROTECTED_BLOCK_MASK | MASK_COMMENT | MASK_RULE) == 0)
        {
            if bullet_pos > pos {
                plan.hidden_ranges
                    .push((line_start + pos, line_start + bullet_pos));
            }
            let mut after_ws = digit_end + 1;
            while after_ws < inline_end && matches!(chars[after_ws].1, ' ' | '\t') {
                after_ws += 1;
            }
            pos = after_ws;
        }
    }

    // 6. 行内白名单隐藏：强调/删除线/行内代码/高亮、普通链接 `[text](url)`、双链 `[[target|alias]]`
    let mut inline_runs: Vec<(usize, usize, u32)> = Vec::new();
    for &(rs, re, m) in &local_runs {
        if re <= pos || rs >= inline_end {
            continue;
        }
        let s = rs.max(pos);
        let e = re.min(inline_end);
        if e > s {
            inline_runs.push((s, e, m));
        }
    }

    // 6a. 双链别名 `[[target|alias]]` 隐藏 `target|`
    let mut idx = 0usize;
    while idx < inline_runs.len() {
        let (s, e, m) = inline_runs[idx];
        if (m & MASK_LINK != 0) && (m & MASK_WIKI != 0) && (m & MASK_IMAGE == 0) {
            let group_start = s;
            let mut group_end = e;
            let mut next_idx = idx + 1;
            while next_idx < inline_runs.len() {
                let (ns, ne, nm) = inline_runs[next_idx];
                if ns == group_end
                    && (nm & MASK_LINK != 0)
                    && (nm & MASK_WIKI != 0)
                    && (nm & MASK_IMAGE == 0)
                {
                    group_end = ne;
                    next_idx += 1;
                } else {
                    break;
                }
            }
            if let Some(pipe_local) = find_first_unescaped_pipe(&chars, group_start, group_end)
                && pipe_local + 1 < group_end
            {
                plan.hidden_ranges
                    .push((line_start + group_start, line_start + pipe_local + 1));
            }
            idx = next_idx;
            continue;
        }
        idx += 1;
    }

    // 6b. 逐个 `MASK_MARKER` 片段剥离受保护词元并按白名单隐藏
    for i in 0..inline_runs.len() {
        let (rs, re, m) = inline_runs[i];
        if m & MASK_MARKER == 0
            || m & (PROTECTED_BLOCK_MASK | MASK_COMMENT | MASK_RULE | MASK_IMAGE) != 0
        {
            continue;
        }
        let prev_mask = if i > 0 && inline_runs[i - 1].1 == rs {
            inline_runs[i - 1].2
        } else {
            0
        };
        let next_mask = if i + 1 < inline_runs.len() && inline_runs[i + 1].0 == re {
            inline_runs[i + 1].2
        } else {
            0
        };

        let mut sub_s = rs;
        let mut sub_e = re;

        // 剥离尾部受保护起始标记（紧邻图片、嵌入、标签、脚注、注释）
        if next_mask & MASK_IMAGE != 0 {
            let text = slice_local(sub_s, sub_e);
            if next_mask & MASK_WIKI != 0 && text.ends_with("![[") {
                sub_e -= 3;
            } else if text.ends_with("![") {
                sub_e -= 2;
            }
        } else if next_mask & MASK_TAG != 0 && slice_local(sub_s, sub_e).ends_with('#') {
            sub_e -= 1;
        } else if next_mask & MASK_FOOTNOTE != 0 && slice_local(sub_s, sub_e).ends_with("[^") {
            sub_e -= 2;
        } else if next_mask & MASK_COMMENT != 0 {
            let text = slice_local(sub_s, sub_e);
            if text.ends_with("<!--") {
                sub_e -= 4;
            } else if text.ends_with("%%") {
                sub_e -= 2;
            }
        }

        // 剥离头部受保护闭合标记（紧跟图片、嵌入、脚注、注释）
        if sub_s < sub_e && prev_mask & MASK_IMAGE != 0 {
            let text = slice_local(sub_s, sub_e);
            if prev_mask & MASK_WIKI != 0 && text.starts_with("]]") {
                sub_s += 2;
            } else if let Some(consumed) = consume_link_closing_chars(&chars, sub_s, sub_e) {
                sub_s += consumed;
            }
        } else if sub_s < sub_e && prev_mask & MASK_FOOTNOTE != 0 {
            let text = slice_local(sub_s, sub_e);
            if text.starts_with("]:") {
                sub_s += 2;
            } else if text.starts_with(']') {
                sub_s += 1;
            }
        } else if sub_s < sub_e && prev_mask & MASK_COMMENT != 0 {
            let text = slice_local(sub_s, sub_e);
            if text.starts_with("-->") {
                sub_s += 3;
            } else if text.starts_with("%%") {
                sub_s += 2;
            }
        }

        if sub_s >= sub_e {
            continue;
        }

        // 紧跟双链/普通链接的闭合定界符 `]]` / `](url)` / `][ref]`
        if prev_mask & MASK_LINK != 0 && prev_mask & MASK_IMAGE == 0 {
            if prev_mask & MASK_WIKI != 0 {
                if slice_local(sub_s, sub_e).starts_with("]]") {
                    plan.hidden_ranges
                        .push((line_start + sub_s, line_start + sub_s + 2));
                    sub_s += 2;
                }
            } else if let Some(consumed) = consume_link_closing_chars(&chars, sub_s, sub_e) {
                plan.hidden_ranges
                    .push((line_start + sub_s, line_start + sub_s + consumed));
                sub_s += consumed;
            }
        }

        // 紧邻双链/普通链接的开启定界符 `[[` / `[`
        if sub_s < sub_e && next_mask & MASK_LINK != 0 && next_mask & MASK_IMAGE == 0 {
            if next_mask & MASK_WIKI != 0 {
                if slice_local(sub_s, sub_e).ends_with("[[") {
                    plan.hidden_ranges
                        .push((line_start + sub_e - 2, line_start + sub_e));
                    sub_e -= 2;
                }
            } else if slice_local(sub_s, sub_e).ends_with('[')
                && !slice_local(sub_s, sub_e).ends_with("![")
            {
                plan.hidden_ranges
                    .push((line_start + sub_e - 1, line_start + sub_e));
                sub_e -= 1;
            }
        }

        if sub_s >= sub_e {
            continue;
        }

        // 剩余纯行内格式标记符（** / __ / * / _ / ~~ / ` / ==）
        let combined_neighbor_mask = prev_mask | m | next_mask;
        let is_pure_inline_delims = (sub_s..sub_e).all(|ci| match chars[ci].1 {
            '*' | '_' => combined_neighbor_mask & (MASK_STRONG | MASK_EMPHASIS) != 0,
            '~' => combined_neighbor_mask & MASK_STRIKE != 0,
            '`' => combined_neighbor_mask & MASK_INLINE_CODE != 0,
            '=' => combined_neighbor_mask & MASK_HIGHLIGHT != 0,
            _ => false,
        });
        if is_pure_inline_delims {
            plan.hidden_ranges
                .push((line_start + sub_s, line_start + sub_e));
        }
    }

    // 7. 行内公式语法保护与原子占位（仅接管正文区 `[pos..inline_end)` 内的行内公式）
    if !line_math.is_empty() {
        let mut valid_math_abs: Vec<(usize, usize, bool)> = Vec::new();
        for item in line_math {
            if item.char_start >= line_start + pos
                && item.char_end <= line_start + inline_end
                && item.char_end > item.char_start
            {
                valid_math_abs.push((item.char_start, item.char_end, item.math.is_some()));
            }
        }
        if !valid_math_abs.is_empty() {
            let protect_spans: Vec<(usize, usize)> =
                valid_math_abs.iter().map(|&(s, e, _)| (s, e)).collect();
            subtract_ranges(&mut plan.hidden_ranges, &protect_spans);
            subtract_ranges(&mut plan.masked_ranges, &protect_spans);
            for (ms, me, is_rendered) in valid_math_abs {
                if is_rendered {
                    plan.masked_ranges.push((ms, ms + 1));
                    if me > ms + 1 {
                        plan.hidden_ranges.push((ms + 1, me));
                    }
                } else {
                    plan.math_fallback_ranges.push((ms, me));
                }
            }
        }
    }

    normalize_ranges(&mut plan.hidden_ranges);
    normalize_ranges(&mut plan.masked_ranges);
    normalize_ranges(&mut plan.math_fallback_ranges);
    plan
}

/// 从 `ranges` 中剔除与 `exclude` 重叠的子区间（用于保护行内公式内部符号不被 Markdown 行内规则误隐藏）。
fn subtract_ranges(ranges: &mut Vec<(usize, usize)>, exclude: &[(usize, usize)]) {
    if ranges.is_empty() || exclude.is_empty() {
        return;
    }
    let mut out = Vec::with_capacity(ranges.len());
    for (s, e) in ranges.drain(..) {
        let mut cur = s;
        for &(xs, xe) in exclude {
            if xe <= cur {
                continue;
            }
            if xs >= e {
                break;
            }
            if xs > cur {
                out.push((cur, xs));
            }
            cur = cur.max(xe);
            if cur >= e {
                break;
            }
        }
        if cur < e {
            out.push((cur, e));
        }
    }
    *ranges = out;
}

fn find_first_unescaped_pipe(chars: &[(usize, char)], start: usize, end: usize) -> Option<usize> {
    let mut backslashes = 0usize;
    for (ci, &(_, ch)) in chars.iter().enumerate().take(end).skip(start) {
        if ch == '\\' {
            backslashes += 1;
        } else {
            if ch == '|' && backslashes.is_multiple_of(2) {
                return Some(ci);
            }
            backslashes = 0;
        }
    }
    None
}

/// 解析紧跟链接/图片文本之后的 `](...)` 或 `][...]` 闭合部分，返回消耗字符数。
fn consume_link_closing_chars(chars: &[(usize, char)], start: usize, end: usize) -> Option<usize> {
    if start >= end || chars[start].1 != ']' {
        return None;
    }
    if start + 1 >= end {
        return Some(1);
    }
    match chars[start + 1].1 {
        '(' => {
            let mut depth = 1usize;
            let mut escaped = false;
            let mut ci = start + 2;
            while ci < end {
                let ch = chars[ci].1;
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '(' {
                    depth += 1;
                } else if ch == ')' {
                    depth -= 1;
                    if depth == 0 {
                        return Some(ci - start + 1);
                    }
                }
                ci += 1;
            }
            Some(end - start)
        }
        '[' => {
            let mut ci = start + 2;
            while ci < end {
                if chars[ci].1 == ']' {
                    return Some(ci - start + 1);
                }
                ci += 1;
            }
            Some(end - start)
        }
        _ => Some(1),
    }
}

fn normalize_ranges(ranges: &mut Vec<(usize, usize)>) {
    if ranges.len() <= 1 {
        return;
    }
    ranges.sort_unstable_by_key(|&(s, e)| (s, e));
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (s, e) in ranges.drain(..) {
        if e <= s {
            continue;
        }
        if let Some(last) = out.last_mut()
            && s <= last.1
        {
            last.1 = last.1.max(e);
        } else {
            out.push((s, e));
        }
    }
    *ranges = out;
}

#[cfg(test)]
#[path = "live_preview_tests.rs"]
pub(crate) mod tests;
