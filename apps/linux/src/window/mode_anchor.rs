// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 阅读↔编辑模式切换保锚（对齐 M13b）：
//! - 携带 `(source_utf16, viewport_offset_y)` 双向精确还原视口位置；
//! - 切入编辑态后在首轮 `live_preview_blocks` 布局/重排完成时静默补偿锚点前置块高度差；
//! - 一旦用户手动滚动、按键导航、点击编辑区或布局落稳，立即释放保锚绝不抢回滚动。

use crate::core::Utf16Mapper;
use crate::editor::LivePreviewBlocksController;
use crate::reading::ReadingSurfaceHandle;
use crate::window::reading_layout::ReadingScrollTarget;
use crate::window::shell::WindowInner;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// 模式切换锚点：目标源码 UTF-16 偏移及其相对视口顶部的屏幕像素偏移（`doc_y - scroll_val`）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModeSwitchAnchor {
    pub source_utf16: u64,
    pub viewport_offset_y: f64,
}

impl ModeSwitchAnchor {
    pub const TOP: Self = Self {
        source_utf16: 0,
        viewport_offset_y: 0.0,
    };

    pub fn is_top(self) -> bool {
        self.source_utf16 == 0 && self.viewport_offset_y.abs() <= 1.0
    }
}

/// 编辑态保锚纵坐标采样口径：
/// - `LineTop`：`Ctrl+E` 与块级展开源码（按行盒顶边）；
/// - `GlyphTop`：阅读态双击正文/行内公式（按字形顶边，消除段前距差异）；
/// - `InlineCodeLine` / `InlineTableCell`：保持原位块卡片折叠并按卡内目标行/格顶边对齐。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditAnchorMeasure {
    LineTop,
    GlyphTop,
    CursorTop,
    VisibleCursorTop,
    FindMatch,
    InlineCodeLine { inner_char_offset: Option<usize> },
    InlineTableCell { row: usize, col: usize },
}

struct ActiveEditAnchor {
    anchor: ModeSwitchAnchor,
    anchor_char_off: usize,
    measure: EditAnchorMeasure,
    expected_cursor: i32,
    last_applied_scroll: Option<f64>,
    last_allocation: Option<(f64, f64)>,
    last_anchor_doc_y: Option<f64>,
    stable_ticks: u8,
    deadline: Instant,
    focus_inline: bool,
}

/// 每个标签页独立的编辑态保锚控制器（仅持有弱引用，关闭标签页零循环引用）。
#[derive(Default)]
pub struct EditAnchorGuard {
    active: RefCell<Option<ActiveEditAnchor>>,
    applying_scroll: Cell<bool>,
    settle_source: RefCell<Option<glib::SourceId>>,
}

