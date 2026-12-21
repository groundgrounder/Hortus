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
    InlineCodeLine { inner_char_offset: Option<usize> },
    InlineTableCell { row: usize, col: usize },
}

struct ActiveEditAnchor {
    generation: u64,
    anchor: ModeSwitchAnchor,
    anchor_char_off: usize,
    measure: EditAnchorMeasure,
    expected_cursor: i32,
    last_applied_scroll: Option<f64>,
    last_applied_upper: Option<f64>,
    last_anchor_doc_y: Option<f64>,
    stable_ticks: u8,
    deadline: Instant,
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
        scroll_ctrl.connect_scroll(move |_, _, _| {
            if let Some(g) = weak_scroll.upgrade() {
                g.cancel();
            }
            glib::Propagation::Proceed
        });
        edit_scrolled.add_controller(scroll_ctrl);

        // 2. 键盘输入或方向/翻页键
        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak_key = Rc::downgrade(self);
        key_ctrl.connect_key_pressed(move |_, _, _, _| {
            if let Some(g) = weak_key.upgrade() {
                g.cancel();
            }
            glib::Propagation::Proceed
        });
        edit_view.add_controller(key_ctrl);

        // 3. 鼠标点击编辑区
        let click_ctrl = gtk4::GestureClick::new();
        click_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak_click = Rc::downgrade(self);
        click_ctrl.connect_pressed(move |_, _, _, _| {
            if let Some(g) = weak_click.upgrade() {
                g.cancel();
            }
        });
        edit_view.add_controller(click_ctrl);

