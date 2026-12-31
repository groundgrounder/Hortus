// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态原生 GTK4 可视化表格格内编辑器组件：
//! - `EditableTableCard`：与阅读态 `build_table_widget` 1:1 共用渲染口径，支持原位切换格内 `TextView` 编辑器、
//!   乐观 0ms 本地刷新、后台 `PreparedMedia` 无缝合入非活动格与宽表按需横向滚入可视区；
//! - `TableFloatingActionBar`：纯浮层（叠放于外层 `edit_overlay`，0px 文档高度变化），表顶空间不足时自动翻停至表底；
//! - `build_table_context_menu`：原生 `gtk4::Popover` 单元格右键菜单；
//! - 全程仅持弱引用，`teardown()` 彻底清理全部回调与子控件，保证零循环引用。

use crate::editor::format_toolbar::apply_format_to_buffer;
use crate::editor::table_editor_model::{TableAction, TableAlign, TableEditorModel};
use crate::i18n::{Key, tr};
use crate::platform::icons::{TableIconKind, create_table_icon_image};
use crate::render::media::{
    LinkOpenCallback, LinkOpenUriCallback, LocalTableCell, PreparedMedia,
    TABLE_VIRTUAL_BOTTOM_SPACER_ROW, TABLE_VIRTUAL_EST_ROW_HEIGHT, TABLE_VIRTUAL_INITIAL_DATA_ROWS,
    TABLE_VIRTUAL_MAX_MOUNTED_DATA_ROWS, TABLE_VIRTUAL_ROW_THRESHOLD,
    build_table_cell_content_widget, cell_has_links, compute_table_row_window,
    effective_frame_widths,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::graphene;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const CELL_MIN_HEIGHT_PX: i32 = 32;
const DEFAULT_NEW_COL_WIDTH: f64 = 120.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableCellKeyAction {
    TabForward,
    TabBackward,
    ReturnNextRow,
    UpEdge,
    DownEdge,
    Escape,
    UndoExternal,
    RedoExternal,
}

type CellClickedCb = Rc<dyn Fn(u64, usize, usize)>;
type CellRightClickedCb = Rc<dyn Fn(u64, usize, usize, gtk4::Widget, f64, f64)>;
type CellKeyCb = Rc<dyn Fn(u64, usize, usize, TableCellKeyAction) -> bool>;
type CellFocusOutCb = Rc<dyn Fn(u64, usize, usize)>;
type CellChangedCb = Rc<dyn Fn(u64, usize, usize)>;
type CellSelectionChangedCb = Rc<dyn Fn(u64, usize, usize)>;
type CellPreeditChangedCb = Rc<dyn Fn(u64, usize, usize, bool)>;
type CellPreeditEndedCb = Rc<dyn Fn(u64, usize, usize)>;
type CellFormatShortcutCb = Rc<dyn Fn(u64, usize, usize, hortus_ffi::MarkdownFormatAction) -> bool>;
type CanEditCb = Rc<dyn Fn() -> bool>;

#[derive(Clone)]
pub struct TableCardCallbacks {
    pub can_edit: CanEditCb,
    pub on_cell_clicked: CellClickedCb,
    pub on_cell_right_clicked: CellRightClickedCb,
    pub on_cell_key: CellKeyCb,
    pub on_cell_focus_out: CellFocusOutCb,
    pub on_cell_changed: CellChangedCb,
    pub on_cell_selection_changed: Option<CellSelectionChangedCb>,
    pub on_cell_preedit_changed: Option<CellPreeditChangedCb>,
    pub on_cell_preedit_ended: CellPreeditEndedCb,
    pub on_cell_format_shortcut: Option<CellFormatShortcutCb>,
    pub on_open_link: Option<LinkOpenCallback>,
    pub on_open_uri: Option<LinkOpenUriCallback>,
}

struct CellSlotEntry {
    frame: gtk4::Box,
    col_w: f64,
    has_links: bool,
}

struct ActiveCellEditor {
    row: usize,
    col: usize,
    text_view: gtk4::TextView,
    buffer: gtk4::TextBuffer,
    preedit_active: Rc<Cell<bool>>,
}

struct EditableTableCardInner {
    block_id: u64,
    root: gtk4::Widget,
    scroll: gtk4::ScrolledWindow,
    grid: gtk4::Grid,
    top_spacer: RefCell<Option<gtk4::Box>>,
    bottom_spacer: RefCell<Option<gtk4::Box>>,
    target_width: Cell<i32>,
    virtualized: Cell<bool>,
    total_rows: Cell<usize>,
    total_cols: Cell<usize>,
    window_range: Cell<(usize, usize)>,
    row_heights: RefCell<Vec<f64>>,
    cells: RefCell<Vec<Option<Vec<CellSlotEntry>>>>,
    col_widths: RefCell<Vec<f64>>,
    alignments: RefCell<Vec<TableAlign>>,
    last_media: RefCell<PreparedMedia>,
    optimistic_model: RefCell<Option<TableEditorModel>>,
    active_editor: RefCell<Option<ActiveCellEditor>>,
    callbacks: RefCell<Option<TableCardCallbacks>>,
}

#[derive(Clone)]
pub struct EditableTableCard {
    inner: Rc<EditableTableCardInner>,
}

impl EditableTableCard {
    pub fn new(
        block_id: u64,
        media: &PreparedMedia,
        col_w: i32,
        callbacks: TableCardCallbacks,
    ) -> Self {
        let grid = gtk4::Grid::new();
        grid.add_css_class("hortus-table-grid");
        grid.set_column_spacing(0);
        grid.set_row_spacing(0);
        grid.set_hexpand(true);
        grid.set_halign(gtk4::Align::Fill);
        grid.set_size_request(col_w.max(160), -1);

        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_width(false)
            .propagate_natural_height(true)
            .min_content_width(160)
            .hexpand(true)
            .halign(gtk4::Align::Fill)
            .child(&grid)
            .build();
        scroll.add_css_class("hortus-table-wrap");
        crate::platform::viewport::install_vertical_scroll_passthrough(&scroll);

        let frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        frame.add_css_class("hortus-live-block-frame");
        frame.set_hexpand(true);
        frame.set_halign(gtk4::Align::Fill);
        frame.append(&scroll);

        let col_widths: Vec<f64> = media.block.columns.iter().map(|&w| w.max(40.0)).collect();
        let alignments: Vec<TableAlign> = media
            .block
            .alignments
            .iter()
            .map(|&a| TableAlign::from_u8(a))
            .collect();

        let init_rows = usize::try_from(media.block.rows).unwrap_or(0);
        let inner = Rc::new(EditableTableCardInner {
            block_id,
            root: frame.upcast(),
            scroll,
            grid,
            top_spacer: RefCell::new(None),
            bottom_spacer: RefCell::new(None),
            target_width: Cell::new(col_w.max(160)),
            virtualized: Cell::new(init_rows > TABLE_VIRTUAL_ROW_THRESHOLD + 1),
            total_rows: Cell::new(init_rows),
            total_cols: Cell::new(col_widths.len()),
            window_range: Cell::new((1.min(init_rows), 1.min(init_rows))),
            row_heights: RefCell::new(vec![TABLE_VIRTUAL_EST_ROW_HEIGHT; init_rows]),
            cells: RefCell::new(Vec::new()),
            col_widths: RefCell::new(col_widths),
            alignments: RefCell::new(alignments),
            last_media: RefCell::new(media.clone()),
            optimistic_model: RefCell::new(None),
            active_editor: RefCell::new(None),
            callbacks: RefCell::new(Some(callbacks)),
        });

        let card = Self { inner };
        card.rebuild_grid_from_media(media);
        card.install_scroll_listener();
        card
    }

    pub fn widget(&self) -> &gtk4::Widget {
        &self.inner.root
    }

    /// 同步网格与各列最小宽度至外层编辑列宽，确保 `GtkGrid` / `GtkScrolledWindow` 在
    /// `for_size = -1` 与 `for_size = col_w` 下按完全一致的列宽排版，彻底消除 GTK4 测高倒挂告警。
    pub fn set_target_width(&self, col_w: i32) {
        let clamped = col_w.max(160);
        let prev = self.inner.target_width.replace(clamped);
        if self.inner.grid.size_request().0 != clamped {
            #[cfg(test)]
            crate::platform::viewport::note_slot_queue_resize();
            self.inner.grid.set_size_request(clamped, -1);
        }
        if prev != clamped {
            self.sync_cell_frame_min_widths();
        }
    }

    fn effective_frame_widths(&self, raw_widths: &[f64]) -> Vec<i32> {
        effective_frame_widths(raw_widths, self.inner.target_width.get())
    }

    fn sync_cell_frame_min_widths(&self) {
        let raw_widths = self.inner.col_widths.borrow().clone();
        if raw_widths.is_empty() {
            return;
        }
        let frame_widths = self.effective_frame_widths(&raw_widths);
        let cells = self.inner.cells.borrow();
        for row in cells.iter().flatten() {
            for (c, entry) in row.iter().enumerate() {
                if let Some(&fw) = frame_widths.get(c) {
                    entry.frame.set_size_request(fw, CELL_MIN_HEIGHT_PX);
                }
            }
        }
    }

    #[cfg(test)]
    pub fn is_virtualized(&self) -> bool {
        self.inner.virtualized.get()
    }

    #[cfg(test)]
    pub fn mounted_data_row_count(&self) -> usize {
        self.inner
            .cells
            .borrow()
            .iter()
            .enumerate()
            .filter(|&(r, row)| r > 0 && row.is_some())
            .count()
    }

    #[cfg(test)]
    pub fn mounted_range(&self) -> (usize, usize) {
        self.inner.window_range.get()
    }

    pub fn update_viewport_window(&self, viewport_top: f64, viewport_height: f64) {
        if !self.inner.virtualized.get() {
            return;
        }
        self.record_allocated_row_heights();
        let (ns, ne) = {
            let heights = self.inner.row_heights.borrow();
            compute_table_row_window(&heights, viewport_top, viewport_height)
        };
        if (ns, ne) != self.inner.window_range.get() {
            self.remount_body_window(ns, ne);
        }
    }

    fn record_allocated_row_heights(&self) {
        if !self.inner.virtualized.get() {
            return;
        }
        let cells = self.inner.cells.borrow();
        let mut heights = self.inner.row_heights.borrow_mut();
        for (r, row_opt) in cells.iter().enumerate() {
            if let Some(row) = row_opt
                && let Some(first) = row.first()
                && r < heights.len()
            {
                let h = first.frame.height();
                if h >= 16 {
                    heights[r] = f64::from(h);
                }
            }
        }
    }

    fn ensure_spacers(&self, cols: usize) {
        if !self.inner.virtualized.get() {
            *self.inner.top_spacer.borrow_mut() = None;
            *self.inner.bottom_spacer.borrow_mut() = None;
            return;
        }
        let top = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        top.set_visible(false);
        self.inner.grid.attach(&top, 0, 1, cols.max(1) as i32, 1);
        let bot = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        bot.set_visible(false);
        self.inner.grid.attach(
            &bot,
            0,
            TABLE_VIRTUAL_BOTTOM_SPACER_ROW,
            cols.max(1) as i32,
            1,
        );
        *self.inner.top_spacer.borrow_mut() = Some(top);
        *self.inner.bottom_spacer.borrow_mut() = Some(bot);
    }

    fn sync_spacers(&self, start: usize, end: usize) {
        if !self.inner.virtualized.get() {
            return;
        }
        let heights = self.inner.row_heights.borrow();
        let clamped_start = start.min(heights.len());
        let clamped_end = end.min(heights.len());
        let mut top_h: f64 = heights[1..clamped_start].iter().sum();
        let mut bot_h: f64 = heights[clamped_end..].iter().sum();
        let active_row = self
            .inner
            .active_editor
            .borrow()
            .as_ref()
            .map(|e| e.row)
            .filter(|&ar| ar > 0 && ar < heights.len());
        if let Some(ar) = active_row {
            let active_mounted = self
                .inner
                .cells
                .borrow()
                .get(ar)
                .is_some_and(Option::is_some);
            if active_mounted {
                if ar < clamped_start {
                    top_h = (top_h - heights[ar]).max(0.0);
                } else if ar >= clamped_end {
                    bot_h = (bot_h - heights[ar]).max(0.0);
                }
            }
        }
        if let Some(ref top) = *self.inner.top_spacer.borrow() {
            top.set_height_request(top_h.round().max(0.0) as i32);
            top.set_visible(top_h >= 0.5);
        }
        if let Some(ref bot) = *self.inner.bottom_spacer.borrow() {
            bot.set_height_request(bot_h.round().max(0.0) as i32);
            bot.set_visible(bot_h >= 0.5);
        }
    }

    fn window_for_row(&self, row: usize, total_rows: usize) -> (usize, usize) {
        if total_rows <= 1 {
            return (1, total_rows);
        }
        if !self.inner.virtualized.get() {
            return (1, total_rows);
        }
        let clamped_row = row.clamp(1, total_rows - 1);
        let half = TABLE_VIRTUAL_MAX_MOUNTED_DATA_ROWS / 2;
        let mut start = clamped_row.saturating_sub(half).max(1);
        let end = (start + TABLE_VIRTUAL_MAX_MOUNTED_DATA_ROWS).min(total_rows);
        if end - start < TABLE_VIRTUAL_MAX_MOUNTED_DATA_ROWS && end == total_rows {
            start = end
                .saturating_sub(TABLE_VIRTUAL_MAX_MOUNTED_DATA_ROWS)
                .max(1);
        }
        (start, end)
    }

    fn ensure_row_mounted(&self, row: usize) {
        let total = self.inner.total_rows.get();
        if !self.inner.virtualized.get() || row == 0 || row >= total {
            return;
        }
        let (ws, we) = self.inner.window_range.get();
        if row < ws || row >= we {
            let (ns, ne) = self.window_for_row(row, total);
            self.remount_body_window(ns, ne);
        }
        self.scroll_row_into_outer_view(row);
        // scroll_row_into_outer_view 同步触发外层 value-changed 时 active_editor 可能尚为空，
        // 兜底确保目标行仍落在当前挂载窗口内。
        let (ws2, we2) = self.inner.window_range.get();
        if row < ws2 || row >= we2 {
            let (ns, ne) = self.window_for_row(row, total);
            self.remount_body_window(ns, ne);
        }
    }

    fn scroll_row_into_outer_view(&self, row: usize) {
        if !self.inner.virtualized.get() || row == 0 {
            return;
        }
        let mut ancestor = self.inner.scroll.parent();
        let mut outer_scroll = None;
        while let Some(w) = ancestor {
            if let Ok(sw) = w.clone().downcast::<gtk4::ScrolledWindow>() {
                outer_scroll = Some(sw);
                break;
            }
            ancestor = w.parent();
        }
        let Some(outer) = outer_scroll else { return };
        let Some(child) = outer.child() else { return };
        let adj = outer.vadjustment();
        let card_top = if child.is::<gtk4::TextView>() {
            let Some(pt) = self
                .inner
                .scroll
                .compute_point(&child, &graphene::Point::new(0.0, 0.0))
            else {
                return;
            };
            (adj.value() + f64::from(pt.y())).max(0.0)
        } else {
            let doc_root = match child.downcast::<gtk4::Viewport>() {
                Ok(vp) => vp.child().unwrap_or_else(|| vp.upcast()),
                Err(other) => other,
            };
            let Some(pt) = self
                .inner
                .scroll
                .compute_point(&doc_root, &graphene::Point::new(0.0, 0.0))
            else {
                return;
            };
            f64::from(pt.y()).max(0.0)
        };
        self.record_allocated_row_heights();
        let (header_h, row_offset, row_h) = {
            let row_heights = self.inner.row_heights.borrow();
            let header_h = row_heights
                .first()
                .copied()
                .unwrap_or(TABLE_VIRTUAL_EST_ROW_HEIGHT);
            let row_offset: f64 = row_heights[1..row.min(row_heights.len())].iter().sum();
            let row_h = row_heights
                .get(row)
                .copied()
                .unwrap_or(TABLE_VIRTUAL_EST_ROW_HEIGHT);
            (header_h, row_offset, row_h)
        };
        let row_top = card_top + header_h + row_offset;
        let row_bot = row_top + row_h;
        let page = adj.page_size().max(240.0);
        let cur = adj.value();
        let target = if row_top < cur + header_h {
            (row_top - header_h).max(adj.lower())
        } else if row_bot > cur + page {
            (row_bot - page + row_h)
                .min((row_top - header_h).max(adj.lower()))
                .max(adj.lower())
        } else {
            return;
        };
        let max_val = (adj.upper() - adj.page_size()).max(adj.lower());
        adj.set_value(target.clamp(adj.lower(), max_val));
    }

    fn remount_body_window(&self, start: usize, end: usize) {
        let total_rows = self.inner.total_rows.get();
        let end = end.min(total_rows);
        let start = start.min(end);
        let active_row = self
            .inner
            .active_editor
            .borrow()
            .as_ref()
            .map(|e| e.row)
            .filter(|&ar| ar > 0 && ar < total_rows);

        let frames_to_remove: Vec<gtk4::Box> = {
            let mut cells = self.inner.cells.borrow_mut();
            let mut remove = Vec::new();
            for (r, slot) in cells.iter_mut().enumerate().skip(1) {
                if active_row == Some(r) {
                    continue;
                }
                if let Some(entries) = slot.take() {
                    for entry in entries {
                        remove.push(entry.frame);
                    }
                }
            }
            remove
        };
        for frame in frames_to_remove {
            self.inner.grid.remove(&frame);
        }

        let col_widths = self.inner.col_widths.borrow().clone();
        let alignments = self.inner.alignments.borrow().clone();
        let frame_widths = self.effective_frame_widths(&col_widths);
        let cols = col_widths.len();
        let virtualized = self.inner.virtualized.get();

        // 若存在活动数据行编辑器，严禁拆毁或 unparent 其 TextView；
        // 仅通过 GridLayoutChild::set_row 原位重排其 grid_row，保证零失焦、零碰撞。
        let kept_active_row = active_row.filter(|&ar| {
            self.inner
                .cells
                .borrow()
                .get(ar)
                .is_some_and(Option::is_some)
        });
        if let Some(ar) = kept_active_row {
            let target_row = if virtualized {
                if ar < start {
                    2
                } else if ar < end {
                    (2 + (ar - start)) as i32
                } else {
                    (2 + (end - start)) as i32
                }
            } else {
                ar as i32
            };
            if let Some(layout) = self
                .inner
                .grid
                .layout_manager()
                .and_downcast::<gtk4::GridLayout>()
            {
                let frames: Vec<gtk4::Box> = self
                    .inner
                    .cells
                    .borrow()
                    .get(ar)
                    .and_then(|s| s.as_ref())
                    .map(|entries| entries.iter().map(|e| e.frame.clone()).collect())
                    .unwrap_or_default();
                for frame in frames {
                    if let Ok(layout_child) = layout
                        .layout_child(&frame)
                        .downcast::<gtk4::GridLayoutChild>()
                    {
                        layout_child.set_row(target_row);
                    }
                }
            }
        }

        let (on_link, on_uri) = self
            .inner
            .callbacks
            .borrow()
            .as_ref()
            .map(|c| (c.on_open_link.clone(), c.on_open_uri.clone()))
            .unwrap_or((None, None));
        let optimistic = self.inner.optimistic_model.borrow().clone();
        let media = self.inner.last_media.borrow().clone();
        let mut shared_cache = None;
        let shift_for_parked_top = usize::from(kept_active_row.is_some_and(|ar| ar < start));

        for r in start..end {
            if kept_active_row == Some(r) {
                continue;
            }
            let grid_row = if virtualized {
                (2 + shift_for_parked_top + (r - start)) as i32
            } else {
                r as i32
            };
            let mut row_entries = Vec::with_capacity(cols);
            for (c, &col_w) in col_widths.iter().enumerate() {
                let frame_w = frame_widths
                    .get(c)
                    .copied()
                    .unwrap_or((col_w + 20.0).round() as i32);
                let align = alignments.get(c).copied().unwrap_or(TableAlign::Left);
                let frame = build_cell_frame(r, total_rows, false, frame_w);
                let has_links = if let Some(ref model) = optimistic {
                    let text = model.cell(r, c);
                    let content = build_optimistic_plain_cell(text, align, false);
                    frame.append(&content);
                    text.contains("[[") || text.contains("](")
                } else {
                    let cell_idx = r * cols.max(1) + c;
                    let fallback = LocalTableCell {
                        source: String::new(),
                        text: String::new(),
                        runs: Vec::new(),
                        math: Vec::new(),
                    };
                    let cell = media.block.cells.get(cell_idx).unwrap_or(&fallback);
                    let math_list = media
                        .cell_math
                        .get(cell_idx)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let content = build_table_cell_content_widget(
                        cell,
                        math_list,
                        col_w,
                        align.to_u8(),
                        false,
                        false,
                        true,
                        on_link.clone(),
                        on_uri.clone(),
                        &mut shared_cache,
                    );
                    frame.append(&content);
                    cell_has_links(cell)
                };
                self.attach_cell_gestures(&frame, r, c);
                self.inner.grid.attach(&frame, c as i32, grid_row, 1, 1);
                row_entries.push(CellSlotEntry {
                    frame,
                    col_w,
                    has_links,
                });
            }
            if let Some(slot) = self.inner.cells.borrow_mut().get_mut(r) {
                *slot = Some(row_entries);
            }
        }
        self.inner.window_range.set((start, end));
        self.sync_spacers(start, end);
    }

    fn install_scroll_listener(&self) {
        if !self.inner.virtualized.get() {
            return;
        }
        let bound_adj: Rc<RefCell<Option<(gtk4::Adjustment, glib::SignalHandlerId)>>> =
            Rc::new(RefCell::new(None));
        let bound_map = Rc::clone(&bound_adj);
        let weak_inner = Rc::downgrade(&self.inner);
        self.inner.scroll.connect_map(move |sc| {
            let mut ancestor = sc.parent();
            let mut outer_scroll = None;
            while let Some(w) = ancestor {
                if let Ok(sw) = w.clone().downcast::<gtk4::ScrolledWindow>() {
                    outer_scroll = Some(sw);
                    break;
                }
                ancestor = w.parent();
            }
            let Some(outer) = outer_scroll else { return };
            let adj = outer.vadjustment();
            let sc_weak = sc.downgrade();
            let outer_weak = outer.downgrade();
            let inner_weak = weak_inner.clone();
            let hid = adj.connect_value_changed(move |a| {
                let (Some(sc), Some(outer), Some(inner)) = (
                    sc_weak.upgrade(),
                    outer_weak.upgrade(),
                    inner_weak.upgrade(),
                ) else {
                    return;
                };
                if let Some(child) = outer.child()
                    && let Some(pt) = sc.compute_point(&child, &graphene::Point::new(0.0, 0.0))
                {
                    let local_top = if child.is::<gtk4::TextView>() {
                        (-f64::from(pt.y())).max(0.0)
                    } else {
                        let doc_root = match child.downcast::<gtk4::Viewport>() {
                            Ok(vp) => vp.child().unwrap_or_else(|| vp.upcast()),
                            Err(other) => other,
                        };
                        sc.compute_point(&doc_root, &graphene::Point::new(0.0, 0.0))
                            .map_or(0.0, |p| (a.value() - f64::from(p.y())).max(0.0))
                    };
                    let card = EditableTableCard { inner };
                    card.update_viewport_window(local_top, a.page_size().max(240.0));
                }
            });
            *bound_map.borrow_mut() = Some((adj, hid));
        });
        self.inner.scroll.connect_unmap(move |_| {
            if let Some((adj, hid)) = bound_adj.borrow_mut().take() {
                adj.disconnect(hid);
            }
        });
    }

    #[cfg(test)]
    pub fn grid_widget(&self) -> &gtk4::Grid {
        &self.inner.grid
    }

    pub fn active_selection_char_offsets(&self) -> Option<(usize, usize, usize, usize)> {
        let active = self.inner.active_editor.borrow();
        let ed = active.as_ref()?;
        let ins = ed
            .buffer
            .iter_at_mark(&ed.buffer.get_insert())
            .offset()
            .max(0) as usize;
        let bound = ed
            .buffer
            .iter_at_mark(&ed.buffer.selection_bound())
            .offset()
            .max(0) as usize;
        Some((ed.row, ed.col, ins, bound))
    }

    pub fn contains_widget(&self, widget: &gtk4::Widget) -> bool {
        widget == &self.inner.root || widget.is_ancestor(&self.inner.root)
    }

    pub fn active_coords(&self) -> Option<(usize, usize)> {
        self.inner
            .active_editor
            .borrow()
            .as_ref()
            .map(|e| (e.row, e.col))
    }

    pub fn active_text_view(&self) -> Option<gtk4::TextView> {
        self.inner
            .active_editor
            .borrow()
            .as_ref()
            .map(|e| e.text_view.clone())
    }

    pub fn cell_frame(&self, row: usize, col: usize) -> Option<gtk4::Box> {
        self.inner
            .cells
            .borrow()
            .get(row)
            .and_then(|r| r.as_ref())
            .and_then(|r| r.get(col))
            .map(|e| e.frame.clone())
    }

    pub fn current_draft(&self) -> Option<(usize, usize, String)> {
        let active = self.inner.active_editor.borrow();
        let ed = active.as_ref()?;
        let text = ed
            .buffer
            .text(&ed.buffer.start_iter(), &ed.buffer.end_iter(), true)
            .to_string();
        Some((ed.row, ed.col, text))
    }

    pub fn active_cell_text_and_selection(&self) -> Option<(usize, usize, String, usize, usize)> {
        let active = self.inner.active_editor.borrow();
        let ed = active.as_ref()?;
        let text = ed
            .buffer
            .text(&ed.buffer.start_iter(), &ed.buffer.end_iter(), true)
            .to_string();
        let ins = ed
            .buffer
            .iter_at_mark(&ed.buffer.get_insert())
            .offset()
            .max(0) as usize;
        let bound = ed
            .buffer
            .iter_at_mark(&ed.buffer.selection_bound())
            .offset()
            .max(0) as usize;
        Some((ed.row, ed.col, text, ins.min(bound), ins.max(bound)))
    }

    /// 在当前活动表格单元格原位应用行内 Markdown 格式补丁（严格单步原生 Undo，不退格、不失焦）。
    pub fn apply_inline_format_to_active_cell(
        &self,
        action: hortus_ffi::MarkdownFormatAction,
    ) -> bool {
        let (tv, buffer, preedit_active) = {
            let active = self.inner.active_editor.borrow();
            let Some(ed) = active.as_ref() else {
                return false;
            };
            (
                ed.text_view.clone(),
                ed.buffer.clone(),
                ed.preedit_active.get(),
            )
        };
        if preedit_active || !tv.is_editable() {
            return false;
        }
        let changed = apply_format_to_buffer(&buffer, action, None);
        tv.grab_focus();
        changed
    }

    pub fn is_preedit_active(&self) -> bool {
        self.inner
            .active_editor
            .borrow()
            .as_ref()
            .is_some_and(|e| e.preedit_active.get())
    }

    #[cfg(test)]
    pub fn set_preedit_active_for_test(&self, active: bool) {
        let info = {
            let active_ed = self.inner.active_editor.borrow();
            active_ed.as_ref().map(|ed| {
                let was_active = ed.preedit_active.replace(active);
                (ed.row, ed.col, was_active)
            })
        };
        if let Some((row, col, was_active)) = info {
            if let Some(cb) = self
                .inner
                .callbacks
                .borrow()
                .as_ref()
                .and_then(|c| c.on_cell_preedit_changed.clone())
            {
                cb(self.inner.block_id, row, col, active);
            }
            if was_active
                && !active
                && let Some(cb) = self
                    .inner
                    .callbacks
                    .borrow()
                    .as_ref()
                    .map(|c| c.on_cell_preedit_ended.clone())
            {
                cb(self.inner.block_id, row, col);
            }
        }
    }

    pub fn row_col_counts(&self) -> (usize, usize) {
        (self.inner.total_rows.get(), self.inner.total_cols.get())
    }

    /// 激活指定单元格的原位 GTK4 格内编辑器（以该格原始 Markdown `source_text` 初始化）。
    pub fn activate_cell(
        &self,
        row: usize,
        col: usize,
        source_text: &str,
        align: TableAlign,
    ) -> bool {
        // 先收起先前活动格（如仍在同一张表内切格，调用方应先提交并传回更新文案）
        self.deactivate_cell(None);
        // 大表离屏目标行自动滑窗物化（供 Tab / 方向键与自动化定位无缝编辑）
        self.ensure_row_mounted(row);

        let (frame, col_w) = {
            let cells = self.inner.cells.borrow();
            let Some(entry) = cells
                .get(row)
                .and_then(|r| r.as_ref())
                .and_then(|r| r.get(col))
            else {
                return false;
            };
            (entry.frame.clone(), entry.col_w)
        };

        let is_header = row == 0;
        let buffer = gtk4::TextBuffer::new(None::<&gtk4::TextTagTable>);
        buffer.set_enable_undo(false);
        buffer.set_text(source_text);
        buffer.set_enable_undo(true);
        let end = buffer.end_iter();
        buffer.place_cursor(&end);

        let tv = gtk4::TextView::builder()
            .buffer(&buffer)
            .editable(true)
            .cursor_visible(true)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .justification(align_to_justification(align))
            .left_margin(10)
            .right_margin(10)
            .top_margin(8)
            .bottom_margin(8)
            .pixels_above_lines(0)
            .pixels_below_lines(0)
            .pixels_inside_wrap(0)
            .hexpand(true)
            .vexpand(false)
            .build();
        tv.add_css_class("hortus-table-cell-text");
        tv.add_css_class("hortus-table-cell-editor");
        if is_header {
            tv.add_css_class("hortus-table-header");
        }
        // 不在 GtkTextView 自身设置 width_request，避免 GTK4 在 allocated_w > width_request 时报 min_height 倒挂告警；
        // 列宽下限由外层 cell frame 统一承担。
        tv.set_size_request(-1, CELL_MIN_HEIGHT_PX);
        let _ = col_w;

        let preedit_active = Rc::new(Cell::new(false));
        {
            let pre_unmap = Rc::clone(&preedit_active);
            tv.connect_unmap(move |_| {
                pre_unmap.set(false);
            });
        }
        {
            let pre_flag = Rc::clone(&preedit_active);
            let weak_inner = Rc::downgrade(&self.inner);
            tv.connect_preedit_changed(move |_, preedit| {
                let is_active = !preedit.is_empty();
                let was_active = pre_flag.replace(is_active);
                let Some(inner) = weak_inner.upgrade() else {
                    return;
                };
                let matches_active = inner
                    .active_editor
                    .borrow()
                    .as_ref()
                    .is_some_and(|ed| ed.row == row && ed.col == col);
                if !matches_active {
                    return;
                }
                if was_active != is_active
                    && let Some(cb) = inner
                        .callbacks
                        .borrow()
                        .as_ref()
                        .and_then(|c| c.on_cell_preedit_changed.clone())
                {
                    cb(inner.block_id, row, col, is_active);
                }
                if was_active
                    && !is_active
                    && let Some(cb) = inner
                        .callbacks
                        .borrow()
                        .as_ref()
                        .map(|c| c.on_cell_preedit_ended.clone())
                {
                    cb(inner.block_id, row, col);
                }
            });
        }

        // 格内选区/光标变化监听：驱动底部工具栏上下文同步
        {
            let weak_inner = Rc::downgrade(&self.inner);
            buffer.connect_mark_set(move |_, _, mark| {
                if !matches!(mark.name().as_deref(), Some("insert" | "selection_bound")) {
                    return;
                }
                let Some(inner) = weak_inner.upgrade() else {
                    return;
                };
                let matches_active = inner
                    .active_editor
                    .borrow()
                    .as_ref()
                    .is_some_and(|ed| ed.row == row && ed.col == col);
                if !matches_active {
                    return;
                }
                if let Some(cb) = inner
                    .callbacks
                    .borrow()
                    .as_ref()
                    .and_then(|c| c.on_cell_selection_changed.clone())
                {
                    cb(inner.block_id, row, col);
                }
            });
        }
        {
            let weak_inner = Rc::downgrade(&self.inner);
            buffer.connect_cursor_position_notify(move |_| {
                let Some(inner) = weak_inner.upgrade() else {
                    return;
                };
                let matches_active = inner
                    .active_editor
                    .borrow()
                    .as_ref()
                    .is_some_and(|ed| ed.row == row && ed.col == col);
                if !matches_active {
                    return;
                }
                if let Some(cb) = inner
                    .callbacks
                    .borrow()
                    .as_ref()
                    .and_then(|c| c.on_cell_selection_changed.clone())
                {
                    cb(inner.block_id, row, col);
                }
            });
        }

        // 格内键入监听：用于调度空闲自动写回外层缓冲（不关浮层、不抢焦点）
        {
            let weak_inner = Rc::downgrade(&self.inner);
            buffer.connect_changed(move |_| {
                let Some(inner) = weak_inner.upgrade() else {
                    return;
                };
                let matches_active = inner
                    .active_editor
                    .borrow()
                    .as_ref()
                    .is_some_and(|ed| ed.row == row && ed.col == col);
                if !matches_active {
                    return;
                }
                let cb = inner
                    .callbacks
                    .borrow()
                    .as_ref()
                    .map(|c| c.on_cell_changed.clone());
                if let Some(cb) = cb {
                    cb(inner.block_id, row, col);
                }
            });
        }

        // Capture 阶段键盘导航（Tab / Shift+Tab / Return / Shift+Return / Up / Down / Esc / Undo）
        {
            let key_ctrl = gtk4::EventControllerKey::new();
            key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak_inner = Rc::downgrade(&self.inner);
            let weak_tv = tv.downgrade();
            let pre_flag = Rc::clone(&preedit_active);
            key_ctrl.connect_key_pressed(move |controller, keyval, _, state| {
                let (Some(inner), Some(tv)) = (weak_inner.upgrade(), weak_tv.upgrade()) else {
                    return glib::Propagation::Proceed;
                };
                if pre_flag.get()
                    && super::code_block_editor::is_undo_or_redo_shortcut(keyval, state)
                {
                    return super::code_block_editor::offer_history_key_to_ime(controller, &tv);
                }
                if pre_flag.get()
                    && matches!(
                        keyval,
                        gdk::Key::Return
                            | gdk::Key::KP_Enter
                            | gdk::Key::Tab
                            | gdk::Key::ISO_Left_Tab
                            | gdk::Key::Escape
                            | gdk::Key::Up
                            | gdk::Key::Down
                    )
                {
                    return glib::Propagation::Proceed;
                }
                let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
                let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
                let alt = state.contains(gdk::ModifierType::ALT_MASK);
                let super_or_meta = state.contains(gdk::ModifierType::SUPER_MASK)
                    || state.contains(gdk::ModifierType::META_MASK);

                // Shift+Return / Alt+Return：格内插入 `<br>`
                if matches!(keyval, gdk::Key::Return | gdk::Key::KP_Enter)
                    && (shift || alt)
                    && !ctrl
                    && !super_or_meta
                {
                    let buf = tv.buffer();
                    buf.begin_user_action();
                    if buf.has_selection() {
                        buf.delete_selection(true, true);
                    }
                    buf.insert_at_cursor("<br>");
                    buf.end_user_action();
                    return glib::Propagation::Stop;
                }

                // Ctrl+B / Ctrl+I（纯 CONTROL 修饰且非 IME 组字）走共享行内格式变换
                if ctrl && !shift && !alt && !super_or_meta && !pre_flag.get() {
                    let fmt_action = if matches!(keyval, gdk::Key::b | gdk::Key::B) {
                        Some(hortus_ffi::MarkdownFormatAction::Bold)
                    } else if matches!(keyval, gdk::Key::i | gdk::Key::I) {
                        Some(hortus_ffi::MarkdownFormatAction::Italic)
                    } else {
                        None
                    };
                    if let Some(action) = fmt_action
                        && let Some(cb) = inner
                            .callbacks
                            .borrow()
                            .as_ref()
                            .and_then(|c| c.on_cell_format_shortcut.clone())
                        && cb(inner.block_id, row, col, action)
                    {
                        return glib::Propagation::Stop;
                    }
                }

                // Ctrl+Z / Ctrl+Shift+Z 在当前格尚无本地未提交改动时透传给外层文档单步撤销/重做
                if ctrl && !alt && !super_or_meta {
                    let is_z = matches!(keyval, gdk::Key::z | gdk::Key::Z);
                    let is_y = matches!(keyval, gdk::Key::y | gdk::Key::Y);
                    if is_z && !shift && !tv.buffer().can_undo() {
                        if let Some(cb) = inner
                            .callbacks
                            .borrow()
                            .as_ref()
                            .map(|c| c.on_cell_key.clone())
                            && cb(inner.block_id, row, col, TableCellKeyAction::UndoExternal)
                        {
                            return glib::Propagation::Stop;
                        }
                        return glib::Propagation::Proceed;
                    }
                    if ((is_z && shift) || (is_y && !shift)) && !tv.buffer().can_redo() {
                        if let Some(cb) = inner
                            .callbacks
                            .borrow()
                            .as_ref()
                            .map(|c| c.on_cell_key.clone())
                            && cb(inner.block_id, row, col, TableCellKeyAction::RedoExternal)
                        {
                            return glib::Propagation::Stop;
                        }
                        return glib::Propagation::Proceed;
                    }
                    return glib::Propagation::Proceed;
                }

                let action = if keyval == gdk::Key::ISO_Left_Tab
                    || (keyval == gdk::Key::Tab && shift && !ctrl && !alt && !super_or_meta)
                {
                    Some(TableCellKeyAction::TabBackward)
                } else if keyval == gdk::Key::Tab && !shift && !ctrl && !alt && !super_or_meta {
                    Some(TableCellKeyAction::TabForward)
                } else if matches!(keyval, gdk::Key::Return | gdk::Key::KP_Enter)
                    && !shift
                    && !ctrl
                    && !alt
                    && !super_or_meta
                {
                    Some(TableCellKeyAction::ReturnNextRow)
                } else if keyval == gdk::Key::Escape && !ctrl && !alt && !super_or_meta {
                    Some(TableCellKeyAction::Escape)
                } else if keyval == gdk::Key::Up && !shift && !ctrl && !alt && !super_or_meta {
                    is_cursor_on_first_display_line(&tv).then_some(TableCellKeyAction::UpEdge)
                } else if keyval == gdk::Key::Down && !shift && !ctrl && !alt && !super_or_meta {
                    is_cursor_on_last_display_line(&tv).then_some(TableCellKeyAction::DownEdge)
                } else {
                    None
                };

                if let Some(act) = action
                    && let Some(cb) = inner
                        .callbacks
                        .borrow()
                        .as_ref()
                        .map(|c| c.on_cell_key.clone())
                    && cb(inner.block_id, row, col, act)
                {
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
            tv.add_controller(key_ctrl);
        }

        // 失焦检测（在下一 idle 核对焦点是否真正移出表格、操作条与右键菜单；同步强制归零 preedit_active）
        {
            let focus_ctrl = gtk4::EventControllerFocus::new();
            let weak_inner = Rc::downgrade(&self.inner);
            let pre_leave = Rc::clone(&preedit_active);
            focus_ctrl.connect_leave(move |_| {
                let had_preedit = pre_leave.replace(false);
                let Some(inner) = weak_inner.upgrade() else {
                    return;
                };
                let matches_active = inner
                    .active_editor
                    .borrow()
                    .as_ref()
                    .is_some_and(|ed| ed.row == row && ed.col == col);
                if !matches_active {
                    return;
                }
                if had_preedit
                    && let Some(cb) = inner
                        .callbacks
                        .borrow()
                        .as_ref()
                        .and_then(|c| c.on_cell_preedit_changed.clone())
                {
                    cb(inner.block_id, row, col, false);
                }
                let cb = inner
                    .callbacks
                    .borrow()
                    .as_ref()
                    .map(|c| c.on_cell_focus_out.clone());
                if let Some(cb) = cb {
                    cb(inner.block_id, row, col);
                }
            });
            tv.add_controller(focus_ctrl);
        }

        clear_box_children(&frame);
        frame.add_css_class("hortus-table-cell-editing");
        frame.append(&tv);

        *self.inner.active_editor.borrow_mut() = Some(ActiveCellEditor {
            row,
            col,
            text_view: tv.clone(),
            buffer,
            preedit_active,
        });

        self.scroll_cell_horizontally_if_clipped(&frame);
        tv.grab_focus();
        true
    }

    /// 退出当前活动单元格的格内编辑并立即以最新内容还原显示控件。
    pub fn deactivate_cell(&self, updated_display_text: Option<&str>) {
        let Some(prev) = self.inner.active_editor.borrow_mut().take() else {
            return;
        };
        let (frame, col_w, align) = {
            let cells = self.inner.cells.borrow();
            let Some(entry) = cells
                .get(prev.row)
                .and_then(|r| r.as_ref())
                .and_then(|r| r.get(prev.col))
            else {
                return;
            };
            let align = self
                .inner
                .alignments
                .borrow()
                .get(prev.col)
                .copied()
                .unwrap_or(TableAlign::Left);
            (entry.frame.clone(), entry.col_w, align)
        };
        frame.remove_css_class("hortus-table-cell-editing");
        clear_box_children(&frame);

        let is_header = prev.row == 0;
        let display_widget = if let Some(text) = updated_display_text {
            build_optimistic_plain_cell(text, align, is_header)
        } else {
            let media = self.inner.last_media.borrow();
            let cols = media.block.columns.len().max(1);
            let idx = prev.row * cols + prev.col;
            if let Some(cell) = media.block.cells.get(idx) {
                let mut cache = None;
                let (on_link, on_uri) = self
                    .inner
                    .callbacks
                    .borrow()
                    .as_ref()
                    .map(|c| (c.on_open_link.clone(), c.on_open_uri.clone()))
                    .unwrap_or((None, None));
                let math_list = media.cell_math.get(idx).map(Vec::as_slice).unwrap_or(&[]);
                build_table_cell_content_widget(
                    cell,
                    math_list,
                    col_w,
                    align.to_u8(),
                    is_header,
                    false,
                    true,
                    on_link,
                    on_uri,
                    &mut cache,
                )
            } else {
                build_optimistic_plain_cell("", align, is_header)
            }
        };
        frame.append(&display_widget);
        let (ws, we) = self.inner.window_range.get();
        if self.inner.virtualized.get() && prev.row > 0 && (prev.row < ws || prev.row >= we) {
            self.remount_body_window(ws, we);
        }
    }

    /// 仅更新某非活动格的乐观显示文案（用于同表切格 0ms 立即反馈，避免旧文本残留到后台刷新）。
    pub fn update_cell_display_optimistic(
        &self,
        row: usize,
        col: usize,
        raw_source: &str,
        align: TableAlign,
    ) {
        if self.active_coords() == Some((row, col)) {
            return;
        }
        let Some(frame) = self
            .inner
            .cells
            .borrow()
            .get(row)
            .and_then(|r| r.as_ref())
            .and_then(|r| r.get(col))
            .map(|e| e.frame.clone())
        else {
            return;
        };
        clear_box_children(&frame);
        let display = build_optimistic_plain_cell(raw_source, align, row == 0);
        frame.append(&display);
    }

    /// 结构化变更（增删行/列或调整列对齐）时基于内存 `TableEditorModel` 0ms 乐观重建网格，
    /// 并立即重新激活目标单元格的格内编辑器，避免等待后台刷新产生延迟或空行高度回弹。
    pub fn apply_optimistic_model(
        &self,
        model: &TableEditorModel,
        next_active: Option<(usize, usize)>,
    ) {
        // 先清空旧活动编辑器引用（不写回旧格）
        let _ = self.inner.active_editor.borrow_mut().take();
        let rows = model.row_count();
        let cols = model.col_count();
        let virtualized = rows > TABLE_VIRTUAL_ROW_THRESHOLD + 1;
        self.inner.virtualized.set(virtualized);
        self.inner.total_rows.set(rows);
        self.inner.total_cols.set(cols);
        *self.inner.optimistic_model.borrow_mut() = Some(model.clone());
        {
            let mut heights = self.inner.row_heights.borrow_mut();
            heights.resize(rows, TABLE_VIRTUAL_EST_ROW_HEIGHT);
        }

        // 保持既有列宽，新增列使用合理默认宽，避免列宽跳动
        let col_widths: Vec<f64> = {
            let mut prev = self.inner.col_widths.borrow_mut();
            let mut next = Vec::with_capacity(cols);
            for c in 0..cols {
                next.push(
                    prev.get(c)
                        .copied()
                        .unwrap_or(DEFAULT_NEW_COL_WIDTH)
                        .max(40.0),
                );
            }
            *prev = next.clone();
            next
        };
        *self.inner.alignments.borrow_mut() = model.alignments.clone();

        clear_grid_children(&self.inner.grid);
        let frame_widths = self.effective_frame_widths(&col_widths);
        let mut new_cells: Vec<Option<Vec<CellSlotEntry>>> = (0..rows).map(|_| None).collect();

        if rows > 0 {
            let mut header_entries = Vec::with_capacity(cols);
            for (c, &col_w) in col_widths.iter().enumerate() {
                let align = model.alignment(c);
                let frame_w = frame_widths
                    .get(c)
                    .copied()
                    .unwrap_or((col_w + 20.0).round() as i32);
                let frame = build_cell_frame(0, rows, true, frame_w);
                let text = model.cell(0, c);
                let content = build_optimistic_plain_cell(text, align, true);
                frame.append(&content);
                self.attach_cell_gestures(&frame, 0, c);
                self.inner.grid.attach(&frame, c as i32, 0, 1, 1);
                header_entries.push(CellSlotEntry {
                    frame,
                    col_w,
                    has_links: text.contains("[[") || text.contains("]("),
                });
            }
            new_cells[0] = Some(header_entries);
        }
        *self.inner.cells.borrow_mut() = new_cells;
        self.ensure_spacers(cols);
        if rows > 1 {
            let (ws, we) = if let Some((ar, _)) = next_active {
                self.window_for_row(ar, rows)
            } else if virtualized {
                (1, (1 + TABLE_VIRTUAL_INITIAL_DATA_ROWS).min(rows))
            } else {
                (1, rows)
            };
            self.remount_body_window(ws, we);
        }

        if let Some((ar, ac)) = next_active
            && ar < rows
            && ac < cols
        {
            self.activate_cell(ar, ac, model.cell(ar, ac), model.alignment(ac));
        }
    }

    /// 后台 `PreparedMedia` 到达时原地同步非活动单元格（富文本加粗、行内代码、RaTeX 行内公式与双链），
    /// 严禁触碰当前活动格的 `TextView`、未提交草稿文本、光标位置或 IME 组合态！
    pub fn sync_prepared_media(&self, media: &PreparedMedia, active_cell: Option<(usize, usize)>) {
        let block = &media.block;
        let media_rows = usize::try_from(block.rows).unwrap_or(0);
        let media_cols = block.columns.len();
        let (cur_rows, cur_cols) = self.row_col_counts();

        // 若后台载荷维度滞后于乐观结构编辑（例如用户连续 Tab 增行后旧 revision 到达），直接忽略以免倒退
        if active_cell.is_some() && (media_rows != cur_rows || media_cols != cur_cols) {
            return;
        }

        *self.inner.last_media.borrow_mut() = media.clone();
        *self.inner.optimistic_model.borrow_mut() = None;
        if active_cell.is_none() {
            self.rebuild_grid_from_media(media);
            return;
        }

        let new_widths: Vec<f64> = block.columns.iter().map(|&w| w.max(40.0)).collect();
        let new_aligns: Vec<TableAlign> = block
            .alignments
            .iter()
            .map(|&a| TableAlign::from_u8(a))
            .collect();
        *self.inner.col_widths.borrow_mut() = new_widths.clone();
        *self.inner.alignments.borrow_mut() = new_aligns.clone();

        let (on_link, on_uri) = self
            .inner
            .callbacks
            .borrow()
            .as_ref()
            .map(|c| (c.on_open_link.clone(), c.on_open_uri.clone()))
            .unwrap_or((None, None));
        let mut shared_cache = None;
        let frame_widths = self.effective_frame_widths(&new_widths);

        let mut cell_updates = Vec::with_capacity(
            self.inner
                .window_range
                .get()
                .1
                .saturating_sub(self.inner.window_range.get().0)
                .saturating_add(1)
                .saturating_mul(media_cols),
        );
        {
            let mut cells = self.inner.cells.borrow_mut();
            for (r, row_opt) in cells.iter_mut().enumerate().take(media_rows) {
                let Some(row_entries) = row_opt.as_mut() else {
                    continue;
                };
                let is_header = r == 0;
                for (c, entry) in row_entries.iter_mut().enumerate().take(media_cols) {
                    let col_w = new_widths.get(c).copied().unwrap_or(entry.col_w);
                    entry.col_w = col_w;
                    let align = new_aligns.get(c).copied().unwrap_or(TableAlign::Left);
                    let cell_idx = r * media_cols + c;
                    let Some(cell) = block.cells.get(cell_idx) else {
                        continue;
                    };
                    entry.has_links = cell_has_links(cell);
                    cell_updates.push((
                        entry.frame.clone(),
                        frame_widths.get(c).copied(),
                        col_w,
                        align,
                        cell_idx,
                        is_header,
                        active_cell == Some((r, c)),
                    ));
                }
            }
        }

        for (frame, fw_opt, col_w, align, cell_idx, is_header, is_active) in cell_updates {
            if let Some(fw) = fw_opt {
                frame.set_size_request(fw, CELL_MIN_HEIGHT_PX);
            }
            if is_active {
                // 活动格绝不重建，仅同步对齐方式，完好保留草稿文本、光标与 IME preedit
                if let Some(ed) = self.inner.active_editor.borrow().as_ref() {
                    ed.text_view
                        .set_justification(align_to_justification(align));
                }
                continue;
            }
            let Some(cell) = block.cells.get(cell_idx) else {
                continue;
            };
            let math_list = media
                .cell_math
                .get(cell_idx)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            clear_box_children(&frame);
            let content = build_table_cell_content_widget(
                cell,
                math_list,
                col_w,
                align.to_u8(),
                is_header,
                false,
                true,
                on_link.clone(),
                on_uri.clone(),
                &mut shared_cache,
            );
            frame.append(&content);
        }
    }

    pub fn teardown(&self) {
        let _ = self.inner.active_editor.borrow_mut().take();
        *self.inner.callbacks.borrow_mut() = None;
        let _cells = std::mem::take(&mut *self.inner.cells.borrow_mut());
        clear_grid_children(&self.inner.grid);
    }

    /// 同步更新编辑态表格内所有富文本单元格的 `code` / `codeblock` 等宽字体家族（无需切换视图）。
    pub fn apply_code_font(&self, family: &str) {
        let cells = self.inner.cells.borrow();
        for row in cells.iter().flatten() {
            for entry in row {
                let mut child = entry.frame.first_child();
                while let Some(widget) = child {
                    if let Some(tv) = widget.downcast_ref::<gtk4::TextView>() {
                        crate::platform::style::apply_tag_table_monospace_family(
                            &tv.buffer().tag_table(),
                            family,
                        );
                        tv.queue_draw();
                    }
                    child = widget.next_sibling();
                }
            }
        }
    }

    #[cfg(test)]
    pub fn cell_code_tag_families(&self) -> Vec<Option<String>> {
        let mut out = Vec::new();
        let cells = self.inner.cells.borrow();
        for row in cells.iter().flatten() {
            for entry in row {
                let mut child = entry.frame.first_child();
                while let Some(widget) = child {
                    if let Some(tv) = widget.downcast_ref::<gtk4::TextView>()
                        && let Some(tag) = tv.buffer().tag_table().lookup("code")
                    {
                        out.push(tag.family().map(|s| s.to_string()));
                    }
                    child = widget.next_sibling();
                }
            }
        }
        out
    }

    fn rebuild_grid_from_media(&self, media: &PreparedMedia) {
        let block = &media.block;
        let cols = block.columns.len().max(1);
        let rows = usize::try_from(block.rows).unwrap_or(0);
        let virtualized = rows > TABLE_VIRTUAL_ROW_THRESHOLD + 1;
        self.inner.virtualized.set(virtualized);
        self.inner.total_rows.set(rows);
        self.inner.total_cols.set(cols);
        *self.inner.optimistic_model.borrow_mut() = None;
        {
            let mut heights = self.inner.row_heights.borrow_mut();
            heights.clear();
            heights.resize(rows, TABLE_VIRTUAL_EST_ROW_HEIGHT);
        }

        let col_widths: Vec<f64> = (0..cols)
            .map(|c| block.columns.get(c).copied().unwrap_or(100.0).max(40.0))
            .collect();
        let alignments: Vec<TableAlign> = (0..cols)
            .map(|c| TableAlign::from_u8(block.alignments.get(c).copied().unwrap_or(0)))
            .collect();
        *self.inner.col_widths.borrow_mut() = col_widths.clone();
        *self.inner.alignments.borrow_mut() = alignments.clone();

        let (on_link, on_uri) = self
            .inner
            .callbacks
            .borrow()
            .as_ref()
            .map(|c| (c.on_open_link.clone(), c.on_open_uri.clone()))
            .unwrap_or((None, None));
        let mut shared_cache = None;

        clear_grid_children(&self.inner.grid);
        let frame_widths = self.effective_frame_widths(&col_widths);
        let mut all_cells: Vec<Option<Vec<CellSlotEntry>>> = (0..rows).map(|_| None).collect();

        if rows > 0 {
            let mut header_entries = Vec::with_capacity(cols);
            for c in 0..cols {
                let fallback_cell = LocalTableCell {
                    source: String::new(),
                    text: String::new(),
                    runs: Vec::new(),
                    math: Vec::new(),
                };
                let cell = block.cells.get(c).unwrap_or(&fallback_cell);
                let col_w = col_widths[c];
                let frame_w = frame_widths
                    .get(c)
                    .copied()
                    .unwrap_or((col_w + 20.0).round() as i32);
                let align = alignments[c];
                let math_list = media.cell_math.get(c).map(Vec::as_slice).unwrap_or(&[]);

                let frame = build_cell_frame(0, rows, true, frame_w);
                let content = build_table_cell_content_widget(
                    cell,
                    math_list,
                    col_w,
                    align.to_u8(),
                    true,
                    false,
                    true,
                    on_link.clone(),
                    on_uri.clone(),
                    &mut shared_cache,
                );
                frame.append(&content);
                self.attach_cell_gestures(&frame, 0, c);
                self.inner.grid.attach(&frame, c as i32, 0, 1, 1);
                header_entries.push(CellSlotEntry {
                    frame,
                    col_w,
                    has_links: cell_has_links(cell),
                });
            }
            all_cells[0] = Some(header_entries);
        }
        *self.inner.cells.borrow_mut() = all_cells;
        self.ensure_spacers(cols);
        if rows > 1 {
            let init_end = if virtualized {
                (1 + TABLE_VIRTUAL_INITIAL_DATA_ROWS).min(rows)
            } else {
                rows
            };
            self.remount_body_window(1, init_end);
        }
    }

    fn attach_cell_gestures(&self, frame: &gtk4::Box, row: usize, col: usize) {
        // 左键单击：非活动格直接原位进入格内编辑（按住 Ctrl 点击含链接格则放行给链接打开）
        let left_click = gtk4::GestureClick::new();
        left_click.set_button(1);
        left_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak_inner = Rc::downgrade(&self.inner);
        left_click.connect_pressed(move |gesture, n_press, _, _| {
            if n_press != 1 {
                return;
            }
            let Some(inner) = weak_inner.upgrade() else {
                return;
            };
            // 若该格已处于活动编辑态，不拦截点击，交由格内 TextView 原生移动光标/选字
            if inner
                .active_editor
                .borrow()
                .as_ref()
                .is_some_and(|e| e.row == row && e.col == col)
            {
                return;
            }
            let ctrl_held = gesture
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK);
            if ctrl_held
                && inner
                    .cells
                    .borrow()
                    .get(row)
                    .and_then(|r| r.as_ref())
                    .and_then(|r| r.get(col))
                    .is_some_and(|e| e.has_links)
            {
                return;
            }
            let Some((can_edit, on_click)) = inner
                .callbacks
                .borrow()
                .as_ref()
                .map(|c| (c.can_edit.clone(), c.on_cell_clicked.clone()))
            else {
                return;
            };
            if !can_edit() {
                return;
            }
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            on_click(inner.block_id, row, col);
        });
        frame.add_controller(left_click);

        // 右键菜单：编辑态可写下定位该格并弹出原生 Popover 菜单
        let right_click = gtk4::GestureClick::new();
        right_click.set_button(3);
        right_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak_inner = Rc::downgrade(&self.inner);
        let weak_frame = frame.downgrade();
        right_click.connect_pressed(move |gesture, _, x, y| {
            let (Some(inner), Some(frame)) = (weak_inner.upgrade(), weak_frame.upgrade()) else {
                return;
            };
            let Some((can_edit, on_right)) = inner
                .callbacks
                .borrow()
                .as_ref()
                .map(|c| (c.can_edit.clone(), c.on_cell_right_clicked.clone()))
            else {
                return;
            };
            if !can_edit() {
                return;
            }
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            on_right(inner.block_id, row, col, frame.upcast(), x, y);
        });
        frame.add_controller(right_click);
    }

    fn scroll_cell_horizontally_if_clipped(&self, frame: &gtk4::Box) {
        let hadj = self.inner.scroll.hadjustment();
        let page = hadj.page_size();
        let upper = hadj.upper();
        if upper <= page + 1.0 || page <= 1.0 {
            return;
        }
        let Some(bounds) = frame.compute_bounds(&self.inner.grid) else {
            return;
        };
        let cell_left = f64::from(bounds.x());
        let cell_right = f64::from(bounds.x() + bounds.width());
        let vis_left = hadj.value();
        let vis_right = vis_left + page;
        let max_val = (upper - page).max(0.0);
        if cell_left < vis_left {
            hadj.set_value((cell_left - 8.0).clamp(0.0, max_val));
        } else if cell_right > vis_right {
            hadj.set_value((cell_right - page + 8.0).clamp(0.0, max_val));
        }
    }
}

fn align_to_justification(align: TableAlign) -> gtk4::Justification {
    match align {
        TableAlign::Left => gtk4::Justification::Left,
        TableAlign::Center => gtk4::Justification::Center,
        TableAlign::Right => gtk4::Justification::Right,
    }
}

fn build_cell_frame(row: usize, total_rows: usize, is_header: bool, frame_w: i32) -> gtk4::Box {
    let frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    frame.add_css_class(if is_header {
        "hortus-table-header-cell"
    } else {
        "hortus-table-body-cell"
    });
    if row > 0 && row.is_multiple_of(2) {
        frame.add_css_class("hortus-table-row-even");
    }
    if total_rows > 0 && row == total_rows - 1 {
        frame.add_css_class("hortus-table-last-row");
    }
    frame.set_hexpand(true);
    frame.set_size_request(frame_w.max(60), CELL_MIN_HEIGHT_PX);
    frame
}

fn build_optimistic_plain_cell(text: &str, align: TableAlign, is_header: bool) -> gtk4::Widget {
    let display = text.replace("<br>", "\n").replace("\\|", "|");
    let lbl = gtk4::Label::new(Some(&display));
    lbl.set_wrap(true);
    lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    lbl.set_selectable(false);
    lbl.set_hexpand(true);
    lbl.set_xalign(match align {
        TableAlign::Center => 0.5,
        TableAlign::Right => 1.0,
        TableAlign::Left => 0.0,
    });
    lbl.set_justify(align_to_justification(align));
    lbl.set_margin_start(10);
    lbl.set_margin_end(10);
    lbl.set_margin_top(8);
    lbl.set_margin_bottom(8);
    lbl.add_css_class("hortus-table-cell-text");
    if is_header {
        lbl.add_css_class("hortus-table-header");
    }
    lbl.upcast()
}

fn clear_box_children(container: &gtk4::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn clear_grid_children(grid: &gtk4::Grid) {
    while let Some(child) = grid.first_child() {
        grid.remove(&child);
    }
}

fn is_cursor_on_first_display_line(tv: &gtk4::TextView) -> bool {
    let buf = tv.buffer();
    let iter = buf.iter_at_mark(&buf.get_insert());
    if tv.width() <= 0 || !tv.is_mapped() {
        return iter.line() == 0;
    }
    let mut probe = iter;
    let moved = tv.backward_display_line(&mut probe);
    !moved || probe.offset() == iter.offset()
}

fn is_cursor_on_last_display_line(tv: &gtk4::TextView) -> bool {
    let buf = tv.buffer();
    let iter = buf.iter_at_mark(&buf.get_insert());
    if tv.width() <= 0 || !tv.is_mapped() {
        return iter.line() >= buf.line_count().saturating_sub(1);
    }
    let mut probe = iter;
    let moved = tv.forward_display_line(&mut probe);
    !moved || probe.offset() == iter.offset()
}

/// 纯浮层紧凑表格悬浮操作条（叠放于外层 `edit_overlay`，绝不改变 `LiveBlockSlot` 高度与 `live_block_pad_*`）。
#[derive(Clone)]
pub struct TableFloatingActionBar {
    root: gtk4::Box,
    groups: gtk4::FlowBox,
    btn_row_above: gtk4::Button,
    btn_row_below: gtk4::Button,
    btn_row_delete: gtk4::Button,
    btn_col_left: gtk4::Button,
    btn_col_right: gtk4::Button,
    btn_col_delete: gtk4::Button,
    btn_align_left: gtk4::ToggleButton,
    btn_align_center: gtk4::ToggleButton,
    btn_align_right: gtk4::ToggleButton,
    #[cfg_attr(not(test), allow(dead_code))]
    btn_edit_source: gtk4::Button,
    suppress_align_signal: Rc<Cell<bool>>,
}

impl TableFloatingActionBar {
    pub fn new(on_action: Rc<dyn Fn(TableAction)>) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        root.add_css_class("hortus-table-action-bar");
        root.set_visible(false);
        root.set_halign(gtk4::Align::Start);
        root.set_valign(gtk4::Align::Start);

        let make_icon_btn = |kind: TableIconKind, tooltip: Key, action: TableAction| {
            let img = create_table_icon_image(kind);
            let btn = gtk4::Button::builder()
                .child(&img)
                .tooltip_text(tr(tooltip))
                .build();
            btn.add_css_class("flat");
            btn.set_focus_on_click(false);
            let cb = Rc::clone(&on_action);
            btn.connect_clicked(move |_| cb(action));
            btn
        };

        let btn_row_above = make_icon_btn(
            TableIconKind::RowAbove,
            Key::TableInsertRowAbove,
            TableAction::InsertRowAbove,
        );
        let btn_row_below = make_icon_btn(
            TableIconKind::RowBelow,
            Key::TableInsertRowBelow,
            TableAction::InsertRowBelow,
        );
        let btn_row_delete = make_icon_btn(
            TableIconKind::RowDelete,
            Key::TableDeleteRow,
            TableAction::DeleteRow,
        );

        let btn_col_left = make_icon_btn(
            TableIconKind::ColLeft,
            Key::TableInsertColLeft,
            TableAction::InsertColLeft,
        );
        let btn_col_right = make_icon_btn(
            TableIconKind::ColRight,
            Key::TableInsertColRight,
            TableAction::InsertColRight,
        );
        let btn_col_delete = make_icon_btn(
            TableIconKind::ColDelete,
            Key::TableDeleteCol,
            TableAction::DeleteCol,
        );

        let suppress_align_signal = Rc::new(Cell::new(false));
        let make_align_toggle = |kind: TableIconKind, tooltip: Key, align: TableAlign| {
            let img = create_table_icon_image(kind);
            let btn = gtk4::ToggleButton::builder()
                .child(&img)
                .tooltip_text(tr(tooltip))
                .build();
            btn.add_css_class("flat");
            btn.set_focus_on_click(false);
            let cb = Rc::clone(&on_action);
            let sup = Rc::clone(&suppress_align_signal);
            btn.connect_toggled(move |b| {
                if sup.get() {
                    return;
                }
                if b.is_active() {
                    cb(TableAction::Align(align));
                } else {
                    // 保持单选：重复点击已选中对齐项时恢复选中态
                    sup.set(true);
                    b.set_active(true);
                    sup.set(false);
                }
            });
            btn
        };

        let btn_align_left = make_align_toggle(
            TableIconKind::AlignLeft,
            Key::TableAlignLeft,
            TableAlign::Left,
        );
        let btn_align_center = make_align_toggle(
            TableIconKind::AlignCenter,
            Key::TableAlignCenter,
            TableAlign::Center,
        );
        let btn_align_right = make_align_toggle(
            TableIconKind::AlignRight,
            Key::TableAlignRight,
            TableAlign::Right,
        );

        let btn_edit_source = gtk4::Button::builder()
            .icon_name("document-edit-symbolic")
            .tooltip_text(tr(Key::LiveBlockEditSourceTooltip))
            .build();
        btn_edit_source.add_css_class("flat");
        btn_edit_source.set_focus_on_click(false);
        {
            let cb = Rc::clone(&on_action);
            btn_edit_source.connect_clicked(move |_| cb(TableAction::EditSource));
        }

        let rows = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        rows.append(&btn_row_above);
        rows.append(&btn_row_below);
        rows.append(&btn_row_delete);
        let columns = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        columns.append(&btn_col_left);
        columns.append(&btn_col_right);
        columns.append(&btn_col_delete);
        let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        actions.append(&btn_align_left);
        actions.append(&btn_align_center);
        actions.append(&btn_align_right);
        actions.append(&gtk4::Separator::new(gtk4::Orientation::Vertical));
        actions.append(&btn_edit_source);
        let groups = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .activate_on_single_click(false)
            .min_children_per_line(1)
            .max_children_per_line(3)
            .column_spacing(4)
            .row_spacing(2)
            .build();
        for group in [rows, columns, actions] {
            groups.append(&group);
        }
        root.append(&groups);

        Self {
            root,
            groups,
            btn_row_above,
            btn_row_below,
            btn_row_delete,
            btn_col_left,
            btn_col_right,
            btn_col_delete,
            btn_align_left,
            btn_align_center,
            btn_align_right,
            btn_edit_source,
            suppress_align_signal,
        }
    }

    pub(crate) fn sync_column_width(&self, width: i32) {
        let compact = width < 420;
        self.groups
            .set_max_children_per_line(if compact { 1 } else { 3 });
        self.root.set_orientation(if compact {
            gtk4::Orientation::Vertical
        } else {
            gtk4::Orientation::Horizontal
        });
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn contains_widget(&self, widget: &gtk4::Widget) -> bool {
        let root_w: &gtk4::Widget = self.root.upcast_ref();
        widget == root_w || widget.is_ancestor(root_w)
    }

    pub fn set_visible(&self, visible: bool) {
        self.root.set_visible(visible);
    }

    pub fn is_visible(&self) -> bool {
        self.root.is_visible()
    }

    pub fn update_state(&self, model: &TableEditorModel, row: usize, col: usize) {
        self.btn_row_above
            .set_sensitive(model.can_insert_row_above(row));
        self.btn_row_below
            .set_sensitive(model.can_insert_row_below(row));
        self.btn_row_delete.set_sensitive(model.can_delete_row(row));
        self.btn_col_left
            .set_sensitive(model.can_insert_col_left(col));
        self.btn_col_right
            .set_sensitive(model.can_insert_col_right(col));
        self.btn_col_delete.set_sensitive(model.can_delete_col(col));

        let align = model.alignment(col);
        self.suppress_align_signal.set(true);
        self.btn_align_left.set_active(align == TableAlign::Left);
        self.btn_align_center
            .set_active(align == TableAlign::Center);
        self.btn_align_right.set_active(align == TableAlign::Right);
        self.suppress_align_signal.set(false);
    }

    #[cfg(test)]
    pub fn button_sensitivities(&self) -> (bool, bool, bool, bool, bool, bool) {
        (
            self.btn_row_above.is_sensitive(),
            self.btn_row_below.is_sensitive(),
            self.btn_row_delete.is_sensitive(),
            self.btn_col_left.is_sensitive(),
            self.btn_col_right.is_sensitive(),
            self.btn_col_delete.is_sensitive(),
        )
    }

    #[cfg(test)]
    pub fn trigger_button(&self, action: TableAction) {
        match action {
            TableAction::InsertRowAbove => self.btn_row_above.emit_clicked(),
            TableAction::InsertRowBelow => self.btn_row_below.emit_clicked(),
            TableAction::DeleteRow => self.btn_row_delete.emit_clicked(),
            TableAction::InsertColLeft => self.btn_col_left.emit_clicked(),
            TableAction::InsertColRight => self.btn_col_right.emit_clicked(),
            TableAction::DeleteCol => self.btn_col_delete.emit_clicked(),
            TableAction::Align(TableAlign::Left) => self.btn_align_left.set_active(true),
            TableAction::Align(TableAlign::Center) => self.btn_align_center.set_active(true),
            TableAction::Align(TableAlign::Right) => self.btn_align_right.set_active(true),
            TableAction::EditSource => self.btn_edit_source.emit_clicked(),
        }
    }
}

/// 计算纯浮层操作条在 `edit_overlay` 内的精准位置：
/// 默认停靠于表格顶部外沿右上角（4px 间距）；若顶部空间不足（靠近视口顶端），平滑翻停至表格底部外沿。
pub fn compute_floating_bar_rect(
    overlay: &gtk4::Overlay,
    table_slot: &impl IsA<gtk4::Widget>,
    bar: &gtk4::Widget,
) -> Option<gdk::Rectangle> {
    if !bar.is_visible() {
        return None;
    }
    let overlay_w = overlay.width();
    let overlay_h = overlay.height();
    if overlay_w <= 0 || overlay_h <= 0 {
        return None;
    }
    let bounds: graphene::Rect = table_slot.compute_bounds(overlay)?;
    let table_top = bounds.y().round() as i32;
    let table_bottom = (bounds.y() + bounds.height()).round() as i32;
    let table_right = (bounds.x() + bounds.width()).round() as i32;

    let (min_w, nat_w, _, _) = bar.measure(gtk4::Orientation::Horizontal, -1);
    let column =
        (overlay_w - 2 * crate::platform::viewport::expected_edit_side_offset(overlay_w)).max(1);
    let bar_w = nat_w.max(min_w).min(column).max(1);
    let (min_h, nat_h, _, _) = bar.measure(gtk4::Orientation::Vertical, bar_w);
    let bar_h = nat_h.max(min_h).max(1);

    let x = (table_right - bar_w).clamp(6, (overlay_w - bar_w - 6).max(6));
    let above_y = table_top - bar_h - 4;
    let y = if above_y >= 6 {
        above_y.min((overlay_h - bar_h - 6).max(6))
    } else {
        let below_y = table_bottom + 4;
        below_y.clamp(6, (overlay_h - bar_h - 6).max(6))
    };

    Some(gdk::Rectangle::new(x, y, bar_w, bar_h))
}

/// 构造单元格右键原生 `gtk4::Popover` 菜单，提供全部行/列/对齐与“编辑源码”动作。
#[allow(clippy::too_many_arguments)]
pub fn show_table_context_menu(
    anchor: &gtk4::Widget,
    x: f64,
    y: f64,
    model: &TableEditorModel,
    row: usize,
    col: usize,
    on_action: Rc<dyn Fn(TableAction)>,
    on_closed: Rc<dyn Fn()>,
) -> gtk4::Popover {
    let popover = gtk4::Popover::new();
    popover.set_autohide(true);
    popover.set_has_arrow(true);
    popover.set_parent(anchor);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(
        x.round() as i32,
        y.round() as i32,
        1,
        1,
    )));

    let list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    list.add_css_class("hortus-table-context-menu");

    let cur_align = model.alignment(col);
    let make_item = |icon: Option<TableIconKind>,
                     icon_name: Option<&str>,
                     label_key: Key,
                     sensitive: bool,
                     checked: bool,
                     action: TableAction,
                     pop: &gtk4::Popover| {
        let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        if let Some(kind) = icon {
            row_box.append(&create_table_icon_image(kind));
        } else if let Some(name) = icon_name {
            let img = gtk4::Image::from_icon_name(name);
            img.set_pixel_size(16);
            row_box.append(&img);
        }
        let lbl = gtk4::Label::new(Some(tr(label_key)));
        lbl.set_xalign(0.0);
        lbl.set_hexpand(true);
        row_box.append(&lbl);
        if checked {
            let ok = gtk4::Image::from_icon_name("emblem-ok-symbolic");
            ok.set_pixel_size(14);
            row_box.append(&ok);
        }
        let btn = gtk4::Button::builder().child(&row_box).build();
        btn.add_css_class("flat");
        btn.set_sensitive(sensitive);
        let cb = Rc::clone(&on_action);
        let weak_pop = pop.downgrade();
        btn.connect_clicked(move |_| {
            if let Some(p) = weak_pop.upgrade() {
                p.popdown();
            }
            cb(action);
        });
        btn
    };

    let sep = || gtk4::Separator::new(gtk4::Orientation::Horizontal);

    list.append(&make_item(
        Some(TableIconKind::RowAbove),
        None,
        Key::TableInsertRowAbove,
        model.can_insert_row_above(row),
        false,
        TableAction::InsertRowAbove,
        &popover,
    ));
    list.append(&make_item(
        Some(TableIconKind::RowBelow),
        None,
        Key::TableInsertRowBelow,
        model.can_insert_row_below(row),
        false,
        TableAction::InsertRowBelow,
        &popover,
    ));
    list.append(&make_item(
        Some(TableIconKind::RowDelete),
        None,
        Key::TableDeleteRow,
        model.can_delete_row(row),
        false,
        TableAction::DeleteRow,
        &popover,
    ));
    list.append(&sep());
    list.append(&make_item(
        Some(TableIconKind::ColLeft),
        None,
        Key::TableInsertColLeft,
        model.can_insert_col_left(col),
        false,
        TableAction::InsertColLeft,
        &popover,
    ));
    list.append(&make_item(
        Some(TableIconKind::ColRight),
        None,
        Key::TableInsertColRight,
        model.can_insert_col_right(col),
        false,
        TableAction::InsertColRight,
        &popover,
    ));
    list.append(&make_item(
        Some(TableIconKind::ColDelete),
        None,
        Key::TableDeleteCol,
        model.can_delete_col(col),
        false,
        TableAction::DeleteCol,
        &popover,
    ));
    list.append(&sep());
    list.append(&make_item(
        Some(TableIconKind::AlignLeft),
        None,
        Key::TableAlignLeft,
        true,
        cur_align == TableAlign::Left,
        TableAction::Align(TableAlign::Left),
        &popover,
    ));
    list.append(&make_item(
        Some(TableIconKind::AlignCenter),
        None,
        Key::TableAlignCenter,
        true,
        cur_align == TableAlign::Center,
        TableAction::Align(TableAlign::Center),
        &popover,
    ));
    list.append(&make_item(
        Some(TableIconKind::AlignRight),
        None,
        Key::TableAlignRight,
        true,
        cur_align == TableAlign::Right,
        TableAction::Align(TableAlign::Right),
        &popover,
    ));
    list.append(&sep());
    list.append(&make_item(
        None,
        Some("document-edit-symbolic"),
        Key::LiveBlockEditSourceTooltip,
        true,
        false,
        TableAction::EditSource,
        &popover,
    ));

    popover.set_child(Some(&list));
    let weak_pop = popover.downgrade();
    popover.connect_closed(move |_| {
        on_closed();
        let weak_unparent = weak_pop.clone();
        glib::idle_add_local_once(move || {
            if let Some(p) = weak_unparent.upgrade()
                && p.parent().is_some()
            {
                p.unparent();
            }
        });
    });
    popover.popup();
    popover
}