impl EditAnchorGuard {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
            .try_borrow()
            .map_or(true, |active| active.is_some())
    }

    pub fn cancel(&self) {
        if let Some(src) = self.settle_source.borrow_mut().take() {
            src.remove();
        }
        *self.active.borrow_mut() = None;
    }

    pub fn is_applying_scroll(&self) -> bool {
        self.applying_scroll.get()
    }

    /// 绑定用户交互检测（滚轮/键盘/点击/滚动条拖拽），任一用户意图即刻释放保锚。
    pub fn bind_user_detectors(
        self: &Rc<Self>,
        edit_view: &gtk4::TextView,
        edit_scrolled: &gtk4::ScrolledWindow,
        live_preview_blocks: &LivePreviewBlocksController,
    ) {
        // 1. 鼠标滚轮 / 触控板滚动
        let scroll_ctrl =
            gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
        scroll_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak_scroll = Rc::downgrade(self);
        let weak_blocks = live_preview_blocks.downgrade();
        scroll_ctrl.connect_scroll(move |_, _, _| {
            if let Some(g) = weak_scroll.upgrade() {
                g.cancel();
            }
            if let Some(blocks) = weak_blocks.upgrade() {
                blocks.cancel_viewport_anchor();
            }
            glib::Propagation::Proceed
        });
        edit_scrolled.add_controller(scroll_ctrl);

        // 2. 键盘输入或方向/翻页键
        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak_key = Rc::downgrade(self);
        let weak_blocks = live_preview_blocks.downgrade();
        key_ctrl.connect_key_pressed(move |_, _, _, _| {
            if let Some(g) = weak_key.upgrade() {
                g.cancel();
            }
            if let Some(blocks) = weak_blocks.upgrade() {
                blocks.cancel_viewport_anchor();
            }
            glib::Propagation::Proceed
        });
        edit_view.add_controller(key_ctrl);

        // 3. 鼠标点击编辑区
        let click_ctrl = gtk4::GestureClick::new();
        click_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak_click = Rc::downgrade(self);
        let weak_blocks = live_preview_blocks.downgrade();
        click_ctrl.connect_pressed(move |_, _, _, _| {
            if let Some(g) = weak_click.upgrade() {
                g.cancel();
            }
            if let Some(blocks) = weak_blocks.upgrade() {
                blocks.cancel_viewport_anchor();
            }
        });
        edit_scrolled.add_controller(click_ctrl);

        // 滑块按下时 GTK 可能仍在更新 adjustment.upper，直接观察手势。
        let scrollbar = edit_scrolled.vscrollbar();
        let scrollbar_click = gtk4::GestureClick::new();
        scrollbar_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        let blocks = live_preview_blocks.downgrade();
        scrollbar_click.connect_pressed(move |_, _, _, _| {
            if let Some(guard) = weak.upgrade() {
                guard.cancel();
            }
            if let Some(blocks) = blocks.upgrade() {
                blocks.cancel_viewport_anchor();
            }
        });
        scrollbar.add_controller(scrollbar_click);
        let scrollbar_drag = gtk4::GestureDrag::new();
        scrollbar_drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        let blocks = live_preview_blocks.downgrade();
        scrollbar_drag.connect_drag_begin(move |_, _, _| {
            if let Some(guard) = weak.upgrade() {
                guard.cancel();
            }
            if let Some(blocks) = blocks.upgrade() {
                blocks.cancel_viewport_anchor();
            }
        });
        scrollbar.add_controller(scrollbar_drag);

        let vadj = edit_scrolled.vadjustment();
        let weak_vadj = Rc::downgrade(self);
        vadj.connect_value_changed(move |adj| {
            let Some(g) = weak_vadj.upgrade() else { return };
            if g.is_applying_scroll() {
                return;
            }
            let user_moved = {
                let Ok(st) = g.active.try_borrow() else {
                    return;
                };
                st.as_ref().is_some_and(|a| {
                    allocation_is_stable(adj, a.last_allocation)
                        && a.last_applied_scroll.is_some_and(|applied| {
                            let max_y = (adj.upper() - adj.page_size()).max(0.0);
                            let clamped_applied = applied.min(max_y);
                            (adj.value() - clamped_applied).abs() > 2.5
                        })
                })
            };
            if user_moved {
                g.cancel();
            }
        });

        // 5. live_preview_blocks 首轮重排完成后静默补偿前置块高度变化
        let weak_rep = Rc::downgrade(self);
        let weak_view = edit_view.downgrade();
        let weak_buf = edit_view.buffer().downgrade();
        let weak_scrolled = edit_scrolled.downgrade();
        let weak_blocks = live_preview_blocks.downgrade();
        live_preview_blocks.set_on_repositioned(Some(Rc::new(move || {
            let (Some(g), Some(view), Some(buf), Some(scrolled)) = (
                weak_rep.upgrade(),
                weak_view.upgrade(),
                weak_buf.upgrade(),
                weak_scrolled.upgrade(),
            ) else {
                return;
            };
            let blocks = weak_blocks.upgrade();
            g.reapply_with_blocks(&view, &buf, &scrolled, blocks.as_ref());
        })));
    }

    fn arm(&self, active: ActiveEditAnchor) {
        if let Some(src) = self.settle_source.borrow_mut().take() {
            src.remove();
        }
        *self.active.borrow_mut() = Some(active);
    }

    /// 按锚点当前 `line_yrange` 与 `viewport_offset_y` 精确静默回写 `vadjustment`。
    /// 返回 `true` 表示锚点仍处于活跃态，返回 `false` 表示已释放。
    #[cfg(test)]
    pub fn reapply_if_active(
        &self,
        edit_view: &gtk4::TextView,
        edit_buffer: &gtk4::TextBuffer,
        edit_scrolled: &gtk4::ScrolledWindow,
    ) -> bool {
        self.reapply_with_blocks(edit_view, edit_buffer, edit_scrolled, None)
    }

    pub fn reapply_with_blocks(
        &self,
        edit_view: &gtk4::TextView,
        edit_buffer: &gtk4::TextBuffer,
        edit_scrolled: &gtk4::ScrolledWindow,
        blocks: Option<&LivePreviewBlocksController>,
    ) -> bool {
        let mut guard = self.active.borrow_mut();
        let Some(st) = guard.as_mut() else {
            return false;
        };
        if edit_buffer.cursor_position() != st.expected_cursor {
            *guard = None;
            return false;
        }
        if !edit_view.is_mapped() || edit_view.width() <= 0 {
            return true;
        }
        let vadj = edit_scrolled.vadjustment();
        let allocation_stable = allocation_is_stable(&vadj, st.last_allocation);
        if allocation_stable && let Some(applied) = st.last_applied_scroll {
            let max_y = (vadj.upper() - vadj.page_size()).max(0.0);
            if (vadj.value() - applied.min(max_y)).abs() > 2.5 {
                *guard = None;
                return false;
            }
        }
        let target_doc_y = match st.measure {
            EditAnchorMeasure::LineTop => {
                edit_char_doc_y(edit_view, edit_buffer, st.anchor_char_off)
            }
            EditAnchorMeasure::GlyphTop | EditAnchorMeasure::FindMatch => {
                edit_char_glyph_doc_y(edit_view, edit_buffer, st.anchor_char_off)
            }
            EditAnchorMeasure::CursorTop | EditAnchorMeasure::VisibleCursorTop => {
                let iter = edit_buffer.iter_at_offset(st.anchor_char_off as i32);
                let (strong, _) = edit_view.cursor_locations(Some(&iter));
                f64::from(strong.y() + edit_view.top_margin())
            }
            EditAnchorMeasure::InlineCodeLine { inner_char_offset } => blocks
                .and_then(|b| {
                    b.active_code_target_doc_y(edit_view, edit_scrolled, inner_char_offset)
                })
                .unwrap_or_else(|| edit_char_doc_y(edit_view, edit_buffer, st.anchor_char_off)),
            EditAnchorMeasure::InlineTableCell { row, col } => blocks
                .and_then(|b| b.active_table_cell_doc_y(edit_view, edit_scrolled, row, col))
                .unwrap_or_else(|| edit_char_doc_y(edit_view, edit_buffer, st.anchor_char_off)),
        };
        let max_y = (vadj.upper() - vadj.page_size()).max(0.0);
        let offset_y = match st.measure {
            EditAnchorMeasure::FindMatch => vadj.page_size() * 0.3,
            EditAnchorMeasure::VisibleCursorTop => {
                let iter = edit_buffer.iter_at_offset(st.anchor_char_off as i32);
                let (caret, _) = edit_view.cursor_locations(Some(&iter));
                st.anchor
                    .viewport_offset_y
                    .min((vadj.page_size() - f64::from(caret.height())).max(0.0))
            }
            _ => st.anchor.viewport_offset_y,
        };
        let desired = (target_doc_y - offset_y).clamp(0.0, max_y);
        if (vadj.value() - desired).abs() > 0.5 || st.last_applied_scroll.is_none() {
            self.applying_scroll.set(true);
            vadj.set_value(desired);
            self.applying_scroll.set(false);
        }
        let actual_after = vadj.value();
        st.last_applied_scroll = Some(actual_after);
        st.last_allocation = Some((vadj.upper(), vadj.page_size()));
        if allocation_stable
            && st
                .last_anchor_doc_y
                .is_some_and(|prev| (prev - target_doc_y).abs() <= 0.5)
        {
            st.stable_ticks = st.stable_ticks.saturating_add(1);
        } else {
            st.stable_ticks = 0;
            st.last_anchor_doc_y = Some(target_doc_y);
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn follow(
        self: &Rc<Self>,
        view: &gtk4::TextView,
        scrolled: &gtk4::ScrolledWindow,
        host: &crate::platform::HortusEditHost,
        blocks: &LivePreviewBlocksController,
        anchor_char_off: usize,
        anchor: ModeSwitchAnchor,
        measure: EditAnchorMeasure,
    ) {
        let buffer = view.buffer();
        blocks.cancel_viewport_anchor();
        self.arm(ActiveEditAnchor {
            anchor,
            anchor_char_off: anchor_char_off.min(buffer.char_count() as usize),
            measure,
            expected_cursor: buffer.cursor_position(),
            last_applied_scroll: None,
            last_allocation: None,
            last_anchor_doc_y: None,
            stable_ticks: 0,
            deadline: Instant::now() + Duration::from_millis(550),
            focus_inline: matches!(
                measure,
                EditAnchorMeasure::InlineCodeLine { .. }
                    | EditAnchorMeasure::InlineTableCell { .. }
            ),
        });
        let mapped = view.is_mapped() && view.width() > 0;
        if mapped {
            host.sync_margins_for_width(host.width());
            self.reapply_with_blocks(view, &buffer, scrolled, Some(blocks));
        }
        let weak = Rc::downgrade(self);
        let view = view.downgrade();
        let scrolled = scrolled.downgrade();
        let host = host.downgrade();
        let blocks = blocks.downgrade();
        let source = glib::timeout_add_local(Duration::from_millis(24), move || {
            let Some(guard) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if let (Some(view), Some(scrolled), Some(host), Some(blocks)) = (
                view.upgrade(),
                scrolled.upgrade(),
                host.upgrade(),
                blocks.upgrade(),
            ) {
                let mapped = view.is_mapped() && view.width() > 0;
                if !mapped {
                    return glib::ControlFlow::Continue;
                }
                let focus_inline = guard
                    .active
                    .borrow()
                    .as_ref()
                    .is_some_and(|a| a.focus_inline);
                if mapped && focus_inline {
                    guard.applying_scroll.set(true);
                    let finished = blocks.ensure_active_inline_focus();
                    guard.applying_scroll.set(false);
                    if let Some(anchor) = guard.active.borrow_mut().as_mut() {
                        anchor.focus_inline = !finished;
                    }
                }
                host.sync_margins_for_width(host.width());
                if guard.reapply_with_blocks(&view, &view.buffer(), &scrolled, Some(&blocks)) {
                    let pending =
                        blocks.has_pending_reposition() || blocks.has_pending_preparation();
                    let done = guard.active.borrow().as_ref().is_none_or(|anchor| {
                        (!pending && mapped && anchor.stable_ticks >= 2 && !anchor.focus_inline)
                            || (!pending && Instant::now() >= anchor.deadline)
                            || (!mapped && Instant::now() >= anchor.deadline)
                    });
                    if !done {
                        return glib::ControlFlow::Continue;
                    }
                }
            }
            guard.settle_source.borrow_mut().take();
            guard.cancel();
            glib::ControlFlow::Break
        });
        *self.settle_source.borrow_mut() = Some(source);
    }
}

fn allocation_is_stable(adj: &gtk4::Adjustment, last: Option<(f64, f64)>) -> bool {
    last.is_some_and(|(upper, page)| {
        (adj.upper() - upper).abs() <= 1.0 && (adj.page_size() - page).abs() <= 1.0
    })
}

/// 计算编辑态某字符字形顶部在滚动文档空间中的 Y 坐标（`top_margin + iter_location.y`）。
pub fn edit_char_glyph_doc_y(
    edit_view: &gtk4::TextView,
    edit_buffer: &gtk4::TextBuffer,
    char_off: usize,
) -> f64 {
    let clamped = char_off.min(edit_buffer.char_count().max(0) as usize);
    let iter = edit_buffer.iter_at_offset(clamped as i32);
    let rect = edit_view.iter_location(&iter);
    f64::from(edit_view.top_margin()) + f64::from(rect.y())
}

/// 计算编辑态某字符所在行顶部在滚动文档空间中的 Y 坐标（`top_margin + line_yrange.0`）。
pub fn edit_char_doc_y(
    edit_view: &gtk4::TextView,
    edit_buffer: &gtk4::TextBuffer,
    char_off: usize,
) -> f64 {
    let clamped = char_off.min(edit_buffer.char_count().max(0) as usize);
    let iter = edit_buffer.iter_at_offset(clamped as i32);
    let (line_y, _) = edit_view.line_yrange(&iter);
    f64::from(edit_view.top_margin()) + f64::from(line_y)
}

/// 采样当前编辑态视口顶部首个可见行的 `(source_utf16, viewport_offset_y)`。
/// 若顶边恰好落在折叠块上，自动对齐至该块首行以匹配阅读态对应块级卡片顶边。
pub fn capture_edit_anchor(
    edit_view: &gtk4::TextView,
    edit_buffer: &gtk4::TextBuffer,
    edit_scrolled: &gtk4::ScrolledWindow,
    blocks: &LivePreviewBlocksController,
    edit_text: &str,
) -> ModeSwitchAnchor {
    let scroll_val = edit_scrolled.vadjustment().value();
    if scroll_val <= 1.0 {
        return ModeSwitchAnchor::TOP;
    }
    let top_margin = f64::from(edit_view.top_margin());
    let top_by = (scroll_val - top_margin).max(0.0) as i32;
    let (mut iter, _) = edit_view.line_at_y(top_by);
    let mut line_idx = iter.line().max(0) as usize;

    // 若命中折叠块内部/末行 pad，则对齐至该块首行
    if let Some((first_line, _)) = blocks.block_range_at_line(line_idx, true)
        && let Some(first_it) = edit_buffer.iter_at_line(first_line as i32)
    {
        iter = first_it;
        line_idx = first_line;
    } else if let Some(line_start_it) = edit_buffer.iter_at_line(line_idx as i32) {
        iter = line_start_it;
    }

    let (line_y, _) = edit_view.line_yrange(&iter);
    let doc_y = top_margin + f64::from(line_y);
    let viewport_offset_y = doc_y - scroll_val;
    let char_off = iter.offset().max(0) as usize;
    let source_utf16 = Utf16Mapper::new(edit_text).char_to_utf16(char_off) as u64;
    let _ = line_idx;
    ModeSwitchAnchor {
        source_utf16,
        viewport_offset_y,
    }
}

/// 采样当前阅读态视口顶部首个可见元素的 `(source_utf16, viewport_offset_y)`。
pub fn capture_reading_anchor(reading: &ReadingSurfaceHandle) -> ModeSwitchAnchor {
    reading.capture_anchor()
}

/// 选择切入编辑态时的光标落点：
/// - `expand_block_at_anchor == true`（如从阅读卡片点击进入源码）：精确落于目标字符；
/// - `expand_block_at_anchor == false`（如 `Ctrl+E` 切换模式）：若目标行落在折叠块内，优先选邻近非块行以免切态瞬间展开块引发高度突变。
pub(crate) fn choose_edit_cursor_char(
    edit_buffer: &gtk4::TextBuffer,
    blocks: &LivePreviewBlocksController,
    anchor_char_off: usize,
    expand_block_at_anchor: bool,
) -> usize {
    let total_chars = edit_buffer.char_count().max(0) as usize;
    let clamped = anchor_char_off.min(total_chars);
    if expand_block_at_anchor {
        return clamped;
    }
    let anchor_line = edit_buffer.iter_at_offset(clamped as i32).line().max(0) as usize;
    let Some((b_first, b_last)) = blocks.block_range_at_line(anchor_line, false) else {
        return clamped;
    };
    let total_lines = edit_buffer.line_count().max(1) as usize;
    // 优先向后寻找首个非块且非空行，再退回向前寻找
    for line in (b_last + 1)..total_lines {
        if blocks.block_range_at_line(line, false).is_none()
            && let Some(it) = edit_buffer.iter_at_line(line as i32)
        {
            let mut end = it;
            if !end.ends_line() {
                let _ = end.forward_to_line_end();
            }
            if !edit_buffer.text(&it, &end, true).trim().is_empty() {
                return it.offset().max(0) as usize;
            }
        }
    }
    for line in (0..b_first).rev() {
        if blocks.block_range_at_line(line, false).is_none()
            && let Some(it) = edit_buffer.iter_at_line(line as i32)
        {
            let mut end = it;
            if !end.ends_line() {
                let _ = end.forward_to_line_end();
            }
            if !edit_buffer.text(&it, &end, true).trim().is_empty() {
                return it.offset().max(0) as usize;
            }
        }
    }
    if b_last + 1 < total_lines
        && let Some(it) = edit_buffer.iter_at_line((b_last + 1) as i32)
    {
        return it.offset().max(0) as usize;
    }
    clamped
}

/// 保留可见插入点的字形位置。光标在视口外时，保留视口顶部的字形。
pub(crate) fn capture_source_mode_anchor(
    edit_view: &gtk4::TextView,
    edit_buffer: &gtk4::TextBuffer,
    edit_scrolled: &gtk4::ScrolledWindow,
    edit_text: &str,
) -> (usize, ModeSwitchAnchor) {
    let adj = edit_scrolled.vadjustment();
    let insert = edit_buffer.iter_at_mark(&edit_buffer.get_insert());
    let (caret, _) = edit_view.cursor_locations(Some(&insert));
    let caret_y = f64::from(caret.y() + edit_view.top_margin()) - adj.value();
    let (iter, offset_y) = if caret_y < adj.page_size() && caret_y + f64::from(caret.height()) > 0.0
    {
        (insert, caret_y)
    } else {
        let rect = edit_view.visible_rect();
        let iter = edit_view
            .iter_at_location(rect.x(), rect.y())
            .unwrap_or_else(|| edit_view.line_at_y(rect.y()).0);
        let (glyph, _) = edit_view.cursor_locations(Some(&iter));
        (
            iter,
            f64::from(glyph.y() + edit_view.top_margin()) - adj.value(),
        )
    };
    let char_off = iter.offset() as usize;
    let source_utf16 = edit_text
        .chars()
        .take(char_off)
        .map(char::len_utf16)
        .sum::<usize>() as u64;
    (
        char_off,
        ModeSwitchAnchor {
            source_utf16,
            viewport_offset_y: offset_y,
        },
    )
}

/// 同 `capture_source_mode_anchor`，但复用 `EditState` 稀疏检查点在 `O(log N)` 内计算 UTF-16 偏移。
pub(crate) fn capture_source_mode_anchor_for_edit(
    edit_view: &gtk4::TextView,
    edit_buffer: &gtk4::TextBuffer,
    edit_scrolled: &gtk4::ScrolledWindow,
    edit_state: &mut crate::editor::session_controller::EditState,
) -> (usize, ModeSwitchAnchor) {
    let (char_off, mut anchor) =
        capture_source_mode_anchor(edit_view, edit_buffer, edit_scrolled, "");
    anchor.source_utf16 = edit_state.char_to_utf16(char_off) as u64;
    (char_off, anchor)
}

/// 切入/退出源码模式后的无损光标保锚：严禁移动用户当前光标或选区，仅在布局与块重排收敛期间静默补偿 `vadjustment`。
pub(crate) fn launch_source_mode_anchor_sync(
    win: &Rc<WindowInner>,
    rel: &str,
    anchor_char_off: usize,
    anchor: ModeSwitchAnchor,
    scroll_gen: u64,
) {
    launch_reading_dblclick_anchor_sync(
        win,
        rel,
        anchor_char_off,
        anchor,
        EditAnchorMeasure::CursorTop,
        scroll_gen,
    );
}

/// 阅读态双击切入编辑后的零跳动保锚。
pub(crate) fn launch_reading_dblclick_anchor_sync(
    win: &WindowInner,
    rel: &str,
    anchor_char_off: usize,
    anchor: ModeSwitchAnchor,
    measure: EditAnchorMeasure,
    scroll_gen: u64,
) {
    let info = win
        .state
        .borrow()
        .tabs
        .get(rel)
        .filter(|tab| tab.edit_scroll_gen == scroll_gen && (tab.editing || tab.source_mode))
        .map(|tab| {
            (
                tab.edit_view.clone(),
                tab.edit_scrolled.clone(),
                tab.edit_host.clone(),
                tab.live_preview_blocks.clone(),
                Rc::clone(&tab.mode_anchor),
            )
        });
    if let Some((view, scrolled, host, blocks, guard)) = info {
        guard.follow(
            &view,
            &scrolled,
            &host,
            &blocks,
            anchor_char_off,
            anchor,
            measure,
        );
    }
}

/// 启动阅读→编辑静默保锚，在首次映射及块重排后精确还原视口位置。
pub(crate) fn launch_edit_anchor_sync(
    win: &WindowInner,
    rel: &str,
    anchor: ModeSwitchAnchor,
    scroll_gen: u64,
    expand_block_at_anchor: bool,
    _attempts_left: u8,
) {
    let info = win
        .state
        .borrow()
        .tabs
        .get(rel)
        .filter(|tab| tab.edit_scroll_gen == scroll_gen && (tab.editing || tab.source_mode))
        .map(|tab| {
            (
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.edit_scrolled.clone(),
                tab.edit_host.clone(),
                tab.live_preview_blocks.clone(),
                Rc::clone(&tab.mode_anchor),
                crate::core::utf16_offset_to_char_offset(
                    &tab.edit_state.borrow().text,
                    anchor.source_utf16 as usize,
                ),
            )
        });
    let Some((view, buffer, scrolled, host, blocks, guard, char_off)) = info else {
        return;
    };
    let cursor = choose_edit_cursor_char(&buffer, &blocks, char_off, expand_block_at_anchor);
    buffer.place_cursor(&buffer.iter_at_offset(cursor as i32));
    if anchor.is_top() {
        guard.cancel();
        scrolled.vadjustment().set_value(0.0);
    } else {
        guard.follow(
            &view,
            &scrolled,
            &host,
            &blocks,
            char_off,
            anchor,
            EditAnchorMeasure::LineTop,
        );
    }
}

/// 切回复用态阅读表面时精确恢复 `(source_utf16, viewport_offset_y)`。
pub(crate) fn restore_reading_anchor_now_or_settle(
    win: &Rc<WindowInner>,
    rel: &str,
    reading: &ReadingSurfaceHandle,
    anchor: ModeSwitchAnchor,
) {
    if anchor.is_top() {
        reading.scroll_to_anchor(ModeSwitchAnchor::TOP);
        return;
    }
    if reading.content_box.height() > 0 && reading.scrolled.vadjustment().upper() > 0.0 {
        reading.scroll_to_anchor(anchor);
    }
    let Some((tab_id, vault_open_gen)) = ({
        let st = win.state.borrow();
        st.tabs.get(rel).map(|t| (t.tab_id, st.vault_open_gen))
    }) else {
        return;
    };
    let expected_token = reading.scroll_token();
    crate::window::outline::schedule_reading_scroll_restore(
        Rc::downgrade(win),
        tab_id,
        vault_open_gen,
        reading.surface_id(),
        ReadingScrollTarget::Anchor(anchor),
        expected_token,
        reading.scrolled.vadjustment().upper(),
        0,
        10,
    );
}

impl Drop for EditAnchorGuard {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
impl EditAnchorGuard {
    pub(crate) fn set_test_settle_source(&self, src: glib::SourceId) {
        if let Some(old) = self.settle_source.borrow_mut().replace(src) {
            old.remove();
        }
    }
}

#[cfg(test)]
#[path = "mode_anchor_tests.rs"]
mod tests;