        // 4. 滚动条直接拖动或程序外部改写 vadjustment
        let vadj = edit_scrolled.vadjustment();
        let weak_vadj = Rc::downgrade(self);
        vadj.connect_value_changed(move |adj| {
            let Some(g) = weak_vadj.upgrade() else { return };
            if g.is_applying_scroll() {
                return;
            }
            let user_moved = {
                let st = g.active.borrow();
                st.as_ref().is_some_and(|a| {
                    let upper_stable = a
                        .last_applied_upper
                        .is_some_and(|u| (adj.upper() - u).abs() <= 1.0);
                    upper_stable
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
        let upper_stable = st
            .last_applied_upper
            .is_some_and(|u| (vadj.upper() - u).abs() <= 1.0);
        if upper_stable && let Some(applied) = st.last_applied_scroll {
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
            EditAnchorMeasure::GlyphTop => {
                edit_char_glyph_doc_y(edit_view, edit_buffer, st.anchor_char_off)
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
        let desired = if st.anchor.is_top() {
            0.0
        } else {
            (target_doc_y - st.anchor.viewport_offset_y).clamp(0.0, max_y)
        };
        if (vadj.value() - desired).abs() > 0.5 || st.last_applied_scroll.is_none() {
            self.applying_scroll.set(true);
            vadj.set_value(desired);
            self.applying_scroll.set(false);
        }
        let actual_after = vadj.value();
        st.last_applied_scroll = Some(actual_after);
        st.last_applied_upper = Some(vadj.upper());
        if st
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

/// 采样切入/退出源码模式时的保锚目标：若当前光标所在行位于视口内，优先锚定光标行，
/// 否则退回视口顶部首个可见行，减少源码与实时预览切换时的画面跳跃。
pub(crate) fn capture_source_mode_anchor(
    edit_view: &gtk4::TextView,
    edit_buffer: &gtk4::TextBuffer,
    edit_scrolled: &gtk4::ScrolledWindow,
    blocks: &LivePreviewBlocksController,
    edit_text: &str,
) -> (usize, ModeSwitchAnchor) {
    let scroll_val = edit_scrolled.vadjustment().value();
    let page_h = edit_scrolled
        .vadjustment()
        .page_size()
        .max(f64::from(edit_view.height().max(1)));
    let top_margin = f64::from(edit_view.top_margin());
    let cur_it = edit_buffer.iter_at_mark(&edit_buffer.get_insert());
    let cur_line = cur_it.line().max(0) as usize;
    let cur_line_start = edit_buffer.iter_at_line(cur_line as i32).unwrap_or(cur_it);
    let (cur_y, cur_h) = edit_view.line_yrange(&cur_line_start);
    let cur_doc_y = top_margin + f64::from(cur_y);
    let cur_vp_y = cur_doc_y - scroll_val;
    if cur_vp_y >= -f64::from(cur_h.max(16)) && cur_vp_y <= page_h {
        let char_off = cur_line_start.offset().max(0) as usize;
        let source_utf16 = Utf16Mapper::new(edit_text).char_to_utf16(char_off) as u64;
        return (
            char_off,
            ModeSwitchAnchor {
                source_utf16,
                viewport_offset_y: cur_vp_y.clamp(0.0, page_h),
            },
        );
    }
    let anchor = capture_edit_anchor(edit_view, edit_buffer, edit_scrolled, blocks, edit_text);
    let mapper = Utf16Mapper::new(edit_text);
    let char_off = mapper
        .utf16_to_char(anchor.source_utf16 as usize)
        .min(edit_buffer.char_count().max(0) as usize);
    (char_off, anchor)
}

/// 切入/退出源码模式后的无损光标保锚：严禁移动用户当前光标或选区，仅在布局与块重排收敛期间静默补偿 `vadjustment`。
pub(crate) fn launch_source_mode_anchor_sync(
    win: &Rc<WindowInner>,
    rel: &str,
    anchor_char_off: usize,
    anchor: ModeSwitchAnchor,
    scroll_gen: u64,
    attempts_left: u8,
) {
    if anchor.is_top() {
        let info = {
            let st = win.state.borrow();
            st.tabs
                .get(rel)
                .map(|t| (t.edit_scrolled.clone(), Rc::clone(&t.mode_anchor)))
        };
        if let Some((scrolled, guard)) = info {
            guard.cancel();
            scrolled.vadjustment().set_value(0.0);
        }
        return;
    }
    launch_reading_dblclick_anchor_sync(
        win,
        rel,
        anchor_char_off,
        anchor,
        EditAnchorMeasure::LineTop,
        scroll_gen,
        attempts_left,
    );
}

/// 阅读态双击切入编辑后的零跳动保锚：不改外层光标，按目标口径（字形/行顶/原位代码行/原位表格格）收敛滚动。
#[allow(clippy::too_many_arguments)]
pub(crate) fn launch_reading_dblclick_anchor_sync(
    win: &Rc<WindowInner>,
    rel: &str,
    anchor_char_off: usize,
    anchor: ModeSwitchAnchor,
    measure: EditAnchorMeasure,
    scroll_gen: u64,
    attempts_left: u8,
) {
    let info = {
        let st = win.state.borrow();
        st.tabs.get(rel).map(|tab| {
            (
                tab.tab_id,
                st.vault_open_gen,
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.edit_scrolled.clone(),
                tab.live_preview_blocks.clone(),
                Rc::clone(&tab.mode_anchor),
            )
        })
    };
    let Some((tab_id, vault_open_gen, edit_view, edit_buffer, edit_scrolled, blocks, guard)) = info
    else {
        return;
    };
    let clamped_anchor = anchor_char_off.min(edit_buffer.char_count().max(0) as usize);
    let expected_cursor = edit_buffer.cursor_position();
    guard.arm(ActiveEditAnchor {
        generation: scroll_gen,
        anchor,
        anchor_char_off: clamped_anchor,
        measure,
        expected_cursor,
        last_applied_scroll: None,
        last_applied_upper: None,
        last_anchor_doc_y: None,
        stable_ticks: 0,
        deadline: Instant::now() + Duration::from_millis(550),
    });
    if edit_view.is_mapped() && edit_view.width() > 0 {
        let _ = guard.reapply_with_blocks(&edit_view, &edit_buffer, &edit_scrolled, Some(&blocks));
    }
    schedule_edit_anchor_settle(
        Rc::downgrade(win),
        tab_id,
        vault_open_gen,
        scroll_gen,
        attempts_left,
    );
}

/// 启动阅读→编辑静默保锚，在视图首次映射及 `live_preview_blocks` 首轮重排后精确还原 `viewport_offset_y`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn launch_edit_anchor_sync(
    win: &Rc<WindowInner>,
    rel: &str,
    anchor: ModeSwitchAnchor,
    scroll_gen: u64,
    expand_block_at_anchor: bool,
    attempts_left: u8,
) {
    let info = {
        let st = win.state.borrow();
        st.tabs.get(rel).map(|tab| {
            (
                tab.tab_id,
                st.vault_open_gen,
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.edit_scrolled.clone(),
                tab.live_preview_blocks.clone(),
                Rc::clone(&tab.mode_anchor),
                tab.edit_state.borrow().text.clone(),
            )
        })
    };
    let Some((tab_id, vault_open_gen, edit_view, edit_buffer, edit_scrolled, blocks, guard, text)) =
        info
    else {
        return;
    };

    if anchor.is_top() {
        guard.cancel();
        let cursor_char = choose_edit_cursor_char(&edit_buffer, &blocks, 0, expand_block_at_anchor);
        let cursor_it = edit_buffer.iter_at_offset(cursor_char as i32);
        edit_buffer.place_cursor(&cursor_it);
        edit_scrolled.vadjustment().set_value(0.0);
        return;
    }

    let mapper = Utf16Mapper::new(&text);
    let anchor_char_off = mapper
        .utf16_to_char(anchor.source_utf16 as usize)
        .min(edit_buffer.char_count().max(0) as usize);
    let cursor_char = choose_edit_cursor_char(
        &edit_buffer,
        &blocks,
        anchor_char_off,
        expand_block_at_anchor,
    );
    let cursor_it = edit_buffer.iter_at_offset(cursor_char as i32);
    edit_buffer.place_cursor(&cursor_it);
    let expected_cursor = edit_buffer.cursor_position();

    guard.arm(ActiveEditAnchor {
        generation: scroll_gen,
        anchor,
        anchor_char_off,
        measure: EditAnchorMeasure::LineTop,
        expected_cursor,
        last_applied_scroll: None,
        last_applied_upper: None,
        last_anchor_doc_y: None,
        stable_ticks: 0,
        deadline: Instant::now() + Duration::from_millis(450),
    });

    if edit_view.is_mapped() && edit_view.width() > 0 {
        let _ = guard.reapply_with_blocks(&edit_view, &edit_buffer, &edit_scrolled, Some(&blocks));
    }

    schedule_edit_anchor_settle(
        Rc::downgrade(win),
        tab_id,
        vault_open_gen,
        scroll_gen,
        attempts_left,
    );
}

fn schedule_edit_anchor_settle(
    weak_win: std::rc::Weak<WindowInner>,
    tab_id: u64,
    vault_open_gen: u64,
    expected_gen: u64,
    attempts_left: u8,
) {
    let weak_cb = weak_win.clone();
    let src = glib::idle_add_local_once(move || {
        let Some(win) = weak_cb.upgrade() else {
            return;
        };
        let info = {
            let st = win.state.borrow();
            st.tab_by_identity(tab_id, vault_open_gen, None).map(|tab| {
                (
                    tab.editing || tab.source_mode,
                    tab.edit_scroll_gen,
                    tab.edit_view.clone(),
                    tab.edit_buffer.clone(),
                    tab.edit_scrolled.clone(),
                    tab.edit_host.clone(),
                    tab.live_preview_blocks.clone(),
                    Rc::clone(&tab.mode_anchor),
                )
            })
        };
        let Some((
            using_edit_surface,
            cur_gen,
            edit_view,
            edit_buffer,
            edit_scrolled,
            edit_host,
            blocks,
            guard,
        )) = info
        else {
            return;
        };
        guard.settle_source.borrow_mut().take();
        if !using_edit_surface || cur_gen != expected_gen {
            guard.cancel();
            return;
        }
        let gen_matches = guard
            .active
            .borrow()
            .as_ref()
            .is_some_and(|a| a.generation == expected_gen);
        if !gen_matches {
            return;
        }
        let mapped = edit_view.is_mapped() && edit_view.width() > 0 && edit_host.width() > 0;
        if mapped {
            edit_host.sync_margins_for_width(edit_host.width());
            let is_inline = guard.active.borrow().as_ref().is_some_and(|a| {
                matches!(
                    a.measure,
                    EditAnchorMeasure::InlineCodeLine { .. }
                        | EditAnchorMeasure::InlineTableCell { .. }
                )
            });
            if is_inline {
                guard.applying_scroll.set(true);
                blocks.ensure_active_inline_focus();
                guard.applying_scroll.set(false);
            }
            if !guard.reapply_with_blocks(&edit_view, &edit_buffer, &edit_scrolled, Some(&blocks)) {
                return;
            }
        }
        let should_release = {
            let st = guard.active.borrow();
            match st.as_ref() {
                None => true,
                Some(a) => {
                    (mapped && !blocks.has_pending_reposition() && a.stable_ticks >= 2)
                        || Instant::now() >= a.deadline
                        || attempts_left == 0
                }
            }
        };
        if should_release {
            guard.cancel();
            return;
        }
        let weak_next = Rc::downgrade(&win);
        let guard_next = Rc::clone(&guard);
        let next_src = if mapped {
            glib::timeout_add_local_once(Duration::from_millis(24), move || {
                guard_next.settle_source.borrow_mut().take();
                schedule_edit_anchor_settle(
                    weak_next,
                    tab_id,
                    vault_open_gen,
                    expected_gen,
                    attempts_left.saturating_sub(1),
                );
            })
        } else {
            glib::timeout_add_local_once(Duration::from_millis(16), move || {
                guard_next.settle_source.borrow_mut().take();
                schedule_edit_anchor_settle(
                    weak_next,
                    tab_id,
                    vault_open_gen,
                    expected_gen,
                    attempts_left.saturating_sub(1),
                );
            })
        };
        *guard.settle_source.borrow_mut() = Some(next_src);
    });
    if let Some(win) = weak_win.upgrade()
        && let Some(guard) = win
            .state
            .borrow()
            .tab_by_identity(tab_id, vault_open_gen, None)
            .map(|t| Rc::clone(&t.mode_anchor))
    {
        if let Some(old) = guard.settle_source.borrow_mut().replace(src) {
            old.remove();
        }
    } else {
        src.remove();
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
