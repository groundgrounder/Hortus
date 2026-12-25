// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑模式第 2 阶段块级原地实时预览（Mermaid / 块级 LaTeX 公式 / 独立行本地图片 / GFM 表格）：
//! - 严格遵循零改 `edit_buffer` 文本、零插 `TextChildAnchor`、零污染原生撤销栈与零 `TextTag` 左右边距（F03）；
//! - 采用 GTK4 原生 `TextView::add_overlay` / `move_overlay` / `remove` + 量化 `live_block_pad_<px>` 垂直占位；
//! - 所有内核解析与渲染准备全部在后台工作线程执行，主线程仅轻量挂载、复用与同步坐标；
//! - 全程仅持弱引用，`teardown()` 彻底卸载全部覆盖控件、清理占位标签与定时器，保证零引用循环。

use crate::editor::code_block_editor::{CodeCardCallbacks, FencedCodeModel, InlineCodeBlockEditor};
use crate::editor::live_preview::{LivePreviewBlockEvent, LivePreviewController};
use crate::editor::table_editor::{
    EditableTableCard, TableCardCallbacks, TableFloatingActionBar, compute_floating_bar_rect,
};
use crate::editor::table_editor_model::TableEditorModel;
use crate::platform::style::ThemeContext;
use crate::reading::surface::make_embed_body_builder;
use crate::render::code_block::{CodeBlockCard, build_editable_code_block_card};
use crate::render::diagram::{DiagramExportKind, DiagramExportMeta};
use crate::render::diagram_card::{DiagramCallbacks, DiagramCard, build_diagram_card};
use crate::render::embed::{EmbedCallbacks, EmbedCard, EmbedRequest, build_embed_card};
use crate::render::math_widgets::build_display_math_widget;
use crate::render::media::{LinkOpenCallback, LinkOpenUriCallback, build_image_widget};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

const PAD_STEP_PX: i32 = 2;
const MAX_PAD_TAG_POOL: usize = 16;
const MAX_BLOCK_PAD_PX: i32 = 16_384;
const WIDTH_BUCKET_PX: i32 = 16;
const MIN_COLUMN_WIDTH_PX: i32 = 160;
const RESIZE_REFRESH_DEBOUNCE_MS: u64 = 180;
const CODE_IDLE_SYNC_DEBOUNCE_MS: u64 = 1200;
const LAZY_BLOCK_THRESHOLD: usize = 24;
const LAZY_BLOCK_OVERSCAN_PX: i32 = 640;

#[cfg(test)]
thread_local! {
    static INLINE_FOCUS_REGRAB_COUNT: Cell<usize> = const { Cell::new(0) };
    static BLOCK_MOVE_OVERLAY_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_inline_focus_regrab_probe_for_test() {
    INLINE_FOCUS_REGRAB_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn inline_focus_regrab_count_for_test() -> usize {
    INLINE_FOCUS_REGRAB_COUNT.with(Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_block_move_overlay_probe_for_test() {
    BLOCK_MOVE_OVERLAY_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn block_move_overlay_count_for_test() -> usize {
    BLOCK_MOVE_OVERLAY_COUNT.with(Cell::get)
}

mod inline_code;
mod inline_table;
mod prepare;
mod slot;

pub use prepare::{
    EditBlockKind, PrepareEditBlocksRequest, PreparedEditBlock, PreparedEditBlockData,
    PreparedEditBlocksPayload, accent_rgba_bits, extract_edit_blocks_from_reading,
    prepare_edit_blocks_bg, quantize_pad_px, quantize_width_bucket,
};
pub use slot::LiveBlockSlot;

type DiagramCollapseCallback = Rc<dyn Fn(u32, Vec<String>, hortus_ffi::SceneData)>;
type DiagramSceneCallback = Rc<dyn Fn(u32, hortus_ffi::SceneData)>;
type PauseCursorReflow = Rc<dyn Fn(bool)>;
type OwnedRangesCallback = Rc<dyn Fn(Vec<(usize, usize)>)>;
type FormatWidgetCheckCb = Rc<dyn Fn(&gtk4::Widget) -> bool>;
type ContentWidthCallback = Box<dyn Fn(i32)>;
type FormatPopoverActiveCb = Rc<dyn Fn() -> bool>;
type FormatContextChangedCb = Rc<dyn Fn(bool)>;
type FormatShortcutCb = Rc<dyn Fn(hortus_ffi::MarkdownFormatAction) -> bool>;

/// 供块级卡片复用宿主导航/导出/折叠持久化的弱引用回调集。
#[derive(Clone, Default)]
pub struct LiveBlockHostCallbacks {
    pub parent_window: Option<glib::WeakRef<gtk4::Window>>,
    pub on_diagram_collapse: Option<DiagramCollapseCallback>,
    pub on_diagram_scene_updated: Option<DiagramSceneCallback>,
    pub on_open_link: Option<LinkOpenCallback>,
    pub on_open_uri: Option<LinkOpenUriCallback>,
    pub on_open_tag: Option<Rc<dyn Fn(String)>>,
    pub on_focus_diagram: Option<Rc<dyn Fn(u32)>>,
    pub on_open_focus_note: Option<Rc<dyn Fn(String, u32)>>,
    pub on_export_diagram: Option<Rc<dyn Fn(DiagramExportKind, DiagramExportMeta)>>,
    pub on_request_width_refresh: Option<Rc<dyn Fn(f64)>>,
}

struct ManagedBlock {
    id: u64,
    kind: EditBlockKind,
    first_line: usize,
    last_line: usize,
    source_start_char: usize,
    source_end_char: usize,
    fingerprint: u64,
    dirty: bool,
    folded: bool,
    mounted: bool,
    applied_pad_px: Option<i32>,
    block_top: i32,
    estimated_height: i32,
    last_pos: Option<(i32, i32)>,
    last_size: (i32, i32),
    pending_payload: Option<PreparedEditBlock>,
    slot: Option<LiveBlockSlot>,
    diagram_card: Option<DiagramCard>,
    code_card: Option<CodeBlockCard>,
    code_editor: Option<InlineCodeBlockEditor>,
    embed_card: Option<EmbedCard>,
    table_card: Option<EditableTableCard>,
}

struct TableSessionData {
    model: TableEditorModel,
    synced_model: TableEditorModel,
    active_row: usize,
    active_col: usize,
    context_menu_open: bool,
    model_dirty: bool,
    outer_sync_stack: Vec<TableEditorModel>,
}

struct CodeSessionData {
    model: FencedCodeModel,
    synced_body: String,
    outer_sync_stack: Vec<String>,
}

enum InlineSessionKind {
    Table(TableSessionData),
    Code(CodeSessionData),
}

struct ActiveInlineSession {
    block_id: u64,
    first_line: usize,
    last_line: usize,
    anchor_mark: gtk4::TextMark,
    source_fingerprint: u64,
    synced_source: String,
    same_kind_ordinal: usize,
    pending_idle_sync: bool,
    last_sync_outer_gen: u64,
    kind: InlineSessionKind,
}

impl ActiveInlineSession {
    fn is_table(&self) -> bool {
        matches!(self.kind, InlineSessionKind::Table(_))
    }

    fn is_code(&self) -> bool {
        matches!(self.kind, InlineSessionKind::Code(_))
    }

    fn table_data(&self) -> Option<&TableSessionData> {
        match &self.kind {
            InlineSessionKind::Table(d) => Some(d),
            InlineSessionKind::Code(_) => None,
        }
    }

    fn table_data_mut(&mut self) -> Option<&mut TableSessionData> {
        match &mut self.kind {
            InlineSessionKind::Table(d) => Some(d),
            InlineSessionKind::Code(_) => None,
        }
    }

    fn code_data(&self) -> Option<&CodeSessionData> {
        match &self.kind {
            InlineSessionKind::Code(d) => Some(d),
            InlineSessionKind::Table(_) => None,
        }
    }

    fn code_data_mut(&mut self) -> Option<&mut CodeSessionData> {
        match &mut self.kind {
            InlineSessionKind::Code(d) => Some(d),
            InlineSessionKind::Table(_) => None,
        }
    }

    fn clear_outer_sync_stack(&mut self) {
        match &mut self.kind {
            InlineSessionKind::Table(d) => d.outer_sync_stack.clear(),
            InlineSessionKind::Code(d) => d.outer_sync_stack.clear(),
        }
    }
}

struct BlocksState {
    enabled: bool,
    preedit_active: bool,
    active_lines: Option<(usize, usize)>,
    find_exposed: Option<(usize, usize)>,
    applied_revision: Option<u64>,
    min_valid_revision: Option<u64>,
    current_revision: Option<u64>,
    deferred_payload: Option<PreparedEditBlocksPayload>,
    deferred_force_refold: bool,
    font_size: f64,
    last_width_bucket: i32,
    last_col_w: i32,
    viewport_w: i32,
    content_w: i32,
    viewport_h: i32,
    next_block_id: u64,
    blocks: Vec<ManagedBlock>,
    free_slots: Vec<LiveBlockSlot>,
    collapsed_line_tag: Option<gtk4::TextTag>,
    pad_tags: HashMap<i32, gtk4::TextTag>,
    host_callbacks: LiveBlockHostCallbacks,
    reposition_source: Option<glib::SourceId>,
    width_refresh_source: Option<glib::SourceId>,
    inline_session: Option<ActiveInlineSession>,
    writing_inline_block_id: Option<u64>,
    table_action_bar: Option<TableFloatingActionBar>,
    active_context_menu: Option<glib::WeakRef<gtk4::Popover>>,
    context_menu_gen: u64,
    inline_focus_out_source: Option<glib::SourceId>,
    inline_idle_sync_source: Option<glib::SourceId>,
    non_self_edit_gen: u64,
}

impl BlocksState {
    fn cancel_inline_timers(&mut self) {
        if let Some(src) = self.inline_focus_out_source.take() {
            src.remove();
        }
        if let Some(src) = self.inline_idle_sync_source.take() {
            src.remove();
        }
    }

    fn take_inline_session_with_cleanup(
        &mut self,
        buffer: Option<&gtk4::TextBuffer>,
    ) -> Option<ActiveInlineSession> {
        self.cancel_inline_timers();
        let sess = self.inline_session.take()?;
        if sess.is_table()
            && let Some(ref bar) = self.table_action_bar
        {
            bar.set_visible(false);
        }
        if let Some(buf) = buffer {
            delete_mark_if_valid(buf, &sess.anchor_mark);
        }
        Some(sess)
    }

    fn table_session_id(&self) -> Option<u64> {
        self.inline_session
            .as_ref()
            .filter(|s| s.is_table())
            .map(|s| s.block_id)
    }

    fn code_session_id(&self) -> Option<u64> {
        self.inline_session
            .as_ref()
            .filter(|s| s.is_code())
            .map(|s| s.block_id)
    }

    fn table_session(&self) -> Option<(&ActiveInlineSession, &TableSessionData)> {
        let sess = self.inline_session.as_ref()?;
        Some((sess, sess.table_data()?))
    }

    fn code_session(&self) -> Option<(&ActiveInlineSession, &CodeSessionData)> {
        let sess = self.inline_session.as_ref()?;
        Some((sess, sess.code_data()?))
    }
}

impl Default for BlocksState {
    fn default() -> Self {
        Self {
            enabled: false,
            preedit_active: false,
            active_lines: None,
            find_exposed: None,
            applied_revision: None,
            min_valid_revision: None,
            current_revision: None,
            deferred_payload: None,
            deferred_force_refold: false,
            font_size: crate::platform::typography::BASE_FONT_SIZE,
            last_width_bucket: 0,
            last_col_w: 0,
            viewport_w: 0,
            content_w: 0,
            viewport_h: 0,
            next_block_id: 0,
            blocks: Vec::new(),
            free_slots: Vec::new(),
            collapsed_line_tag: None,
            pad_tags: HashMap::new(),
            host_callbacks: LiveBlockHostCallbacks::default(),
            reposition_source: None,
            width_refresh_source: None,
            inline_session: None,
            writing_inline_block_id: None,
            table_action_bar: None,
            active_context_menu: None,
            context_menu_gen: 0,
            inline_focus_out_source: None,
            inline_idle_sync_source: None,
            non_self_edit_gen: 0,
        }
    }
}

#[derive(Default)]
struct BlocksHandlers {
    view_handlers: Vec<(glib::WeakRef<gtk4::TextView>, glib::SignalHandlerId)>,
    vadj_handlers: Vec<(glib::WeakRef<gtk4::Adjustment>, glib::SignalHandlerId)>,
    overlay_handlers: Vec<(glib::WeakRef<gtk4::Overlay>, glib::SignalHandlerId)>,
    outside_click: Option<(glib::WeakRef<gtk4::TextView>, gtk4::GestureClick)>,
    arrow_key: Option<(glib::WeakRef<gtk4::TextView>, gtk4::EventControllerKey)>,
}

impl BlocksHandlers {
    fn disconnect_all(&mut self) {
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
        for (weak, id) in self.overlay_handlers.drain(..) {
            if let Some(obj) = weak.upgrade() {
                obj.disconnect(id);
            }
        }
        if let Some((weak_v, ctrl)) = self.outside_click.take()
            && let Some(v) = weak_v.upgrade()
        {
            v.remove_controller(&ctrl);
        }
        if let Some((weak_v, ctrl)) = self.arrow_key.take()
            && let Some(v) = weak_v.upgrade()
        {
            v.remove_controller(&ctrl);
        }
    }
}

struct LivePreviewBlocksInner {
    view: glib::WeakRef<gtk4::TextView>,
    buffer: glib::WeakRef<gtk4::TextBuffer>,
    scrolled: glib::WeakRef<gtk4::ScrolledWindow>,
    host: glib::WeakRef<crate::platform::HortusEditHost>,
    edit_overlay: glib::WeakRef<gtk4::Overlay>,
    live_hidden: glib::WeakRef<gtk4::TextTag>,
    live_masked: glib::WeakRef<gtk4::TextTag>,
    set_owned_ranges_cb: RefCell<Option<OwnedRangesCallback>>,
    queue_overlay_draw_cb: RefCell<Option<Rc<dyn Fn()>>>,
    content_width_cb: RefCell<Option<ContentWidthCallback>>,
    on_diagram_source: RefCell<Option<crate::render::diagram_card::DiagramSourceCallback>>,
    on_repositioned_cb: RefCell<Option<Rc<dyn Fn()>>>,
    is_completion_open_cb: RefCell<Option<Rc<dyn Fn() -> bool>>>,
    format_toolbar_widget_check: RefCell<Option<FormatWidgetCheckCb>>,
    split_focus_guard: RefCell<Option<FormatWidgetCheckCb>>,
    format_toolbar_popover_active: RefCell<Option<FormatPopoverActiveCb>>,
    on_format_context_changed: RefCell<Option<FormatContextChangedCb>>,
    on_format_shortcut: RefCell<Option<FormatShortcutCb>>,
    state: RefCell<BlocksState>,
    handlers: RefCell<BlocksHandlers>,
    repositioning: Cell<bool>,
    pending_preparation: Rc<()>,
    tall_scroll_pending: Cell<bool>,
    last_gtk418_overlay_vis_y: Cell<Option<i32>>,
    viewport_anchor: RefCell<Rc<super::viewport_anchor::EditViewportAnchor>>,
    pause_cursor_reflow: RefCell<Option<PauseCursorReflow>>,
}

impl Drop for LivePreviewBlocksInner {
    fn drop(&mut self) {
        self.handlers.borrow_mut().disconnect_all();
        *self.on_repositioned_cb.borrow_mut() = None;
        *self.is_completion_open_cb.borrow_mut() = None;
        *self.format_toolbar_widget_check.borrow_mut() = None;
        *self.format_toolbar_popover_active.borrow_mut() = None;
        *self.on_format_context_changed.borrow_mut() = None;
        *self.on_format_shortcut.borrow_mut() = None;
        let pop_to_close = self
            .state
            .borrow_mut()
            .active_context_menu
            .take()
            .and_then(|w| w.upgrade());
        if let Some(pop) = pop_to_close {
            close_and_unparent_popover(&pop);
        }
        let buffer = self.buffer.upgrade();
        let mut st = self.state.borrow_mut();
        if let Some(src) = st.reposition_source.take() {
            src.remove();
        }
        if let Some(src) = st.width_refresh_source.take() {
            src.remove();
        }
        let _ = st.take_inline_session_with_cleanup(buffer.as_ref());
        if let Some(bar) = st.table_action_bar.take()
            && let Some(ov) = self.edit_overlay.upgrade()
            && bar.widget().parent().is_some()
        {
            ov.remove_overlay(bar.widget());
        }
        st.deferred_payload = None;
        let (mut blocks, mut free_slots) = {
            st.deferred_force_refold = false;
            st.writing_inline_block_id = None;
            st.collapsed_line_tag = None;
            st.pad_tags.clear();
            st.host_callbacks = LiveBlockHostCallbacks::default();
            (
                std::mem::take(&mut st.blocks),
                std::mem::take(&mut st.free_slots),
            )
        };
        drop(st);
        for blk in &mut blocks {
            if let Some(ref card) = blk.table_card {
                card.teardown();
            }
            if let Some(ref ed) = blk.code_editor {
                ed.teardown();
            }
            if let Some(ref slot) = blk.slot {
                slot.set_on_height_changed(None);
            }
            blk.pending_payload = None;
        }
        if let Some(view) = self.view.upgrade() {
            detach_overlay_container(&view, &mut blocks, &mut free_slots);
        }
    }
}

#[derive(Clone)]
pub struct LivePreviewBlocksController {
    inner: Rc<LivePreviewBlocksInner>,
}

/// 弱引用块控制器句柄，避免在 `on_repositioned` 等回调内形成循环引用。
#[derive(Clone)]
pub struct WeakLivePreviewBlocksController {
    inner: Weak<LivePreviewBlocksInner>,
}

impl WeakLivePreviewBlocksController {
    pub fn upgrade(&self) -> Option<LivePreviewBlocksController> {
        self.inner
            .upgrade()
            .map(|inner| LivePreviewBlocksController { inner })
    }
}

impl Default for LivePreviewBlocksController {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
pub struct WeakBlocksProbe(Weak<LivePreviewBlocksInner>);

#[cfg(test)]
impl WeakBlocksProbe {
    pub fn strong_count(&self) -> usize {
        self.0.strong_count()
    }
}

#[cfg(test)]
#[derive(Clone, Debug)]
pub struct BlockDebugSnapshot {
    pub kind: EditBlockKind,
    pub first_line: usize,
    pub last_line: usize,
    pub folded: bool,
    pub mounted: bool,
    pub dirty: bool,
    pub applied_pad_px: Option<i32>,
    pub pos: Option<(i32, i32)>,
    pub size: (i32, i32),
}

type BuiltManagedBlock = (
    LiveBlockSlot,
    Option<DiagramCard>,
    Option<CodeBlockCard>,
    Option<InlineCodeBlockEditor>,
    Option<EmbedCard>,
    Option<EditableTableCard>,
);

impl LivePreviewBlocksController {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(LivePreviewBlocksInner {
                view: glib::WeakRef::new(),
                buffer: glib::WeakRef::new(),
                scrolled: glib::WeakRef::new(),
                host: glib::WeakRef::new(),
                edit_overlay: glib::WeakRef::new(),
                live_hidden: glib::WeakRef::new(),
                live_masked: glib::WeakRef::new(),
                set_owned_ranges_cb: RefCell::new(None),
                queue_overlay_draw_cb: RefCell::new(None),
                content_width_cb: RefCell::new(None),
                on_diagram_source: RefCell::new(None),
                on_repositioned_cb: RefCell::new(None),
                is_completion_open_cb: RefCell::new(None),
                format_toolbar_widget_check: RefCell::new(None),
                split_focus_guard: RefCell::new(None),
                format_toolbar_popover_active: RefCell::new(None),
                on_format_context_changed: RefCell::new(None),
                on_format_shortcut: RefCell::new(None),
                state: RefCell::new(BlocksState::default()),
                handlers: RefCell::new(BlocksHandlers::default()),
                repositioning: Cell::new(false),
                pending_preparation: Rc::default(),
                tall_scroll_pending: Cell::new(false),
                last_gtk418_overlay_vis_y: Cell::new(None),
                viewport_anchor: RefCell::new(Rc::default()),
                pause_cursor_reflow: RefCell::new(None),
            }),
        }
    }

    pub fn bind(
        &self,
        view: &gtk4::TextView,
        buffer: &gtk4::TextBuffer,
        scrolled: &gtk4::ScrolledWindow,
        live_preview: &LivePreviewController,
    ) {
        self.teardown();

        *self.inner.content_width_cb.borrow_mut() =
            Some(Box::new(live_preview.column_width_callback()));
        self.inner.view.set(Some(view));
        self.inner.buffer.set(Some(buffer));
        self.inner.scrolled.set(Some(scrolled));
        let table = buffer.tag_table();
        self.inner
            .live_hidden
            .set(table.lookup("live_hidden").as_ref());
        self.inner
            .live_masked
            .set(table.lookup("live_masked").as_ref());

        let (enabled, preedit, active, exposed) = live_preview.snapshot_visibility();
        {
            let mut st = self.inner.state.borrow_mut();
            st.enabled = enabled;
            st.preedit_active = preedit;
            st.active_lines = active;
            st.find_exposed = exposed;
        }

        *self.inner.viewport_anchor.borrow_mut() = live_preview.viewport_anchor().clone();
        let preview = live_preview.clone();
        *self.inner.pause_cursor_reflow.borrow_mut() =
            Some(Rc::new(move |pause| preview.pause_cursor_reflow(pause)));

        // L10a -> L10b：仅通过弱引用传递事件，严禁形成循环引用
        {
            let lp_owned = live_preview.clone();
            *self.inner.set_owned_ranges_cb.borrow_mut() = Some(Rc::new(move |ranges| {
                lp_owned.set_owned_block_ranges(ranges);
            }));
            let lp_draw = live_preview.clone();
            *self.inner.queue_overlay_draw_cb.borrow_mut() = Some(Rc::new(move || {
                lp_draw.queue_draw();
            }));

            let weak = Rc::downgrade(&self.inner);
            live_preview.set_block_event_callback(Some(Rc::new(move |event| {
                if let Some(inner) = weak.upgrade() {
                    Self::handle_live_preview_event(&inner, event);
                }
            })));
        }

        let mut handlers = self.inner.handlers.borrow_mut();

        // 点击编辑区正文（活动表格或活动代码块外部）时立即提交并平滑收起原位编辑器
        {
            let click = gtk4::GestureClick::new();
            click.set_button(0);
            click.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak = Rc::downgrade(&self.inner);
            let weak_view = view.downgrade();
            click.connect_pressed(move |gesture, presses, x, y| {
                let (Some(inner), Some(view)) = (weak.upgrade(), weak_view.upgrade()) else {
                    return;
                };
                let picked = view.pick(x, y, gtk4::PickFlags::DEFAULT);
                let (table_id, code_id, slots, occupied) = {
                    let st = inner.state.borrow();
                    if !st.enabled {
                        return;
                    }
                    (
                        st.table_session_id(),
                        st.code_session_id(),
                        st.blocks
                            .iter()
                            .filter_map(|b| {
                                (b.folded).then_some(b.slot.as_ref().map(|slot| {
                                    (b.id, b.kind, b.first_line, b.last_line, slot.clone())
                                }))?
                            })
                            .collect::<Vec<_>>(),
                        st.blocks
                            .iter()
                            .filter(|b| b.folded)
                            .map(|b| (b.first_line, b.last_line))
                            .collect::<Vec<_>>(),
                    )
                };
                let on_slot = slots
                    .iter()
                    .find(|(_, _, _, _, slot)| {
                        picked.as_ref().is_some_and(|w| {
                            w == slot.upcast_ref::<gtk4::Widget>() || w.is_ancestor(slot)
                        })
                    })
                    .map(|(id, ..)| *id);

                let (bx, by) =
                    view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
                let hit = view
                    .iter_at_position(bx, by)
                    .map(|(it, trailing)| {
                        let mut it = it;
                        it.forward_chars(trailing);
                        it
                    })
                    .unwrap_or_else(|| view.line_at_y(by).0);
                let plain_click = presses == 1
                    && gesture.current_button() == 1
                    && !gesture.current_event_state().intersects(
                        gdk::ModifierType::SHIFT_MASK
                            | gdk::ModifierType::CONTROL_MASK
                            | gdk::ModifierType::ALT_MASK
                            | gdk::ModifierType::SUPER_MASK,
                    );
                let hit_line = view.line_at_y(by).0.line() as usize;
                let slot_covers_hit = on_slot.is_some_and(|id| {
                    slots.iter().any(|(slot_id, _, first, last, _)| {
                        *slot_id == id && (*first..=*last).contains(&hit_line)
                    })
                });
                let at_slot_tail = plain_click
                    && !slot_covers_hit
                    && on_slot.is_some_and(|id| Some(id) == table_id || Some(id) == code_id)
                    && picked
                        .as_ref()
                        .is_some_and(|widget| widget.is::<LiveBlockSlot>());
                let target_slot = if at_slot_tail { None } else { on_slot };
                let close_table = table_id.filter(|id| target_slot != Some(*id));
                let close_code = code_id.filter(|id| target_slot != Some(*id));
                let click_target = if target_slot.is_none() && plain_click {
                    let buffer = view.buffer();
                    let neighbor = slots
                        .iter()
                        .find(|(_, kind, first, last, _)| {
                            matches!(kind, EditBlockKind::CodeBlock | EditBlockKind::Table)
                                && (*first..=*last).contains(&hit_line)
                        })
                        .and_then(|(_, _, first, last, _)| {
                            Self::outside_block_iter(&inner, &buffer, false, *first, *last).or_else(
                                || Self::outside_block_iter(&inner, &buffer, true, *first, *last),
                            )
                        });
                    let has_neighbor = neighbor.is_some();
                    let target = neighbor.unwrap_or(hit);
                    let anchor = inner.viewport_anchor.borrow().clone();
                    anchor.preserve(Some(&target), &occupied);
                    if at_slot_tail || has_neighbor {
                        buffer.place_cursor(&target);
                        view.grab_focus();
                        gesture.set_state(gtk4::EventSequenceState::Claimed);
                    }
                    target
                } else {
                    hit
                };
                if close_table.is_some() || close_code.is_some() {
                    let buffer = view.buffer();
                    let point = (target_slot.is_none() && plain_click).then_some(click_target);
                    let mark = point.map(|it| buffer.create_mark(None, &it, false));
                    let weak = Rc::downgrade(&inner);
                    glib::idle_add_local_once(move || {
                        if let Some(inner) = weak.upgrade() {
                            let (table, code) = {
                                let st = inner.state.borrow();
                                (st.table_session_id(), st.code_session_id())
                            };
                            // Restore the intended prose position after the
                            // text view has processed the pointer event.
                            let focus_is_outer =
                                inner.view.upgrade().is_some_and(|view| view.has_focus());
                            if focus_is_outer && let Some(mark) = &mark {
                                buffer.place_cursor(&buffer.iter_at_mark(mark));
                            }
                            if close_table.is_some() && close_table == table {
                                Self::close_table_editor_inner(&inner, true, false);
                            }
                            if close_code.is_some() && close_code == code {
                                Self::close_code_editor_inner(&inner, true, false);
                            }
                        }
                        if let Some(mark) = mark {
                            buffer.delete_mark(&mark);
                        }
                    });
                }
            });
            view.add_controller(click.clone());
            handlers.outside_click = Some((view.downgrade(), click));
        }

        // 外层 edit_view 上下方向键平滑进出可原位编辑的代码块与表格（跳过选区扩展、IME 与补全弹窗）
        {
            let key = gtk4::EventControllerKey::new();
            key.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak = Rc::downgrade(&self.inner);
            let weak_view = view.downgrade();
            key.connect_key_pressed(move |_, keyval, _, state| {
                let (Some(inner), Some(view)) = (weak.upgrade(), weak_view.upgrade()) else {
                    return glib::Propagation::Proceed;
                };
                Self::handle_outer_arrow_key(&inner, &view, keyval, state)
            });
            view.add_controller(key.clone());
            handlers.arrow_key = Some((view.downgrade(), key));
        }

        // 视图映射、边距变化、滚动区变化时重新计算列宽与对齐所有已挂载覆盖控件
        {
            let weak = Rc::downgrade(&self.inner);
            let id = view.connect_map(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::schedule_reposition_inner(&inner);
                }
            });
            handlers.view_handlers.push((view.downgrade(), id));
        }
        {
            let weak = Rc::downgrade(&self.inner);
            let id = view.connect_left_margin_notify(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::on_view_geometry_changed(&inner);
                }
            });
            handlers.view_handlers.push((view.downgrade(), id));
        }
        {
            let weak = Rc::downgrade(&self.inner);
            let id = view.connect_right_margin_notify(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::on_view_geometry_changed(&inner);
                }
            });
            handlers.view_handlers.push((view.downgrade(), id));
        }

        let vadj = scrolled.vadjustment();
        {
            let weak = Rc::downgrade(&self.inner);
            let id = vadj.connect_changed(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::schedule_reposition_inner(&inner);
                    Self::queue_floating_bar_reposition(&inner);
                }
            });
            handlers.vadj_handlers.push((vadj.downgrade(), id));
        }
        {
            let weak = Rc::downgrade(&self.inner);
            let id = vadj.connect_value_changed(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::schedule_tall_scroll(&inner);
                }
            });
            handlers.vadj_handlers.push((vadj.downgrade(), id));
        }
    }

    /// 绑定外层 `edit_overlay`，以纯浮层方式挂载表格紧凑悬浮操作条（0px 文档高度变化）。
    pub fn bind_overlay(&self, overlay: &gtk4::Overlay) {
        // 先清理旧绑定
        if let Some(prev_bar) = self.inner.state.borrow_mut().table_action_bar.take()
            && let Some(prev_ov) = self.inner.edit_overlay.upgrade()
            && prev_bar.widget().parent().is_some()
        {
            prev_ov.remove_overlay(prev_bar.widget());
        }
        {
            let mut handlers = self.inner.handlers.borrow_mut();
            for (weak, id) in handlers.overlay_handlers.drain(..) {
                if let Some(ov) = weak.upgrade() {
                    ov.disconnect(id);
                }
            }
        }

        self.inner.edit_overlay.set(Some(overlay));
        let weak_act = Rc::downgrade(&self.inner);
        let bar = TableFloatingActionBar::new(Rc::new(move |action| {
            if let Some(inner) = weak_act.upgrade() {
                Self::handle_table_action(&inner, action);
            }
        }));
        overlay.add_overlay(bar.widget());
        let bar_widget: gtk4::Widget = bar.widget().clone().upcast();
        let weak_pos = Rc::downgrade(&self.inner);
        let pos_id = overlay.connect_get_child_position(move |ov, widget| {
            if widget != &bar_widget {
                return None;
            }
            let inner = weak_pos.upgrade()?;
            let slot = {
                let st = inner.state.borrow();
                let bid = st.table_session_id()?;
                st.blocks
                    .iter()
                    .find(|b| b.id == bid && b.mounted)
                    .and_then(|b| b.slot.as_ref())
                    .filter(|s| s.is_visible())
                    .cloned()?
            };
            compute_floating_bar_rect(ov, &slot, widget)
        });
        self.inner
            .handlers
            .borrow_mut()
            .overlay_handlers
            .push((overlay.downgrade(), pos_id));
        self.inner.state.borrow_mut().table_action_bar = Some(bar);
    }

    /// 提交并退出当前活动的可视化表格格内编辑（供测试与自动化路径调用）。
    #[cfg(any(test, feature = "automation"))]
    pub fn commit_and_close_table_editor(&self, return_focus_to_edit_view: bool) {
        Self::close_table_editor_inner(&self.inner, true, return_focus_to_edit_view);
    }

    pub fn is_table_editing(&self) -> bool {
        self.inner.state.borrow().table_session_id().is_some()
    }

    /// 提交并退出当前活动的代码块原位编辑（供测试与自动化路径调用）。
    #[cfg(any(test, feature = "automation"))]
    pub fn commit_and_close_code_editor(&self, return_focus_to_edit_view: bool) {
        Self::close_code_editor_inner(&self.inner, true, return_focus_to_edit_view);
    }

    pub fn is_code_editing(&self) -> bool {
        self.inner.state.borrow().code_session_id().is_some()
    }

    /// 注册底部格式工具栏失焦保护回调（容器命中 + 弹出菜单状态），确保点击工具栏或溢出菜单不意外退格/退卡。
    pub fn set_format_toolbar_guards(
        &self,
        contains_widget: Option<FormatWidgetCheckCb>,
        popover_active: Option<FormatPopoverActiveCb>,
    ) {
        *self.inner.format_toolbar_widget_check.borrow_mut() = contains_widget;
        *self.inner.format_toolbar_popover_active.borrow_mut() = popover_active;
    }

    /// 注册内层表格/代码块会话及选区/IME 变更回调，驱动底部格式工具栏实时刷新。
    pub fn set_format_context_changed_callback(&self, cb: Option<FormatContextChangedCb>) {
        *self.inner.on_format_context_changed.borrow_mut() = cb;
    }

    /// 注册活动表格单元格内 `Ctrl+B`/`Ctrl+I` 快捷格式化路由回调。
    pub fn set_format_shortcut_callback(&self, cb: Option<FormatShortcutCb>) {
        *self.inner.on_format_shortcut.borrow_mut() = cb;
    }

    pub fn set_split_focus_guard(&self, guard: FormatWidgetCheckCb) {
        self.inner.split_focus_guard.replace(Some(guard));
    }

    fn focus_in_other_visible_pane(
        inner: &LivePreviewBlocksInner,
        widget: Option<&gtk4::Widget>,
    ) -> bool {
        widget.is_some_and(|widget| {
            inner
                .split_focus_guard
                .borrow()
                .as_ref()
                .is_some_and(|guard| guard(widget))
        })
    }

    fn is_focus_in_format_toolbar(
        inner: &Rc<LivePreviewBlocksInner>,
        focus_widget: Option<&gtk4::Widget>,
    ) -> bool {
        let in_widget = focus_widget.is_some_and(|w| {
            inner
                .format_toolbar_widget_check
                .borrow()
                .as_ref()
                .is_some_and(|cb| cb(w))
        });
        let popover_open = inner
            .format_toolbar_popover_active
            .borrow()
            .as_ref()
            .is_some_and(|cb| cb());
        in_widget || popover_open
    }

    fn notify_format_context_changed(inner: &Rc<LivePreviewBlocksInner>, immediate: bool) {
        let cb = inner.on_format_context_changed.borrow().clone();
        if let Some(cb) = cb {
            cb(immediate);
        }
    }

    /// 读取当前活动可视化表格单元格的坐标、原始文本与字符选区 `(row, col, text, sel_start, sel_end)`。
    pub fn active_table_cell_snapshot(&self) -> Option<(usize, usize, String, usize, usize)> {
        let card = {
            let st = self.inner.state.borrow();
            let bid = st.table_session_id()?;
            st.blocks
                .iter()
                .find(|b| b.id == bid)
                .and_then(|b| b.table_card.clone())?
        };
        card.active_cell_text_and_selection()
    }

    /// 在当前活动表格单元格内原位执行行内格式变换并保持会话与焦点不失。
    pub fn apply_inline_format_to_active_table_cell(
        &self,
        action: hortus_ffi::MarkdownFormatAction,
    ) -> bool {
        Self::apply_inline_format_to_active_table_cell_inner(&self.inner, action)
    }

    /// 若存在活动原位表格单元格或代码块编辑器，立即归还其键盘焦点并返回 `true`。
    pub fn restore_active_inline_focus(&self) -> bool {
        let target_tv = {
            let st = self.inner.state.borrow();
            match st.inline_session.as_ref() {
                Some(sess) if sess.is_table() => st
                    .blocks
                    .iter()
                    .find(|b| b.id == sess.block_id)
                    .and_then(|b| b.table_card.as_ref())
                    .and_then(EditableTableCard::active_text_view),
                Some(sess) if sess.is_code() => st
                    .blocks
                    .iter()
                    .find(|b| b.id == sess.block_id)
                    .and_then(|b| b.code_editor.as_ref())
                    .map(|ed| ed.card().text_view().clone()),
                _ => None,
            }
        };
        if let Some(tv) = target_tv {
            tv.grab_focus();
            true
        } else {
            false
        }
    }

    /// 外层格式补丁将要覆盖 `[start_line, end_line]` 区间前，安全展开被触及的已折叠块并清理遮罩标签。
    pub fn expand_folded_blocks_in_line_range(&self, start_line: usize, end_line: usize) {
        let Some(buffer) = self.inner.buffer.upgrade() else {
            return;
        };
        let hidden = self.inner.live_hidden.upgrade();
        let masked = self.inner.live_masked.upgrade();
        let mut changed = false;
        let mut owned = Vec::new();
        {
            let mut st = self.inner.state.borrow_mut();
            if !st.enabled {
                return;
            }
            let collapsed_tag = st.collapsed_line_tag.clone();
            let pad_tags = st.pad_tags.clone();
            let max_line = buffer.line_count().max(1) as usize - 1;
            for blk in &mut st.blocks {
                if blk.folded && blk.first_line <= end_line && blk.last_line >= start_line {
                    let c_first = blk.first_line.min(max_line);
                    let c_last = blk.last_line.min(max_line);
                    Self::clear_block_tags_on_range_with_tags(
                        &buffer,
                        hidden.as_ref(),
                        masked.as_ref(),
                        collapsed_tag.as_ref(),
                        blk.applied_pad_px.and_then(|px| pad_tags.get(&px)),
                        c_first,
                        c_last,
                    );
                    blk.folded = false;
                    blk.applied_pad_px = None;
                    blk.dirty = true;
                    if blk.mounted
                        && let Some(ref slot) = blk.slot
                    {
                        slot.set_visible(false);
                        blk.last_pos = None;
                    }
                    changed = true;
                }
                if blk.folded {
                    owned.push((blk.first_line, blk.last_line));
                }
            }
        }
        if changed {
            Self::notify_owned_ranges(&self.inner, owned);
            Self::queue_overlay_draw(&self.inner);
            Self::schedule_reposition_inner(&self.inner);
        }
    }

    /// 是否存在任意活动块级原位编辑器（表格或代码块）。
    pub fn is_inline_editing(&self) -> bool {
        self.inner.state.borrow().inline_session.is_some()
    }

    /// 当前已实际构建 GTK 卡片控件的块数量（懒物化核验接口）。
    #[cfg(test)]
    pub fn materialized_block_count(&self) -> usize {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter(|b| b.slot.is_some())
            .count()
    }

    /// 当前已实际构建 GTK 卡片控件的块索引集合（视口懒物化核验接口）。
    #[cfg(test)]
    pub fn materialized_block_indices(&self) -> Vec<usize> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(idx, b)| b.slot.is_some().then_some(idx))
            .collect()
    }

    /// 检查给定源码行是否落在已准备好的可原位编辑围栏代码块内（排除 4 空格缩进与嵌套代码块）。
    pub fn has_editable_code_block_at_line(&self, line_idx: usize) -> bool {
        let st = self.inner.state.borrow();
        st.enabled
            && st.blocks.iter().any(|b| {
                b.kind == EditBlockKind::CodeBlock
                    && (b.code_editor.is_some()
                        || matches!(
                            b.pending_payload.as_ref().map(|p| &p.data),
                            Some(PreparedEditBlockData::CodeBlock { .. })
                        ))
                    && !b.dirty
                    && line_idx >= b.first_line
                    && line_idx <= b.last_line
            })
    }

    /// 检查给定源码行是否落在已准备好的可原位编辑表格卡片内。
    pub fn has_editable_table_at_line(&self, line_idx: usize) -> bool {
        let st = self.inner.state.borrow();
        st.enabled
            && st.blocks.iter().any(|b| {
                b.kind == EditBlockKind::Table
                    && (b.table_card.is_some()
                        || matches!(
                            b.pending_payload.as_ref().map(|p| &p.data),
                            Some(PreparedEditBlockData::Table { .. })
                        ))
                    && !b.dirty
                    && line_idx >= b.first_line
                    && line_idx <= b.last_line
            })
    }

    /// 按源码行号直接激活对应折叠代码块卡片进入原位编辑，并将光标精准落入框内字符位置。
    pub fn activate_code_block_at_line(
        &self,
        line_idx: usize,
        cursor_char_offset: Option<i32>,
        pin_scroll: bool,
    ) -> bool {
        let block_id = {
            let st = self.inner.state.borrow();
            if !st.enabled {
                return false;
            }
            st.blocks
                .iter()
                .find(|b| {
                    b.kind == EditBlockKind::CodeBlock
                        && (b.code_editor.is_some() || b.pending_payload.is_some())
                        && !b.dirty
                        && line_idx >= b.first_line
                        && line_idx <= b.last_line
                })
                .map(|b| b.id)
        };
        let Some(bid) = block_id else {
            return false;
        };
        Self::ensure_block_materialized_inner(&self.inner, bid);
        Self::enter_code_block_with_scroll_pin(&self.inner, bid, cursor_char_offset, pin_scroll);
        let active = self.inner.state.borrow().code_session_id() == Some(bid);
        if !active {
            return false;
        }
        let needs_mount = {
            let st = self.inner.state.borrow();
            st.blocks.iter().find(|b| b.id == bid).is_some_and(|b| {
                !b.folded || !b.mounted || b.slot.as_ref().is_none_or(|s| !s.is_visible())
            })
        };
        if needs_mount {
            Self::reconcile_visibility_inner(&self.inner, false);
            Self::reposition_all_inner(&self.inner);
        }
        if let Some(view) = self
            .active_inline_view()
            .filter(gtk4::prelude::WidgetExt::is_mapped)
        {
            view.grab_focus();
        }
        true
    }

    /// 按源码行号直接激活对应折叠表格卡片的 `(row, col)` 单元格进入格内原位编辑。
    pub fn activate_table_cell_at_line(
        &self,
        line_idx: usize,
        row: usize,
        col: usize,
        pin_scroll: bool,
    ) -> bool {
        let block_id = {
            let st = self.inner.state.borrow();
            if !st.enabled {
                return false;
            }
            st.blocks
                .iter()
                .find(|b| {
                    b.kind == EditBlockKind::Table
                        && (b.table_card.is_some() || b.pending_payload.is_some())
                        && !b.dirty
                        && line_idx >= b.first_line
                        && line_idx <= b.last_line
                })
                .map(|b| b.id)
        };
        let Some(bid) = block_id else {
            return false;
        };
        Self::ensure_block_materialized_inner(&self.inner, bid);
        Self::enter_table_cell_with_scroll_pin(&self.inner, bid, row, col, pin_scroll);
        let active = self.inner.state.borrow().table_session_id() == Some(bid);
        if !active {
            return false;
        }
        let needs_mount = {
            let st = self.inner.state.borrow();
            st.blocks.iter().find(|b| b.id == bid).is_some_and(|b| {
                !b.folded || !b.mounted || b.slot.as_ref().is_none_or(|s| !s.is_visible())
            })
        };
        if needs_mount {
            Self::reconcile_visibility_inner(&self.inner, false);
            Self::reposition_all_inner(&self.inner);
        }
        if let Some(view) = self
            .active_inline_view()
            .filter(gtk4::prelude::WidgetExt::is_mapped)
        {
            view.grab_focus();
        }
        true
    }

    /// 同步执行一次折叠块重排（用于在阅读→编辑切换首帧立刻挂载可见覆盖槽位）。
    pub fn ensure_repositioned_now(&self) {
        Self::reposition_all_inner(&self.inner);
    }

    fn active_inline_view(&self) -> Option<gtk4::TextView> {
        let st = self.inner.state.borrow();
        match st.inline_session.as_ref() {
            Some(sess) if sess.is_code() => st
                .blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.code_editor.as_ref())
                .map(|ed| ed.card().text_view().clone()),
            Some(sess) if sess.is_table() => st
                .blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.table_card.as_ref())
                .and_then(|card| card.active_text_view()),
            _ => None,
        }
    }

    /// 映射后仅在焦点仍停在外层编辑器时补交一次原位焦点。
    pub(crate) fn ensure_active_inline_focus(&self) -> bool {
        let Some(tv) = self.active_inline_view() else {
            return true;
        };
        let outer = self.inner.view.upgrade();
        let host = self.inner.host.upgrade();
        if let Some(focus) = tv.root().and_then(|root| root.focus())
            && Some(&focus) != outer.as_ref().map(|view| view.upcast_ref())
            && !host
                .as_ref()
                .is_some_and(|host| focus.is_ancestor(host.upcast_ref::<gtk4::Widget>()))
        {
            // 用户已把焦点移到编辑宿主以外的控件。
            return true;
        }
        if tv.is_mapped() {
            #[cfg(test)]
            INLINE_FOCUS_REGRAB_COUNT.with(|c| c.set(c.get() + 1));
            tv.grab_focus()
        } else {
            false
        }
    }

    pub(crate) fn active_inline_caret_y(&self, scrolled: &gtk4::ScrolledWindow) -> Option<f64> {
        let view = self
            .active_inline_view()
            .filter(gtk4::prelude::WidgetExt::is_mapped)?;
        let (caret, _) = view.cursor_locations(None);
        let (_, y) =
            view.buffer_to_window_coords(gtk4::TextWindowType::Widget, caret.x(), caret.y());
        view.compute_point(scrolled, &gtk4::graphene::Point::new(0.0, y as f32))
            .map(|point| f64::from(point.y()))
    }

    /// 实测当前活动代码块卡片内目标字符行在编辑滚动文档空间中的精确 Y 坐标。
    pub fn active_code_target_doc_y(
        &self,
        edit_view: &gtk4::TextView,
        edit_scrolled: &gtk4::ScrolledWindow,
        inner_char_offset: Option<usize>,
    ) -> Option<f64> {
        let st = self.inner.state.borrow();
        let (sess, _) = st.code_session()?;
        let blk = st.blocks.iter().find(|b| b.id == sess.block_id)?;
        if blk.mounted
            && let Some(ref slot) = blk.slot
            && slot.is_visible()
        {
            if let Some(ref ed) = blk.code_editor {
                let tv = ed.card().text_view();
                if tv.is_mapped() && tv.height() > 0 {
                    let buf = ed.card().buffer();
                    let off = inner_char_offset
                        .unwrap_or(0)
                        .min(buf.char_count().max(0) as usize) as i32;
                    let iter = buf.iter_at_offset(off);
                    let rect = tv.iter_location(&iter);
                    let (_, wy) = tv.buffer_to_window_coords(
                        gtk4::TextWindowType::Widget,
                        rect.x(),
                        rect.y(),
                    );
                    if let Some(pt) =
                        tv.compute_point(edit_scrolled, &gtk4::graphene::Point::new(0.0, wy as f32))
                    {
                        return Some(edit_scrolled.vadjustment().value() + f64::from(pt.y()));
                    }
                }
            }
            if slot.is_mapped()
                && slot.height() > 0
                && let Some(pt) =
                    slot.compute_point(edit_scrolled, &gtk4::graphene::Point::new(0.0, 0.0))
            {
                return Some(edit_scrolled.vadjustment().value() + f64::from(pt.y()));
            }
        }
        blk.folded
            .then(|| f64::from(edit_view.top_margin()) + f64::from(blk.block_top))
    }

    /// 实测当前活动表格卡片中 `(row, col)` 单元格顶边在编辑滚动文档空间中的精确 Y 坐标。
    pub fn active_table_cell_doc_y(
        &self,
        edit_view: &gtk4::TextView,
        edit_scrolled: &gtk4::ScrolledWindow,
        row: usize,
        col: usize,
    ) -> Option<f64> {
        let st = self.inner.state.borrow();
        let (sess, _) = st.table_session()?;
        let blk = st.blocks.iter().find(|b| b.id == sess.block_id)?;
        if blk.mounted
            && let Some(ref slot) = blk.slot
            && slot.is_visible()
        {
            if let Some(ref card) = blk.table_card
                && let Some(frame) = card.cell_frame(row, col)
                && frame.is_mapped()
                && frame.height() > 0
                && let Some(pt) =
                    frame.compute_point(edit_scrolled, &gtk4::graphene::Point::new(0.0, 0.0))
            {
                return Some(edit_scrolled.vadjustment().value() + f64::from(pt.y()));
            }
            if slot.is_mapped()
                && slot.height() > 0
                && let Some(pt) =
                    slot.compute_point(edit_scrolled, &gtk4::graphene::Point::new(0.0, 0.0))
            {
                return Some(edit_scrolled.vadjustment().value() + f64::from(pt.y()));
            }
        }
        blk.folded
            .then(|| f64::from(edit_view.top_margin()) + f64::from(blk.block_top))
    }

    /// 当前活动块级原位编辑器（代码块或表格单元格）是否正处于 IME 组合态。
    pub fn is_inline_preedit_active(&self) -> bool {
        let st = self.inner.state.borrow();
        match st.inline_session.as_ref() {
            Some(sess) if sess.is_code() => st
                .blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.code_editor.as_ref())
                .is_some_and(InlineCodeBlockEditor::is_preedit_active),
            Some(sess) if sess.is_table() => st
                .blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.table_card.as_ref())
                .is_some_and(EditableTableCard::is_preedit_active),
            _ => false,
        }
    }

    /// 注册双链补全弹窗可见性查询回调，避免弹窗打开时上下方向键误进入相邻代码块/表格。
    pub fn set_completion_popup_check(&self, cb: Option<Rc<dyn Fn() -> bool>>) {
        *self.inner.is_completion_open_cb.borrow_mut() = cb;
    }

    /// 要求后续 `apply_prepared_blocks` 仅接受 `revision >= min_revision` 的最新回包，
    /// 彻底杜绝源码模式修改后切回实时预览时陈旧回包误折叠错误行号（`B-L19-7`）。
    pub fn require_revision_at_least(&self, min_revision: u64) {
        let mut st = self.inner.state.borrow_mut();
        st.min_valid_revision = Some(
            st.min_valid_revision
                .map_or(min_revision, |prev| prev.max(min_revision)),
        );
        if st
            .deferred_payload
            .as_ref()
            .is_some_and(|p| p.revision < min_revision)
        {
            st.deferred_payload = None;
        }
    }

    pub(crate) fn set_current_revision(&self, revision: u64) {
        let mut st = self.inner.state.borrow_mut();
        st.current_revision = Some(revision);
        if st
            .deferred_payload
            .as_ref()
            .is_some_and(|payload| payload.revision != revision)
        {
            st.deferred_payload = None;
        }
    }

    /// 统一提交并退出所有活动块级原位编辑器（用于切标签、切阅读态、外部对齐等切换时机）。
    pub fn commit_and_close_inline_editors(&self, return_focus_to_edit_view: bool) {
        Self::close_table_editor_inner(&self.inner, true, return_focus_to_edit_view);
        Self::close_code_editor_inner(&self.inner, true, return_focus_to_edit_view);
    }

    /// 提交并退出当前活动块级原位编辑器，返回换算后的外层 `edit_buffer` 精准 `(insert, bound)` 字符偏移。
    /// 调用方应在解除 `live_hidden` 折叠标签后再应用 `select_range` 与 `grab_focus`，防止 GTK4 折叠字符裁剪选区。
    pub fn commit_and_close_inline_editors_with_cursor_handoff(&self) -> Option<(usize, usize)> {
        let tbl = Self::close_table_editor_to_source_cursor(&self.inner);
        let code = Self::close_code_editor_to_source_cursor(&self.inner);
        code.or(tbl)
    }

    /// 返回供 `FindBar::set_on_before_mutate` 使用的弱引用回调：
    /// 在执行查询、单步替换或全量替换前同步提交并收起活跃表格/代码块原位草稿，零强引用环。
    pub fn before_find_mutate_callback(&self) -> Rc<dyn Fn()> {
        let weak = Rc::downgrade(&self.inner);
        Rc::new(move || {
            if let Some(inner) = weak.upgrade() {
                let ctrl = Self { inner };
                if ctrl.is_inline_editing() {
                    ctrl.commit_and_close_inline_editors(false);
                }
            }
        })
    }

    /// 静默将当前活动原位编辑器的未写回修改同步至 `edit_buffer`，严禁踢走卡内焦点或丢失光标位置
    /// （用于 `Ctrl+S` 保存、自动保存或关闭标签前刷盘）。
    pub fn flush_active_inline_editors(&self) -> bool {
        let is_table = self.inner.state.borrow().table_session_id().is_some();
        let is_code = self.inner.state.borrow().code_session_id().is_some();
        if is_table {
            let _ = Self::sync_draft_into_model(&self.inner, false);
            return Self::writeback_active_table_if_changed(&self.inner);
        }
        if is_code {
            return Self::writeback_active_code_if_changed(&self.inner);
        }
        false
    }

    /// 绑定编辑宿主分配外（单次合并 idle）视口尺寸回调，在 `allocate()` 周期外更新覆盖槽位约束，杜绝分配期 `queue_resize()`。
    pub fn bind_host(&self, host: &crate::platform::HortusEditHost) {
        self.inner.host.set(Some(host));
        let weak = Rc::downgrade(&self.inner);
        host.connect_viewport_allocated(move |w, h, content| {
            if let Some(inner) = weak.upgrade() {
                if let Some(cb) = inner.content_width_cb.borrow().as_ref() {
                    cb(content);
                }
                Self::on_host_viewport_allocated(&inner, w, h, content);
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn diagram_for_test(&self, index: usize) -> Option<DiagramCard> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter(|block| block.folded && block.mounted)
            .filter_map(|block| block.diagram_card.clone())
            .nth(index)
    }

    pub(crate) fn set_on_diagram_source(
        &self,
        callback: crate::render::diagram_card::DiagramSourceCallback,
    ) {
        self.inner.on_diagram_source.replace(Some(callback));
    }

    pub fn set_host_callbacks(&self, callbacks: LiveBlockHostCallbacks) {
        self.inner.state.borrow_mut().host_callbacks = callbacks;
    }

    pub fn apply_prepared_blocks(&self, payload: PreparedEditBlocksPayload) {
        {
            let mut st = self.inner.state.borrow_mut();
            if !st.enabled {
                st.deferred_payload = None;
                return;
            }
            if st
                .min_valid_revision
                .is_some_and(|min_rev| payload.revision < min_rev)
                || st
                    .current_revision
                    .is_some_and(|revision| payload.revision != revision)
            {
                return;
            }
            if st.preedit_active {
                // F-IME2：中文 IME 组合态期间暂缓 380ms 块池重建与几何改动，待组合结束合并补刷一次
                st.deferred_payload = Some(payload);
                return;
            }
        }
        let (Some(view), Some(buffer)) = (self.inner.view.upgrade(), self.inner.buffer.upgrade())
        else {
            return;
        };
        let total_lines = buffer.line_count().max(1) as usize;
        let col_w = self.effective_column_width(payload.content_width).round() as i32;
        let host_cbs = self.inner.state.borrow().host_callbacks.clone();
        Self::preserve_viewport_inner(&self.inner);

        // 记录活动表格或代码块编辑会话的稳定源身份（GTK TextMark 锚点行 + 源指纹 + 同类序号），
        // 避免脆弱的行重叠启发式在行漂移时误匹配或未提交即丢弃活跃草稿（B-CB6）。
        let active_session_info = self.inner.state.borrow().inline_session.as_ref().map(|s| {
            let anchor_line = if !s.anchor_mark.is_deleted() {
                buffer.iter_at_mark(&s.anchor_mark).line().max(0) as usize
            } else {
                s.first_line
            };
            let kind = if s.is_table() {
                EditBlockKind::Table
            } else {
                EditBlockKind::CodeBlock
            };
            let active_cell = s.table_data().map(|d| (d.active_row, d.active_col));
            (
                s.block_id,
                kind,
                anchor_line,
                s.first_line,
                s.last_line,
                s.source_fingerprint,
                s.same_kind_ordinal,
                active_cell,
            )
        });

        let matched_active_payload_idx = active_session_info.and_then(
            |(_, kind, anchor_line, sess_first, sess_last, fp, ordinal, _)| {
                select_stable_active_block_match(
                    &payload.blocks,
                    total_lines,
                    kind,
                    anchor_line,
                    sess_first,
                    sess_last,
                    fp,
                    ordinal,
                )
            },
        );

        // 取出旧块池，按稳定源身份或 (kind, fingerprint) 原地复用控件，避免闪烁与焦点丢失
        let (mut old_blocks, mut free_slots) = {
            let mut st = self.inner.state.borrow_mut();
            st.applied_revision = Some(payload.revision);
            st.font_size = payload.font_size;
            st.last_width_bucket = payload.width_bucket;
            st.last_col_w = col_w;
            (
                std::mem::take(&mut st.blocks),
                std::mem::take(&mut st.free_slots),
            )
        };

        let total_payload_blocks = payload.blocks.len();
        let can_eager_materialize =
            view.is_mapped() && total_payload_blocks <= LAZY_BLOCK_THRESHOLD;
        let mut next_blocks: Vec<ManagedBlock> = Vec::with_capacity(total_payload_blocks + 2);
        let mut to_create: Vec<PreparedEditBlock> = Vec::new();
        let mut used_old = vec![false; old_blocks.len()];
        let active_old_idx =
            active_session_info.and_then(|(bid, ..)| old_blocks.iter().position(|b| b.id == bid));
        let mut active_matched = false;

        for (payload_idx, item) in payload.blocks.into_iter().enumerate() {
            if item.first_line >= total_lines || item.last_line >= total_lines {
                continue;
            }

            // 1. 若命中正在原位编辑的活动表格或代码块：原地复用控件并保护未提交草稿
            if matched_active_payload_idx == Some(payload_idx)
                && let (Some(a_idx), Some((active_bid, active_kind, .., active_cell))) =
                    (active_old_idx, active_session_info)
                && !used_old[a_idx]
            {
                let blk = &mut old_blocks[a_idx];
                let range_changed =
                    blk.first_line != item.first_line || blk.last_line != item.last_line;
                if active_kind == EditBlockKind::Table
                    && let PreparedEditBlockData::Table { media } = &item.data
                {
                    used_old[a_idx] = true;
                    active_matched = true;
                    if range_changed && blk.folded {
                        Self::clear_block_tags_on_range(
                            &self.inner,
                            &buffer,
                            blk.first_line,
                            blk.last_line,
                            blk.applied_pad_px,
                        );
                        blk.folded = false;
                        blk.applied_pad_px = None;
                    }
                    blk.first_line = item.first_line;
                    blk.last_line = item.last_line;
                    blk.source_start_char = item.source_start_char;
                    blk.source_end_char = item.source_end_char;
                    blk.fingerprint = item.fingerprint;
                    blk.dirty = false;
                    blk.estimated_height = estimate_block_height(&item);
                    if let Some(ref slot) = blk.slot {
                        slot.set_target_width(col_w);
                    }
                    if let Some(ref card) = blk.table_card {
                        card.set_target_width(col_w);
                        card.sync_prepared_media(media, active_cell);
                    }
                    if let Some(ref mut sess) = self.inner.state.borrow_mut().inline_session
                        && sess.block_id == active_bid
                    {
                        sess.first_line = item.first_line;
                        sess.last_line = item.last_line;
                        sess.source_fingerprint = item.fingerprint;
                        if let Some(start_it) = buffer.iter_at_line(item.first_line as i32) {
                            buffer.move_mark(&sess.anchor_mark, &start_it);
                        }
                    }
                    continue;
                }
                if active_kind == EditBlockKind::CodeBlock {
                    used_old[a_idx] = true;
                    active_matched = true;
                    if range_changed && blk.folded {
                        Self::clear_block_tags_on_range(
                            &self.inner,
                            &buffer,
                            blk.first_line,
                            blk.last_line,
                            blk.applied_pad_px,
                        );
                        blk.folded = false;
                        blk.applied_pad_px = None;
                    }
                    blk.first_line = item.first_line;
                    blk.last_line = item.last_line;
                    blk.source_start_char = item.source_start_char;
                    blk.source_end_char = item.source_end_char;
                    blk.fingerprint = item.fingerprint;
                    blk.dirty = false;
                    blk.estimated_height = estimate_block_height(&item);
                    if let Some(ref slot) = blk.slot {
                        slot.set_target_width(col_w);
                    }
                    if let Some(ref mut sess) = self.inner.state.borrow_mut().inline_session
                        && sess.block_id == active_bid
                    {
                        sess.first_line = item.first_line;
                        sess.last_line = item.last_line;
                        sess.source_fingerprint = item.fingerprint;
                        if let Some(start_it) = buffer.iter_at_line(item.first_line as i32) {
                            buffer.move_mark(&sess.anchor_mark, &start_it);
                        }
                    }
                    continue;
                }
            }

            // 2. 其他未变化块：按 (kind, fingerprint) 原地复用；若行号未变，保留既有折叠/占位标签避免无谓布局失效与滚动抖动
            let reused_idx = old_blocks
                .iter()
                .enumerate()
                .filter(|(idx, old)| {
                    if used_old[*idx] || old.kind != item.kind {
                        return false;
                    }
                    if let PreparedEditBlockData::CodeBlock { code, language } = &item.data
                        && let Some(editor) = &old.code_editor
                        && (editor.current_code() != *code
                            || editor.card().language() != language.as_deref())
                    {
                        return false;
                    }
                    old.fingerprint == item.fingerprint
                })
                .min_by_key(|(_, old)| {
                    (
                        old.first_line.abs_diff(item.first_line),
                        old.last_line.abs_diff(item.last_line),
                    )
                })
                .map(|(idx, _)| idx);

            if let Some(idx) = reused_idx {
                used_old[idx] = true;
                let blk = &mut old_blocks[idx];
                let range_changed =
                    blk.first_line != item.first_line || blk.last_line != item.last_line;
                if range_changed && blk.folded {
                    Self::clear_block_tags_on_range(
                        &self.inner,
                        &buffer,
                        blk.first_line,
                        blk.last_line,
                        blk.applied_pad_px,
                    );
                    blk.folded = false;
                    blk.applied_pad_px = None;
                }
                blk.first_line = item.first_line;
                blk.last_line = item.last_line;
                blk.source_start_char = item.source_start_char;
                blk.source_end_char = item.source_end_char;
                blk.dirty = false;
                blk.estimated_height = estimate_block_height(&item);
                if blk.slot.is_none() {
                    blk.pending_payload = Some(item);
                } else {
                    if let Some(ref slot) = blk.slot {
                        slot.set_target_width(col_w);
                    }
                    if let Some(ref card) = blk.table_card {
                        card.set_target_width(col_w);
                    }
                }
                continue;
            }

            to_create.push(item);
        }

        // B-CB6 防护：若后台回包未匹配到活跃表格/代码块，但缓冲区锚点处源码仍可合法解析，
        // 说明行偏移漂移或回包滞后，必须保留活跃控件与草稿绝不静默丢弃！
        if let (
            Some(a_idx),
            Some((active_bid, active_kind, anchor_line, sess_first, sess_last, ..)),
        ) = (active_old_idx, active_session_info)
            && !active_matched
            && !used_old[a_idx]
        {
            let span_len = sess_last.saturating_sub(sess_first);
            let live_first = anchor_line.min(total_lines - 1);
            let live_last = live_first.saturating_add(span_len).min(total_lines - 1);
            let still_valid = Self::read_buffer_line_slice(&buffer, live_first, live_last)
                .is_some_and(|(_, _, raw)| match active_kind {
                    EditBlockKind::Table => TableEditorModel::parse(&raw).is_some(),
                    EditBlockKind::CodeBlock => FencedCodeModel::parse(&raw).is_some(),
                    _ => false,
                });
            if still_valid {
                used_old[a_idx] = true;
                active_matched = true;
                let blk = &mut old_blocks[a_idx];
                let range_changed = blk.first_line != live_first || blk.last_line != live_last;
                if range_changed && blk.folded {
                    Self::clear_block_tags_on_range(
                        &self.inner,
                        &buffer,
                        blk.first_line,
                        blk.last_line,
                        blk.applied_pad_px,
                    );
                    blk.folded = false;
                    blk.applied_pad_px = None;
                }
                blk.first_line = live_first;
                blk.last_line = live_last;
                blk.dirty = false;
                if let Some(ref mut sess) = self.inner.state.borrow_mut().inline_session
                    && sess.block_id == active_bid
                {
                    sess.first_line = live_first;
                    sess.last_line = live_last;
                }
            }
        }

        // 若活动会话确实因外部改动不再存在，清理锚点标记、定时器与右键菜单并收起其编辑会话
        let stale_popover = if active_session_info.is_some() && !active_matched {
            let mut st = self.inner.state.borrow_mut();
            let removed = st.take_inline_session_with_cleanup(Some(&buffer));
            if removed.is_some_and(|s| s.is_table()) {
                st.active_context_menu.take().and_then(|w| w.upgrade())
            } else {
                None
            }
        } else {
            None
        };
        if let Some(pop) = stale_popover {
            close_and_unparent_popover(&pop);
        }

        // 将复用的旧块合入 next_blocks；被淘汰的已挂载旧块仅清空其 slot 子控件并回收空壳，
        // 严禁在存在活动块/编辑器时销毁共享 GtkTextViewChild 祖先，确保焦点与 IME 完整不中断（F13）。
        let mut discarded_blocks = Vec::new();
        for (idx, old) in old_blocks.into_iter().enumerate() {
            if used_old[idx] {
                next_blocks.push(old);
            } else {
                if old.folded {
                    Self::clear_block_tags_on_range(
                        &self.inner,
                        &buffer,
                        old.first_line,
                        old.last_line,
                        old.applied_pad_px,
                    );
                }
                if let Some(ref card) = old.table_card {
                    card.teardown();
                }
                if let Some(ref ed) = old.code_editor {
                    ed.teardown();
                }
                if let Some(ref slot) = old.slot {
                    slot.clear_child();
                    if old.mounted && is_child_of_view(&view, slot) {
                        free_slots.push(slot.clone());
                    }
                }
                discarded_blocks.push(old);
            }
        }
        drop(discarded_blocks);

        // 创建新增/重建的块：未映射编辑视图（例如默认阅读态打开 5 MB 笔记）或大文档（> 24 块）仅登记轻量元数据，
        // 等编辑视图映射且进入视口窗口时才调用 `build_managed_block_widget` 按需物化重型卡片控件。
        for item in to_create {
            let block_id = {
                let mut st = self.inner.state.borrow_mut();
                st.next_block_id = st.next_block_id.wrapping_add(1);
                st.next_block_id
            };
            let estimated_height = estimate_block_height(&item);
            if can_eager_materialize {
                let recycled = free_slots.pop();
                let (slot, diagram_card, code_card, code_editor, embed_card, table_card) =
                    Self::build_managed_block_widget(
                        &self.inner,
                        block_id,
                        &item,
                        col_w,
                        &host_cbs,
                        recycled,
                    );
                {
                    let weak = Rc::downgrade(&self.inner);
                    slot.set_on_height_changed(Some(Rc::new(move || {
                        if let Some(inner) = weak.upgrade() {
                            Self::schedule_reposition_inner(&inner);
                        }
                    })));
                }
                let mounted = is_child_of_view(&view, &slot);
                next_blocks.push(ManagedBlock {
                    id: block_id,
                    kind: item.kind,
                    first_line: item.first_line,
                    last_line: item.last_line,
                    source_start_char: item.source_start_char,
                    source_end_char: item.source_end_char,
                    fingerprint: item.fingerprint,
                    dirty: false,
                    folded: false,
                    mounted,
                    applied_pad_px: None,
                    block_top: 0,
                    estimated_height,
                    last_pos: None,
                    last_size: (col_w, 0),
                    pending_payload: None,
                    slot: Some(slot),
                    diagram_card,
                    code_card,
                    code_editor,
                    embed_card,
                    table_card,
                });
            } else {
                next_blocks.push(ManagedBlock {
                    id: block_id,
                    kind: item.kind,
                    first_line: item.first_line,
                    last_line: item.last_line,
                    source_start_char: item.source_start_char,
                    source_end_char: item.source_end_char,
                    fingerprint: item.fingerprint,
                    dirty: false,
                    folded: false,
                    mounted: false,
                    applied_pad_px: None,
                    block_top: 0,
                    estimated_height,
                    last_pos: None,
                    last_size: (col_w, estimated_height),
                    pending_payload: Some(item),
                    slot: None,
                    diagram_card: None,
                    code_card: None,
                    code_editor: None,
                    embed_card: None,
                    table_card: None,
                });
            }
        }

        // 仅当整篇文档已无块，或无活动原位编辑且闲置槽位累积过多时才整体回收 GtkTextViewChild
        let can_compact = next_blocks.is_empty() || (free_slots.len() > 16 && !active_matched);
        if can_compact && !free_slots.is_empty() {
            detach_overlay_container(&view, &mut next_blocks, &mut free_slots);
        }
        next_blocks.sort_by_key(|b| (b.first_line, b.last_line));

        {
            let mut st = self.inner.state.borrow_mut();
            st.blocks = next_blocks;
            st.free_slots = free_slots;
        }
        Self::reconcile_visibility_inner(&self.inner, false);
        Self::schedule_reposition_inner(&self.inner);

        if active_matched
            && active_session_info.is_some_and(|(_, kind, ..)| kind == EditBlockKind::Table)
        {
            Self::queue_floating_bar_reposition(&self.inner);
        }
    }

    pub fn clear_blocks(&self) {
        Self::close_table_editor_inner(&self.inner, false, false);
        Self::close_code_editor_inner(&self.inner, false, false);
        let Some(buffer) = self.inner.buffer.upgrade() else {
            return;
        };
        let view = self.inner.view.upgrade();
        let hidden = self.inner.live_hidden.upgrade();
        let masked = self.inner.live_masked.upgrade();
        let (mut blocks, mut free_slots, collapsed_line_tag, pad_tags) = {
            let mut st = self.inner.state.borrow_mut();
            (
                std::mem::take(&mut st.blocks),
                std::mem::take(&mut st.free_slots),
                st.collapsed_line_tag.clone(),
                st.pad_tags.clone(),
            )
        };
        for blk in &mut blocks {
            if let Some(ref card) = blk.table_card {
                card.teardown();
            }
            if let Some(ref ed) = blk.code_editor {
                ed.teardown();
            }
            if blk.folded {
                Self::clear_block_tags_on_range_with_tags(
                    &buffer,
                    hidden.as_ref(),
                    masked.as_ref(),
                    collapsed_line_tag.as_ref(),
                    blk.applied_pad_px.and_then(|px| pad_tags.get(&px)),
                    blk.first_line,
                    blk.last_line,
                );
            }
            blk.folded = false;
            blk.applied_pad_px = None;
        }
        if let Some(ref v) = view {
            detach_overlay_container(v, &mut blocks, &mut free_slots);
        }
        Self::notify_owned_ranges(&self.inner, Vec::new());
    }

    pub fn schedule_reposition(&self) {
        Self::schedule_reposition_inner(&self.inner);
    }

    pub fn set_on_repositioned(&self, cb: Option<Rc<dyn Fn()>>) {
        *self.inner.on_repositioned_cb.borrow_mut() = cb;
    }

    /// 获取仅持有弱引用的块控制器句柄，用于回调解环。
    pub fn downgrade(&self) -> WeakLivePreviewBlocksController {
        WeakLivePreviewBlocksController {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub(crate) fn track_preparation(&self) -> Rc<()> {
        Rc::clone(&self.inner.pending_preparation)
    }

    pub(crate) fn has_pending_preparation(&self) -> bool {
        Rc::strong_count(&self.inner.pending_preparation) > 1
    }

    pub(crate) fn cancel_viewport_anchor(&self) {
        self.inner.viewport_anchor.borrow().cancel();
    }

    pub fn has_pending_reposition(&self) -> bool {
        self.inner.state.borrow().reposition_source.is_some()
    }

    /// 查询指定行是否位于任意已知块级范围（或已折叠块）内，返回 `(first_line, last_line)`。
    pub fn block_range_at_line(&self, line: usize, folded_only: bool) -> Option<(usize, usize)> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .find(|b| (!folded_only || b.folded) && line >= b.first_line && line <= b.last_line)
            .map(|b| (b.first_line, b.last_line))
    }

    /// 主题 / 强调色 / 高对比度变化时，原地刷新已挂载编辑态代码块卡片与嵌入卡片配色。
    pub fn apply_theme(&self, ctx: ThemeContext) {
        let (code_cards, embed_cards): (Vec<CodeBlockCard>, Vec<EmbedCard>) = {
            let st = self.inner.state.borrow();
            (
                st.blocks
                    .iter()
                    .filter_map(|b| b.code_card.clone())
                    .collect(),
                st.blocks
                    .iter()
                    .filter_map(|b| b.embed_card.clone())
                    .collect(),
            )
        };
        for card in code_cards {
            card.apply_theme(ctx);
        }
        for embed in embed_cards {
            embed.apply_theme(ctx);
        }
    }

    /// 字号、正文字体或代码字体变更时，原地刷新已挂载编辑态表格/嵌入卡片/代码块并重新对齐块坐标。
    pub fn refresh_typography(&self, font_size: f64, code_family: &str) {
        let (table_cards, embed_cards, code_cards): (
            Vec<EditableTableCard>,
            Vec<EmbedCard>,
            Vec<CodeBlockCard>,
        ) = {
            let mut st = self.inner.state.borrow_mut();
            st.font_size = font_size;
            (
                st.blocks
                    .iter()
                    .filter_map(|b| b.table_card.clone())
                    .collect(),
                st.blocks
                    .iter()
                    .filter_map(|b| b.embed_card.clone())
                    .collect(),
                st.blocks
                    .iter()
                    .filter_map(|b| b.code_card.clone())
                    .collect(),
            )
        };
        for table in table_cards {
            table.apply_code_font(code_family);
        }
        for embed in embed_cards {
            embed.apply_code_font(code_family);
        }
        for code in code_cards {
            code.text_view().queue_draw();
        }
        Self::schedule_reposition_inner(&self.inner);
    }

    #[cfg(test)]
    pub fn code_cards(&self) -> Vec<CodeBlockCard> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter_map(|b| b.code_card.clone())
            .collect()
    }

    #[cfg(test)]
    pub fn embed_cards(&self) -> Vec<EmbedCard> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter_map(|b| b.embed_card.clone())
            .collect()
    }

    #[cfg(test)]
    pub fn diagram_cards(&self) -> Vec<DiagramCard> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter_map(|b| b.diagram_card.clone())
            .collect()
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn reposition_now(&self) {
        Self::reposition_all_inner(&self.inner);
    }

    pub fn effective_column_width(&self, fallback: f64) -> f64 {
        let content = self.inner.state.borrow().content_w;
        if content > 0 {
            return f64::from(content);
        }
        self.inner
            .view
            .upgrade()
            .map(|v| f64::from(compute_effective_column_width(&v, fallback)))
            .unwrap_or_else(|| fallback.max(f64::from(MIN_COLUMN_WIDTH_PX)))
    }

    /// 供测试与自动化场景直接将光标移入指定块并展开源码（按块索引）。
    #[cfg(any(test, feature = "automation"))]
    pub fn enter_block_source_by_index(&self, index: usize) -> bool {
        let block_id = self.inner.state.borrow().blocks.get(index).map(|b| b.id);
        let Some(id) = block_id else {
            return false;
        };
        Self::enter_block_source_inner(&self.inner, id, None);
        true
    }

    #[cfg(test)]
    pub fn block_slots(&self) -> Vec<(EditBlockKind, LiveBlockSlot)> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter_map(|b| b.slot.clone().map(|slot| (b.kind, slot)))
            .collect()
    }

    #[cfg(test)]
    pub fn active_code_editor_for_test(&self) -> Option<InlineCodeBlockEditor> {
        let st = self.inner.state.borrow();
        let bid = st.code_session_id()?;
        st.blocks
            .iter()
            .find(|b| b.id == bid)
            .and_then(|b| b.code_editor.clone())
    }

    #[cfg(test)]
    pub fn active_table_card_for_test(&self) -> Option<EditableTableCard> {
        let st = self.inner.state.borrow();
        let bid = st.table_session_id()?;
        st.blocks
            .iter()
            .find(|b| b.id == bid)
            .and_then(|b| b.table_card.clone())
    }

    #[cfg(test)]
    pub fn dispatch_outer_arrow_key_for_test(
        &self,
        keyval: gdk::Key,
        state: gdk::ModifierType,
    ) -> glib::Propagation {
        let Some(view) = self.inner.view.upgrade() else {
            return glib::Propagation::Proceed;
        };
        Self::handle_outer_arrow_key(&self.inner, &view, keyval, state)
    }

    #[cfg(test)]
    pub fn debug_snapshots(&self) -> Vec<BlockDebugSnapshot> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .map(|b| BlockDebugSnapshot {
                kind: b.kind,
                first_line: b.first_line,
                last_line: b.last_line,
                folded: b.folded,
                mounted: b.mounted && b.slot.as_ref().is_some_and(WidgetExt::is_visible),
                dirty: b.dirty,
                applied_pad_px: b.applied_pad_px,
                pos: b.last_pos,
                size: b.last_size,
            })
            .collect()
    }

    #[cfg(test)]
    pub fn pad_tag_names(&self) -> Vec<String> {
        self.inner
            .state
            .borrow()
            .pad_tags
            .keys()
            .map(|px| format!("live_block_pad_{px}"))
            .collect()
    }

    #[cfg(test)]
    pub fn weak_strong_count(&self) -> usize {
        Rc::strong_count(&self.inner)
    }

    #[cfg(test)]
    pub fn downgrade_probe(&self) -> WeakBlocksProbe {
        WeakBlocksProbe(Rc::downgrade(&self.inner))
    }

    pub fn teardown(&self) {
        self.inner.handlers.borrow_mut().disconnect_all();
        // F02：先取出并在借用外关闭右键菜单，杜绝 GTK4 同步 `closed` 信号重入 `inner.state.borrow_mut()`
        let pop_to_close = self
            .inner
            .state
            .borrow_mut()
            .active_context_menu
            .take()
            .and_then(|w| w.upgrade());
        if let Some(pop) = pop_to_close {
            close_and_unparent_popover(&pop);
        }
        let view = self.inner.view.upgrade();
        let buffer = self.inner.buffer.upgrade();
        let hidden = self.inner.live_hidden.upgrade();
        let masked = self.inner.live_masked.upgrade();
        let edit_overlay = self.inner.edit_overlay.upgrade();
        let (
            table_action_bar,
            inline_session,
            pad_tags,
            collapsed_line_tag,
            mut blocks,
            mut free_slots,
        ) = {
            let mut st = self.inner.state.borrow_mut();
            if let Some(src) = st.reposition_source.take() {
                src.remove();
            }
            if let Some(src) = st.width_refresh_source.take() {
                src.remove();
            }
            st.cancel_inline_timers();
            st.writing_inline_block_id = None;
            st.deferred_payload = None;
            st.deferred_force_refold = false;
            st.min_valid_revision = None;
            st.current_revision = None;
            st.host_callbacks = LiveBlockHostCallbacks::default();
            st.active_lines = None;
            st.find_exposed = None;
            st.enabled = false;
            (
                st.table_action_bar.take(),
                st.inline_session.take(),
                std::mem::take(&mut st.pad_tags),
                st.collapsed_line_tag.take(),
                std::mem::take(&mut st.blocks),
                std::mem::take(&mut st.free_slots),
            )
        };
        if let Some(bar) = table_action_bar {
            bar.set_visible(false);
            if let Some(ref ov) = edit_overlay
                && bar.widget().parent().is_some()
            {
                ov.remove_overlay(bar.widget());
            }
        }
        if let Some(sess) = inline_session
            && let Some(ref buf) = buffer
        {
            delete_mark_if_valid(buf, &sess.anchor_mark);
        }
        if let Some(ref buf) = buffer {
            let start = buf.start_iter();
            let end = buf.end_iter();
            let table = buf.tag_table();
            for tag in pad_tags.values() {
                buf.remove_tag(tag, &start, &end);
                if let Some(name) = tag.name()
                    && table.lookup(name.as_str()).is_some()
                {
                    table.remove(tag);
                }
            }
            if let Some(tag) = collapsed_line_tag {
                buf.remove_tag(&tag, &start, &end);
                if let Some(name) = tag.name()
                    && table.lookup(name.as_str()).is_some()
                {
                    table.remove(&tag);
                }
            }
            for blk in &blocks {
                if blk.folded {
                    Self::clear_block_tags_on_range_with_tags(
                        buf,
                        hidden.as_ref(),
                        masked.as_ref(),
                        None,
                        None,
                        blk.first_line,
                        blk.last_line,
                    );
                }
            }
        }
        for blk in &mut blocks {
            if let Some(ref card) = blk.table_card {
                card.teardown();
            }
            if let Some(ref ed) = blk.code_editor {
                ed.teardown();
            }
            if let Some(ref slot) = blk.slot {
                slot.set_on_height_changed(None);
            }
            blk.pending_payload = None;
            blk.mounted = false;
            blk.folded = false;
        }
        if let Some(ref v) = view {
            detach_overlay_container(v, &mut blocks, &mut free_slots);
        }
        Self::notify_owned_ranges(&self.inner, Vec::new());
        *self.inner.set_owned_ranges_cb.borrow_mut() = None;
        *self.inner.queue_overlay_draw_cb.borrow_mut() = None;
        *self.inner.content_width_cb.borrow_mut() = None;
        *self.inner.pause_cursor_reflow.borrow_mut() = None;
        *self.inner.on_repositioned_cb.borrow_mut() = None;
        *self.inner.is_completion_open_cb.borrow_mut() = None;
        *self.inner.format_toolbar_widget_check.borrow_mut() = None;
        *self.inner.split_focus_guard.borrow_mut() = None;
        *self.inner.format_toolbar_popover_active.borrow_mut() = None;
        *self.inner.on_format_context_changed.borrow_mut() = None;
        *self.inner.on_format_shortcut.borrow_mut() = None;
        self.inner.view.set(None);
        self.inner.buffer.set(None);
        self.inner.scrolled.set(None);
        self.inner.edit_overlay.set(None);
        self.inner.live_hidden.set(None);
        self.inner.live_masked.set(None);
    }

    fn handle_live_preview_event(inner: &Rc<LivePreviewBlocksInner>, event: LivePreviewBlockEvent) {
        match event {
            LivePreviewBlockEvent::SyncVisibility {
                enabled,
                preedit_active,
                active_lines,
                find_exposed,
            } => {
                let (preedit_ended, deferred_payload, deferred_force) = {
                    let mut st = inner.state.borrow_mut();
                    let was_preedit = st.preedit_active;
                    st.enabled = enabled;
                    st.preedit_active = preedit_active;
                    st.active_lines = active_lines;
                    st.find_exposed = find_exposed;
                    let ended = was_preedit && !preedit_active;
                    let payload = if ended && enabled {
                        st.deferred_payload.take()
                    } else if !enabled {
                        st.deferred_payload = None;
                        None
                    } else {
                        None
                    };
                    let force = if ended && enabled {
                        std::mem::take(&mut st.deferred_force_refold)
                    } else if !enabled {
                        st.deferred_force_refold = false;
                        false
                    } else {
                        false
                    };
                    (ended, payload, force)
                };
                if let Some(payload) = deferred_payload {
                    let ctrl = Self {
                        inner: Rc::clone(inner),
                    };
                    ctrl.apply_prepared_blocks(payload);
                    if deferred_force {
                        Self::reconcile_visibility_inner(inner, true);
                    }
                } else {
                    Self::reconcile_visibility_inner(inner, preedit_ended && deferred_force);
                }
            }
            LivePreviewBlockEvent::Refolded {
                enabled,
                preedit_active,
                active_lines,
                find_exposed,
            } => {
                let defer_force = {
                    let mut st = inner.state.borrow_mut();
                    st.enabled = enabled;
                    st.preedit_active = preedit_active;
                    st.active_lines = active_lines;
                    st.find_exposed = find_exposed;
                    if enabled && preedit_active {
                        st.deferred_force_refold = true;
                        true
                    } else {
                        st.deferred_force_refold = false;
                        false
                    }
                };
                if !defer_force {
                    Self::reconcile_visibility_inner(inner, true);
                }
            }
            LivePreviewBlockEvent::InlineLayoutChanged => Self::schedule_reposition_inner(inner),
            LivePreviewBlockEvent::BufferLinesEdited {
                first_line,
                last_affected_line,
                line_delta,
            } => {
                Self::on_buffer_lines_edited(inner, first_line, last_affected_line, line_delta);
            }
        }
    }

    fn on_buffer_lines_edited(
        inner: &Rc<LivePreviewBlocksInner>,
        edit_first: usize,
        edit_last: usize,
        line_delta: isize,
    ) {
        let Some(buffer) = inner.buffer.upgrade() else {
            return;
        };
        let hidden = inner.live_hidden.upgrade();
        let masked = inner.live_masked.upgrade();
        let max_line = buffer.line_count().max(1) as usize - 1;
        let mut changed_any = false;
        let mut owned = Vec::new();
        let mut inline_self_write = false;
        let mut external_touched_active = false;
        let mut cards_to_deactivate: Vec<EditableTableCard> = Vec::new();
        let mut code_editors_to_deactivate: Vec<InlineCodeBlockEditor> = Vec::new();
        let mut popover_to_close: Option<gtk4::Popover> = None;
        {
            let mut st = inner.state.borrow_mut();
            let writing_id = st.writing_inline_block_id;
            let active_id = st.inline_session.as_ref().map(|s| s.block_id);
            let active_is_table = st.inline_session.as_ref().is_some_and(|s| s.is_table());
            let collapsed_tag = st.collapsed_line_tag.clone();
            let pad_tags = st.pad_tags.clone();
            let pre_edit_last = if line_delta > 0 {
                edit_last.saturating_sub(line_delta as usize)
            } else {
                edit_last
            };
            let mut shifted_active_range: Option<(u64, usize, usize)> = None;
            for blk in &mut st.blocks {
                if writing_id == Some(blk.id) {
                    // 当前原位编辑器（表格/代码块）的原子写回：严禁标脏、严禁隐藏 slot 或闪回原始源码！
                    let new_last = ((blk.last_line as isize) + line_delta)
                        .max(blk.first_line as isize)
                        .min(max_line as isize) as usize;
                    blk.last_line = new_last;
                    inline_self_write = true;
                    changed_any = true;
                } else if pre_edit_last < blk.first_line && line_delta != 0 {
                    // 严格位于块之前：仅平移行号，保留已渲染控件与活跃原位编辑会话不闪烁
                    let new_first = ((blk.first_line as isize) + line_delta).max(0) as usize;
                    let new_last = ((blk.last_line as isize) + line_delta).max(0) as usize;
                    blk.first_line = new_first.min(max_line);
                    blk.last_line = new_last.min(max_line).max(blk.first_line);
                    blk.last_pos = None;
                    if active_id == Some(blk.id) {
                        shifted_active_range = Some((blk.id, blk.first_line, blk.last_line));
                    }
                    changed_any = true;
                } else if pre_edit_last >= blk.first_line && edit_first <= blk.last_line {
                    if active_id == Some(blk.id) {
                        external_touched_active = true;
                        if active_is_table {
                            if let Some(ref card) = blk.table_card {
                                cards_to_deactivate.push(card.clone());
                            }
                        } else if let Some(ref ed) = blk.code_editor {
                            code_editors_to_deactivate.push(ed.clone());
                        }
                    }
                    // 编辑触及该块源码：标记为脏并立刻展开，等待后台重新准备；
                    // F05：若在末行插入多行文本（line_delta > 0），同步清理新拆出行，杜绝继承 live_block_pad_* 与 live_hidden 共存。
                    blk.dirty = true;
                    if blk.folded {
                        let clear_last = blk
                            .last_line
                            .saturating_add(line_delta.max(0) as usize)
                            .min(max_line);
                        let clear_first = blk.first_line.min(clear_last);
                        Self::clear_block_tags_on_range_with_tags(
                            &buffer,
                            hidden.as_ref(),
                            masked.as_ref(),
                            collapsed_tag.as_ref(),
                            blk.applied_pad_px.and_then(|px| pad_tags.get(&px)),
                            clear_first,
                            clear_last,
                        );
                        blk.folded = false;
                        blk.applied_pad_px = None;
                    }
                    if blk.mounted
                        && let Some(ref slot) = blk.slot
                    {
                        slot.set_visible(false);
                        blk.last_pos = None;
                    }
                    changed_any = true;
                }
                if blk.folded {
                    owned.push((blk.first_line, blk.last_line));
                }
            }
            if let Some((bid, f, l)) = shifted_active_range
                && let Some(ref mut sess) = st.inline_session
                && sess.block_id == bid
            {
                sess.first_line = f;
                sess.last_line = l;
            }
            if !inline_self_write {
                st.non_self_edit_gen = st.non_self_edit_gen.wrapping_add(1);
                if let Some(ref mut sess) = st.inline_session {
                    sess.clear_outer_sync_stack();
                }
            }
            if external_touched_active {
                if active_is_table {
                    popover_to_close = st.active_context_menu.take().and_then(|w| w.upgrade());
                }
                let _ = st.take_inline_session_with_cleanup(Some(&buffer));
            } else if let Some(sess_bid) = st.inline_session.as_ref().map(|s| s.block_id)
                && let Some((f, l)) = st
                    .blocks
                    .iter()
                    .find(|b| b.id == sess_bid)
                    .map(|b| (b.first_line, b.last_line))
                && let Some(ref mut sess) = st.inline_session
            {
                sess.first_line = f;
                sess.last_line = l;
            }
        }
        if owned.is_empty() && changed_any {
            let weak = Rc::downgrade(inner);
            glib::idle_add_local_once(move || {
                let Some(inner) = weak.upgrade() else { return };
                let Some(view) = inner.view.upgrade() else {
                    return;
                };
                let detach = {
                    let mut st = inner.state.borrow_mut();
                    if st.blocks.iter().all(|block| !block.folded) {
                        let block_slots: Vec<LiveBlockSlot> = st
                            .blocks
                            .iter_mut()
                            .filter_map(|blk| {
                                blk.mounted = false;
                                blk.last_pos = None;
                                blk.slot.clone()
                            })
                            .collect();
                        let free_slots = std::mem::take(&mut st.free_slots);
                        Some((block_slots, free_slots))
                    } else {
                        None
                    }
                };
                if let Some((block_slots, free_slots)) = detach {
                    detach_overlay_slots(&view, &block_slots, free_slots);
                }
            });
        }
        // F01 & F02：在释放 `inner.state` 借用后再关闭右键菜单与停用子编辑器，避免同步 GTK 信号重入 panic
        if let Some(pop) = popover_to_close {
            close_and_unparent_popover(&pop);
        }
        for card in cards_to_deactivate {
            card.deactivate_cell(None);
        }
        for ed in code_editors_to_deactivate {
            ed.deactivate();
        }
        if changed_any {
            owned.sort_by_key(|&(a, _)| a);
            Self::notify_owned_ranges(inner, owned);
            if !inline_self_write {
                Self::schedule_reposition_inner(inner);
            }
        }
    }

    fn reconcile_visibility_inner(inner: &Rc<LivePreviewBlocksInner>, force_reapply_tags: bool) {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };

        // P-02 & P-03（B-L19-7）：切入源码模式（enabled == false）时：
        // 1. 先原子提交并关闭活动内层代码/表格编辑器，把精准光标/选区换算落位到外层 edit_buffer 并把焦点还给 edit_view；
        // 2. 全缓冲清扫折叠/遮罩/pad 标签（含越界旧块兜底），确保 100% 原始 Markdown 可见；
        // 3. 卸载全部 overlay slot 并作废清空旧块池，防止切回实时预览时陈旧行号误折叠错误源码。
        if !inner.state.borrow().enabled {
            let handoff_sel = Self::close_table_editor_to_source_cursor(inner)
                .or_else(|| Self::close_code_editor_to_source_cursor(inner));
            let hidden = inner.live_hidden.upgrade();
            let masked = inner.live_masked.upgrade();
            let (collapsed_line_tag, pad_tags, mut blocks, mut free_slots) = {
                let mut st = inner.state.borrow_mut();
                if let Some(src) = st.reposition_source.take() {
                    src.remove();
                }
                if let Some(src) = st.width_refresh_source.take() {
                    src.remove();
                }
                st.deferred_payload = None;
                st.deferred_force_refold = false;
                st.applied_revision = None;
                (
                    st.collapsed_line_tag.clone(),
                    st.pad_tags.values().cloned().collect::<Vec<_>>(),
                    std::mem::take(&mut st.blocks),
                    std::mem::take(&mut st.free_slots),
                )
            };
            let full_start = buffer.start_iter();
            let full_end = buffer.end_iter();
            if let Some(ref tag) = hidden {
                buffer.remove_tag(tag, &full_start, &full_end);
            }
            if let Some(ref tag) = masked {
                buffer.remove_tag(tag, &full_start, &full_end);
            }
            if let Some(ref tag) = collapsed_line_tag {
                buffer.remove_tag(tag, &full_start, &full_end);
            }
            for tag in &pad_tags {
                buffer.remove_tag(tag, &full_start, &full_end);
            }
            for blk in &mut blocks {
                if let Some(ref card) = blk.table_card {
                    card.teardown();
                }
                if let Some(ref ed) = blk.code_editor {
                    ed.teardown();
                }
                if let Some(ref slot) = blk.slot {
                    slot.set_on_height_changed(None);
                }
                blk.pending_payload = None;
                blk.folded = false;
                blk.applied_pad_px = None;
            }
            detach_overlay_container(&view, &mut blocks, &mut free_slots);
            if let Some(host) = inner.host.upgrade() {
                host.set_min_overlay_size(0, 0);
            }
            if let Some((outer_ins, outer_bound)) = handoff_sel {
                let ins_it = buffer.iter_at_offset(outer_ins as i32);
                let bound_it = buffer.iter_at_offset(outer_bound as i32);
                buffer.select_range(&ins_it, &bound_it);
                view.grab_focus();
            }
            Self::notify_owned_ranges(inner, Vec::new());
            Self::queue_overlay_draw(inner);
            return;
        }

        // 若 FindBar 命中或外层选区覆盖触及当前活动原位编辑器，先提交并优雅退出再展开源码
        let (must_close_active_table, must_close_active_code) = {
            let st = inner.state.borrow();
            let total_lines = buffer.line_count().max(1) as usize;
            let has_outer_sel = buffer.has_selection();
            match st.inline_session.as_ref() {
                Some(sess) => {
                    let in_bounds = sess.first_line < total_lines && sess.last_line < total_lines;
                    let overlaps_exposed = st
                        .find_exposed
                        .is_some_and(|(f0, f1)| f0 <= sess.last_line && f1 >= sess.first_line);
                    if sess.is_table() {
                        (!in_bounds || overlaps_exposed, false)
                    } else {
                        let outer_sel_overlaps = has_outer_sel
                            && st.active_lines.is_some_and(|(a0, a1)| {
                                a0 <= sess.last_line && a1 >= sess.first_line
                            });
                        (false, !in_bounds || overlaps_exposed || outer_sel_overlaps)
                    }
                }
                None => (false, false),
            }
        };
        if must_close_active_table {
            Self::close_table_editor_inner(inner, true, false);
        }
        if must_close_active_code {
            Self::close_code_editor_inner(inner, true, false);
        }

        let hidden = inner.live_hidden.upgrade();
        let masked = inner.live_masked.upgrade();
        let total_lines = buffer.line_count().max(1) as usize;
        let col_w = inner_column_width(inner, &view);

        let mut owned_ranges: Vec<(usize, usize)> = Vec::new();
        let mut need_reposition = false;
        let mut any_changed = false;
        let mut clear_ops: Vec<(Option<gtk4::TextTag>, usize, usize)> = Vec::new();
        let mut fold_ops: Vec<(usize, usize, Option<gtk4::TextTag>)> = Vec::new();
        let mut hide_slots: Vec<LiveBlockSlot> = Vec::new();
        let mut show_slots: Vec<LiveBlockSlot> = Vec::new();

        let (collapsed_tag, detach_slots) = {
            let mut st = inner.state.borrow_mut();
            let enabled = st.enabled;
            let preedit = st.preedit_active;
            let active = st.active_lines;
            let exposed = st.find_exposed;
            let active_inline_id = st.inline_session.as_ref().map(|s| s.block_id);
            let collapsed_tag =
                get_or_create_collapsed_line_tag(&buffer, &mut st.collapsed_line_tag);
            let pad_tags_snapshot = st.pad_tags.clone();

            for blk in &mut st.blocks {
                let in_bounds = blk.first_line < total_lines && blk.last_line < total_lines;
                let overlaps_active =
                    active.is_some_and(|(a0, a1)| a0 <= blk.last_line && a1 >= blk.first_line);
                let overlaps_exposed =
                    exposed.is_some_and(|(f0, f1)| f0 <= blk.last_line && f1 >= blk.first_line);

                let should_be_folded = if active_inline_id == Some(blk.id) {
                    enabled && in_bounds && !overlaps_exposed
                } else if !enabled || !in_bounds || blk.dirty || overlaps_active || overlaps_exposed
                {
                    false
                } else if preedit {
                    // fcitx5 组合输入期间绝不新触发折叠（已折叠块保持原状，避免跳动）
                    blk.folded
                } else {
                    true
                };

                if !should_be_folded {
                    if blk.folded || force_reapply_tags {
                        if in_bounds {
                            clear_ops.push((
                                blk.applied_pad_px
                                    .and_then(|px| pad_tags_snapshot.get(&px).cloned()),
                                blk.first_line,
                                blk.last_line,
                            ));
                        }
                        if blk.folded {
                            any_changed = true;
                            need_reposition = true;
                        }
                        blk.folded = false;
                        blk.applied_pad_px = None;
                    }
                    if blk.mounted
                        && let Some(ref slot) = blk.slot
                        && slot.is_visible()
                    {
                        hide_slots.push(slot.clone());
                        blk.last_pos = None;
                        any_changed = true;
                        need_reposition = true;
                    }
                } else {
                    let newly_folded = !blk.folded;
                    if newly_folded || force_reapply_tags {
                        let pad_tag = if newly_folded {
                            blk.applied_pad_px = None;
                            None
                        } else {
                            blk.applied_pad_px
                                .and_then(|px| pad_tags_snapshot.get(&px).cloned())
                        };
                        blk.folded = true;
                        fold_ops.push((blk.first_line, blk.last_line, pad_tag));
                        if let Some(ref slot) = blk.slot {
                            show_slots.push(slot.clone());
                        }
                        any_changed = true;
                        need_reposition = true;
                    }
                    owned_ranges.push((blk.first_line, blk.last_line));
                }
            }
            let detach_slots = if owned_ranges.is_empty() {
                let block_slots: Vec<LiveBlockSlot> = st
                    .blocks
                    .iter_mut()
                    .filter_map(|blk| {
                        blk.mounted = false;
                        blk.last_pos = None;
                        blk.slot.clone()
                    })
                    .collect();
                let free_slots = std::mem::take(&mut st.free_slots);
                Some((block_slots, free_slots))
            } else {
                None
            };
            (collapsed_tag, detach_slots)
        };

        for (pad_tag, first_line, last_line) in clear_ops {
            Self::clear_block_tags_on_range_with_tags(
                &buffer,
                hidden.as_ref(),
                masked.as_ref(),
                Some(&collapsed_tag),
                pad_tag.as_ref(),
                first_line,
                last_line,
            );
        }
        for slot in hide_slots {
            slot.set_visible(false);
        }
        for (first_line, last_line, pad_tag) in fold_ops {
            Self::apply_fold_tags_on_range(
                &buffer,
                hidden.as_ref(),
                masked.as_ref(),
                &collapsed_tag,
                first_line,
                last_line,
            );
            if let Some(pad_tag) = pad_tag {
                // 重放标签时保留已有 pad，避免出现 1 帧高度塌缩导致滚动条闪烁
                apply_or_remove_tag_on_lines(&buffer, &pad_tag, last_line, last_line, true);
            }
        }
        for slot in show_slots {
            slot.set_target_width(col_w);
            slot.set_visible(true);
        }
        if let Some((block_slots, free_slots)) = detach_slots {
            detach_overlay_slots(&view, &block_slots, free_slots);
        }

        owned_ranges.sort_by_key(|&(a, _)| a);
        Self::notify_owned_ranges(inner, owned_ranges);

        if need_reposition || force_reapply_tags {
            Self::schedule_reposition_inner(inner);
        } else if any_changed {
            Self::queue_overlay_draw(inner);
        }
    }

    fn reposition_all_inner(inner: &Rc<LivePreviewBlocksInner>) {
        if inner.repositioning.get() {
            return;
        }
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        if !view.is_mapped() && view.width() <= 0 && inner.state.borrow().viewport_w <= 0 {
            return;
        }
        inner.repositioning.set(true);

        let total_lines = buffer.line_count().max(1) as usize;
        let col_w = inner_column_width(inner, &view);
        let col_x = view.left_margin().max(0);
        let vis = view.visible_rect();
        let (cached_w, cached_h, old_width, font_size, total_blocks, rows, mut pad_tags) = {
            let st = inner.state.borrow();
            let rows = st
                .blocks
                .iter()
                .filter(|block| block.folded)
                .map(|block| {
                    (
                        block.id,
                        block.kind,
                        block.first_line,
                        block.last_line,
                        block.applied_pad_px,
                        block.estimated_height,
                        block.slot.clone(),
                        block.pending_payload.is_some(),
                        block.diagram_card.clone(),
                        block.last_pos,
                    )
                })
                .collect::<Vec<_>>();
            (
                st.viewport_w,
                st.viewport_h,
                st.last_col_w,
                st.font_size,
                st.blocks.len(),
                rows,
                st.pad_tags.clone(),
            )
        };
        let host = inner.host.upgrade();
        let (host_w, host_h) = host
            .as_ref()
            .map_or((0, 0), |host| host.last_allocated_size());
        let vw = [cached_w, host_w, view.width()]
            .into_iter()
            .find(|&v| v > 0)
            .unwrap_or(0);
        let vh = [cached_h, host_h, view.height(), vis.height()]
            .into_iter()
            .find(|&v| v > 0)
            .unwrap_or(0);
        let max_vw = if vw > 0 { (vw - 2).max(1) } else { 0 };
        let max_vh = block_viewport_height(vh);
        let effective_w = if max_vw > 0 { col_w.min(max_vw) } else { col_w };
        let width_changed = old_width == 0 || (effective_w - old_width).abs() >= WIDTH_BUCKET_PX;
        let vis_top = vis.y().saturating_sub(LAZY_BLOCK_OVERSCAN_PX);
        let vis_bot = vis
            .y()
            .saturating_add(vh.max(vis.height()).max(600))
            .saturating_add(LAZY_BLOCK_OVERSCAN_PX);
        let desired_gap = crate::platform::typography::BLOCK_CARD_SPACING_PX;
        let frontmatter_gap = crate::platform::typography::frontmatter_below_px(font_size, false);
        let blank_tag = buffer.tag_table().lookup("blank_line");
        let mut previous = None;
        let mut active_pad_values = HashSet::new();
        let mut measurements = Vec::with_capacity(rows.len());
        let mut changed_pad = false;
        let active_inline_id = inner
            .state
            .borrow()
            .inline_session
            .as_ref()
            .map(|s| s.block_id);

        for (
            id,
            kind,
            first,
            last,
            old_pad,
            est_h,
            mut slot_opt,
            is_pending,
            mut diagram,
            last_pos,
        ) in rows
        {
            if first >= total_lines || last >= total_lines {
                continue;
            }
            let first_iter = buffer
                .iter_at_line(first as i32)
                .expect("checked first line");
            let last_iter = buffer.iter_at_line(last as i32).expect("checked last line");
            let (first_y, first_h) = view.line_yrange(&first_iter);
            let (last_y, last_h) = view.line_yrange(&last_iter);
            if slot_opt.is_none() && is_pending && view.is_mapped() {
                let in_window = total_blocks <= LAZY_BLOCK_THRESHOLD
                    || active_inline_id == Some(id)
                    || (first_y <= vis_bot && first_y + est_h >= vis_top);
                if in_window && Self::ensure_block_materialized_inner(inner, id) {
                    let st = inner.state.borrow();
                    if let Some(blk) = st.blocks.iter().find(|b| b.id == id) {
                        slot_opt = blk.slot.clone();
                        diagram = blk.diagram_card.clone();
                    }
                }
            }
            let height = if let Some(ref slot) = slot_opt {
                if width_changed && let Some(card) = diagram {
                    card.relayout_to_width(f64::from(effective_w));
                }
                slot.set_viewport_bounds(effective_w, max_vw, max_vh);
                slot.fit_oversize_content(effective_w, max_vh);
                slot.measure_full_height(effective_w)
            } else {
                est_h
            };
            let line_count = (last - first + 1) as i32;
            let existing_pad = old_pad.unwrap_or(0);
            let measured = last_y + last_h - first_y - existing_pad;
            // A collapsed paragraph has a zero-height line box on GTK 4.22.
            // Reject stale expanded geometry and measurements missing the pad.
            let occupied = if last_h >= existing_pad
                && first_h <= existing_pad + 6
                && (0..=(line_count * 6).max(24)).contains(&measured)
            {
                measured
            } else {
                0
            };
            let top_gap = if first == 0 || kind == EditBlockKind::Frontmatter {
                0
            } else {
                let blank =
                    measure_blank_line_height(&view, &buffer, blank_tag.as_ref(), first - 1);
                let previous_gap = previous
                    .filter(|&(end, _)| end + 1 + usize::from(blank.is_some()) == first)
                    .map_or(0, |(_, gap)| gap);
                (desired_gap - previous_gap - blank.unwrap_or(0)).max(0)
            };
            let bottom_gap = if last + 1 == total_lines {
                0
            } else {
                let desired = if kind == EditBlockKind::Frontmatter {
                    frontmatter_gap
                } else {
                    desired_gap
                };
                (desired
                    - measure_blank_line_height(&view, &buffer, blank_tag.as_ref(), last + 1)
                        .unwrap_or(0))
                .max(0)
            };
            let pad = quantize_pad_px((height + top_gap + bottom_gap - occupied).max(0));
            active_pad_values.insert(pad);
            if old_pad != Some(pad) {
                if !changed_pad {
                    let first_visible = view.line_at_y(vis.y()).0.line() as usize;
                    if first < first_visible && !Self::any_inline_session(inner) {
                        Self::preserve_viewport_inner(inner);
                    }
                }
                if let Some(tag) = old_pad.and_then(|px| pad_tags.get(&px)) {
                    apply_or_remove_tag_on_lines(&buffer, tag, last, last, false);
                }
                let tag = get_or_create_pad_tag(&buffer, &mut pad_tags, pad);
                apply_or_remove_tag_on_lines(&buffer, &tag, last, last, true);
                changed_pad = true;
            }
            previous = Some((last, (occupied + pad - top_gap - height).max(bottom_gap)));
            measurements.push((id, first, height, top_gap, pad, slot_opt, last_pos));
        }
        prune_unused_pad_tags(&buffer, &mut pad_tags, &active_pad_values);
        {
            let mut st = inner.state.borrow_mut();
            st.last_col_w = effective_w;
            st.pad_tags = pad_tags;
            for (id, _, height, _, pad, _, _) in &measurements {
                if let Some(block) = st
                    .blocks
                    .iter_mut()
                    .find(|block| block.id == *id && block.folded)
                {
                    block.applied_pad_px = Some(*pad);
                    block.last_size = (effective_w, *height);
                }
            }
        }
        if changed_pad {
            inner.repositioning.set(false);
            Self::queue_overlay_draw(inner);
            Self::schedule_reposition_inner(inner);
            return;
        }

        // Coordinate queries run after the pad changes have reached the layout.
        let mut safe_h = 0;
        let mut safe_w = 0;
        let mut positions = Vec::with_capacity(measurements.len());
        for (id, first, height, top_gap, _, slot_opt, last_pos) in measurements {
            let first_iter = buffer
                .iter_at_line(first as i32)
                .expect("checked first line");
            let (anchor_y, _) = view.line_yrange(&first_iter);
            let block_top = (anchor_y + top_gap).max(0);
            if let Some(slot) = slot_opt {
                let slot_y = if max_vh > 0 && height > max_vh {
                    vis.y().clamp(block_top, block_top + height - max_vh)
                } else {
                    block_top
                };
                let pos = (col_x, slot_y);
                slot.set_child_y_offset(block_top - slot_y);
                slot.set_visible(true);
                if is_child_of_view(&view, &slot) {
                    if last_pos != Some(pos) {
                        #[cfg(test)]
                        BLOCK_MOVE_OVERLAY_COUNT.with(|c| c.set(c.get() + 1));
                        view.move_overlay(&slot, pos.0, pos.1);
                    }
                } else {
                    if slot.parent().is_some() {
                        slot.unparent();
                    }
                    view.add_overlay(&slot, pos.0, pos.1);
                }
                safe_w = safe_w.max(col_x + effective_w + 2);
                safe_h = safe_h.max(height.min(if max_vh > 0 { max_vh } else { 236 }) + 4);
                positions.push((id, block_top, Some(pos), true));
            } else {
                positions.push((id, block_top, None, false));
            }
        }
        {
            let mut st = inner.state.borrow_mut();
            for (id, block_top, pos, mounted) in positions {
                if let Some(block) = st
                    .blocks
                    .iter_mut()
                    .find(|block| block.id == id && block.folded)
                {
                    block.block_top = block_top;
                    block.last_pos = pos;
                    block.mounted = mounted;
                }
            }
        }
        if let Some(host) = host {
            host.set_min_overlay_size(
                if vw > 0 { safe_w.min(vw) } else { safe_w },
                if vh > 0 { safe_h.min(vh) } else { safe_h },
            );
        }

        inner.repositioning.set(false);
        Self::queue_overlay_reallocation_for_gtk418(inner);
        inner.viewport_anchor.borrow().settle_soon();
        Self::queue_overlay_draw(inner);
        Self::queue_floating_bar_reposition(inner);
        let on_repositioned = inner.on_repositioned_cb.borrow().clone();
        if let Some(cb) = on_repositioned {
            cb();
            Self::queue_overlay_draw(inner);
        }
    }

    fn on_host_viewport_allocated(
        inner: &Rc<LivePreviewBlocksInner>,
        width: i32,
        height: i32,
        content: i32,
    ) {
        let side_offset = crate::platform::viewport::expected_edit_side_offset(width);
        let max_vw = (width - 2).max(1);
        let max_vh = block_viewport_height(height);
        let col_w = content.clamp(1, max_vw);
        let old_content = inner.state.borrow().content_w;
        let changed = {
            let Ok(mut st) = inner.state.try_borrow_mut() else {
                return;
            };
            let dims_changed = st.viewport_w != width || st.viewport_h != height;
            st.viewport_w = width;
            st.viewport_h = height;
            st.content_w = col_w;
            if let Some(bar) = &st.table_action_bar {
                bar.sync_column_width(col_w);
            }
            let mut slot_changed = false;
            let mut has_mounted = false;
            for blk in &st.blocks {
                if blk.mounted && blk.folded {
                    has_mounted = true;
                }
                if let Some(ref slot) = blk.slot
                    && slot.set_viewport_bounds(col_w, max_vw, max_vh)
                {
                    slot_changed = true;
                }
                if let Some(ref card) = blk.table_card {
                    card.set_target_width(col_w);
                }
            }
            if let Some(host) = inner.host.upgrade() {
                if has_mounted {
                    let safe_w = (side_offset + col_w + 2).min(width);
                    let safe_h = (max_vh + 4).min(height);
                    host.set_min_overlay_size(safe_w, safe_h);
                } else if st.blocks.is_empty() {
                    host.set_min_overlay_size(0, 0);
                }
            }
            (dims_changed || slot_changed) && !st.blocks.is_empty()
        };
        if old_content != col_w {
            Self::on_view_geometry_changed(inner);
        } else if changed {
            Self::schedule_reposition_inner(inner);
        }
    }

    fn handle_outer_arrow_key(
        inner: &Rc<LivePreviewBlocksInner>,
        view: &gtk4::TextView,
        keyval: gdk::Key,
        state: gdk::ModifierType,
    ) -> glib::Propagation {
        let is_up = keyval == gdk::Key::Up;
        let is_down = keyval == gdk::Key::Down;
        if !is_up && !is_down {
            return glib::Propagation::Proceed;
        }
        let blocked_mods = gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SUPER_MASK
            | gdk::ModifierType::META_MASK;
        if state.intersects(blocked_mods) {
            return glib::Propagation::Proceed;
        }
        if !view.has_focus() || !view.is_editable() {
            return glib::Propagation::Proceed;
        }
        if inner
            .is_completion_open_cb
            .borrow()
            .as_ref()
            .is_some_and(|cb| cb())
        {
            return glib::Propagation::Proceed;
        }
        let Some(buffer) = inner.buffer.upgrade() else {
            return glib::Propagation::Proceed;
        };
        if buffer.has_selection() {
            return glib::Propagation::Proceed;
        }
        let cur_it = buffer.iter_at_mark(&buffer.get_insert());
        let cur_line = cur_it.line().max(0) as usize;

        // 若当前行已折成多视觉行且光标不在首/末视觉行，放行给 GTK 原生上下移动视觉行
        if view.is_mapped() && view.width() > 0 {
            let mut probe = cur_it;
            if is_down {
                if view.forward_display_line(&mut probe) && probe.line() == cur_it.line() {
                    return glib::Propagation::Proceed;
                }
            } else if view.backward_display_line(&mut probe) && probe.line() == cur_it.line() {
                return glib::Propagation::Proceed;
            }
        }

        let target = {
            let st = inner.state.borrow();
            if !st.enabled || st.preedit_active || st.inline_session.is_some() {
                return glib::Propagation::Proceed;
            }
            if is_down {
                let next_line = cur_line.saturating_add(1);
                st.blocks
                    .iter()
                    .find(|b| b.folded && !b.dirty && b.first_line == next_line)
                    .and_then(|b| match b.kind {
                        EditBlockKind::CodeBlock
                            if b.code_editor.is_some() || b.pending_payload.is_some() =>
                        {
                            Some((b.id, EditBlockKind::CodeBlock, 0usize, 0i32))
                        }
                        EditBlockKind::Table
                            if b.table_card.is_some() || b.pending_payload.is_some() =>
                        {
                            Some((b.id, EditBlockKind::Table, 0usize, 0i32))
                        }
                        _ => None,
                    })
            } else if cur_line > 0 {
                let prev_line = cur_line - 1;
                st.blocks
                    .iter()
                    .find(|b| b.folded && !b.dirty && b.last_line == prev_line)
                    .and_then(|b| match b.kind {
                        EditBlockKind::CodeBlock => b
                            .code_editor
                            .as_ref()
                            .map(|ed| {
                                (
                                    b.id,
                                    EditBlockKind::CodeBlock,
                                    0usize,
                                    ed.last_line_char_offset(),
                                )
                            })
                            .or_else(|| {
                                b.pending_payload.is_some().then_some((
                                    b.id,
                                    EditBlockKind::CodeBlock,
                                    0usize,
                                    0i32,
                                ))
                            }),
                        EditBlockKind::Table => b
                            .table_card
                            .as_ref()
                            .map(|card| {
                                let last_row = card.row_col_counts().0.saturating_sub(1);
                                (b.id, EditBlockKind::Table, last_row, 0i32)
                            })
                            .or_else(|| {
                                b.pending_payload.as_ref().and_then(|p| match &p.data {
                                    PreparedEditBlockData::Table { media } => {
                                        let last_row =
                                            (media.block.rows as usize).saturating_sub(1);
                                        Some((b.id, EditBlockKind::Table, last_row, 0i32))
                                    }
                                    _ => None,
                                })
                            }),
                        _ => None,
                    })
            } else {
                None
            }
        };

        let Some((block_id, kind, table_row, code_char_off)) = target else {
            return glib::Propagation::Proceed;
        };
        Self::ensure_block_materialized_inner(inner, block_id);
        match kind {
            EditBlockKind::CodeBlock => {
                Self::enter_code_block(inner, block_id, Some(code_char_off));
                if inner.state.borrow().code_session_id().is_some() {
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
            EditBlockKind::Table => {
                Self::enter_table_cell(inner, block_id, table_row, 0);
                if inner.state.borrow().table_session_id().is_some() {
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
            _ => glib::Propagation::Proceed,
        }
    }

    fn schedule_tall_scroll(inner: &Rc<LivePreviewBlocksInner>) {
        // GtkTextView can publish adjustment changes while validating a frame.
        // Move its overlay children only after that allocation has returned.
        if inner.tall_scroll_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(inner);
        glib::idle_add_local_once(move || {
            if let Some(inner) = weak.upgrade() {
                inner.tall_scroll_pending.set(false);
                Self::sync_tall_blocks_for_scroll(&inner);
                Self::queue_overlay_reallocation_for_gtk418(&inner);
                Self::queue_floating_bar_reposition(&inner);
            }
        });
    }

    fn queue_overlay_reallocation_for_gtk418(inner: &Rc<LivePreviewBlocksInner>) {
        if !(gtk4::major_version() == 4 && gtk4::minor_version() < 20) {
            return;
        }
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        let vis_y = view.visible_rect().y();
        if inner.last_gtk418_overlay_vis_y.get() == Some(vis_y) {
            return;
        }
        let overlay_parent = {
            let Ok(st) = inner.state.try_borrow() else {
                return;
            };
            st.blocks
                .iter()
                .find_map(|b| {
                    b.slot
                        .as_ref()
                        .and_then(|s| find_overlay_container(&view, s))
                })
                .or_else(|| {
                    st.free_slots
                        .iter()
                        .find_map(|slot| find_overlay_container(&view, slot))
                })
        };
        if let Some(parent) = overlay_parent {
            inner.last_gtk418_overlay_vis_y.set(Some(vis_y));
            // GTK 4.18 滚动只更新 GtkTextViewChild 偏移却只 queue_draw (queue_allocate 不足以修复命中失步)；
            // 仅在真实视口位移后 queue_resize，避免活跃代码块/表格非滚动重定位触发外层滚动跳变。
            parent.queue_resize();
        }
    }

    fn sync_tall_blocks_for_scroll(inner: &Rc<LivePreviewBlocksInner>) {
        if inner.repositioning.get() {
            return;
        }
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        let visible = view.visible_rect();
        let (viewport_h, blocks, needs_materialize) = {
            let Ok(st) = inner.state.try_borrow() else {
                return;
            };
            let h = if st.viewport_h > 0 {
                st.viewport_h
            } else {
                view.height().max(visible.height())
            };
            let vis_top = visible.y().saturating_sub(LAZY_BLOCK_OVERSCAN_PX);
            let vis_bot = visible
                .y()
                .saturating_add(h.max(600))
                .saturating_add(LAZY_BLOCK_OVERSCAN_PX);
            let needs_mat = view.is_mapped()
                && st.blocks.iter().any(|block| {
                    block.folded
                        && block.slot.is_none()
                        && block.pending_payload.is_some()
                        && block.block_top <= vis_bot
                        && block.block_top + block.estimated_height >= vis_top
                });
            let mounted_blocks = st
                .blocks
                .iter()
                .filter_map(|block| {
                    (block.folded && block.mounted).then_some(block.slot.as_ref().map(|slot| {
                        (
                            block.id,
                            block.block_top,
                            block.last_size.1,
                            block.last_pos,
                            slot.clone(),
                        )
                    }))?
                })
                .collect::<Vec<_>>();
            (h, mounted_blocks, needs_mat)
        };
        if needs_materialize {
            Self::schedule_reposition_inner(inner);
        }
        let height = if viewport_h > 0 {
            viewport_h
        } else {
            view.height().max(visible.height())
        };
        let max_height = block_viewport_height(height);
        if max_height == 0 {
            return;
        }
        let x = view.left_margin().max(0);
        let mut moved = Vec::new();
        for (id, top, height, previous, slot) in blocks {
            if height <= max_height || !is_child_of_view(&view, &slot) {
                continue;
            }
            let y = visible.y().clamp(top, top + height - max_height);
            slot.set_child_y_offset(top - y);
            let position = (x, y);
            if previous != Some(position) {
                #[cfg(test)]
                BLOCK_MOVE_OVERLAY_COUNT.with(|c| c.set(c.get() + 1));
                view.move_overlay(&slot, x, y);
                moved.push((id, position));
            }
        }
        if !moved.is_empty() {
            let mut st = inner.state.borrow_mut();
            for (id, position) in moved {
                if let Some(block) = st.blocks.iter_mut().find(|block| block.id == id) {
                    block.last_pos = Some(position);
                }
            }
        }
    }

    fn schedule_reposition_inner(inner: &Rc<LivePreviewBlocksInner>) {
        if inner.state.borrow().reposition_source.is_some() {
            return;
        }
        let weak = Rc::downgrade(inner);
        let src = glib::idle_add_local_full(glib::Priority::LOW, move || {
            if let Some(inner) = weak.upgrade() {
                inner.state.borrow_mut().reposition_source = None;
                Self::reposition_all_inner(&inner);
            }
            glib::ControlFlow::Break
        });
        inner.state.borrow_mut().reposition_source = Some(src);
    }

    fn on_view_geometry_changed(inner: &Rc<LivePreviewBlocksInner>) {
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        let col_w = inner_column_width(inner, &view);
        let new_bucket = quantize_width_bucket(f64::from(col_w));

        let (bucket_changed, needs_table_refresh, diagrams_to_relayout, embeds_to_relayout) = {
            let mut st = inner.state.borrow_mut();
            let mut diagrams = Vec::new();
            let mut embeds = Vec::new();
            let mut has_table = false;
            for blk in &st.blocks {
                if let Some(ref slot) = blk.slot {
                    slot.set_target_width(col_w);
                }
                if blk.kind == EditBlockKind::Table {
                    has_table = true;
                    if let Some(ref card) = blk.table_card {
                        card.set_target_width(col_w);
                    }
                }
                if let Some(ref card) = blk.diagram_card {
                    diagrams.push(card.clone());
                }
                if let Some(ref embed) = blk.embed_card {
                    embeds.push(embed.clone());
                }
            }
            let changed = st.last_width_bucket != 0
                && (new_bucket - st.last_width_bucket).abs() >= WIDTH_BUCKET_PX;
            if changed {
                st.last_width_bucket = new_bucket;
            }
            st.last_col_w = col_w;
            (changed, has_table, diagrams, embeds)
        };

        for card in diagrams_to_relayout {
            card.relayout_to_width(f64::from(col_w));
        }
        for embed in embeds_to_relayout {
            embed.relayout_to_width(f64::from(col_w));
        }

        Self::schedule_reposition_inner(inner);

        if bucket_changed && needs_table_refresh {
            let mut st = inner.state.borrow_mut();
            if let Some(old) = st.width_refresh_source.take() {
                old.remove();
            }
            let weak = Rc::downgrade(inner);
            let target_w = f64::from(col_w);
            let src = glib::timeout_add_local_once(
                Duration::from_millis(RESIZE_REFRESH_DEBOUNCE_MS),
                move || {
                    let Some(inner) = weak.upgrade() else { return };
                    let cb = {
                        let mut st = inner.state.borrow_mut();
                        st.width_refresh_source = None;
                        st.host_callbacks.on_request_width_refresh.clone()
                    };
                    if let Some(cb) = cb {
                        cb(target_w);
                    }
                },
            );
            st.width_refresh_source = Some(src);
        }
    }

    fn enter_block_source_inner(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        target_char: Option<usize>,
    ) {
        if inner.state.borrow().table_session_id().is_some() {
            Self::close_table_editor_inner(inner, true, false);
        }
        if inner.state.borrow().code_session_id().is_some() {
            Self::close_code_editor_inner(inner, true, false);
        }
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        let target_offset = {
            let st = inner.state.borrow();
            let Some(blk) = st.blocks.iter().find(|b| b.id == block_id) else {
                return;
            };
            let fallback = buffer
                .iter_at_line(blk.first_line as i32)
                .map(|it| it.offset().max(0) as usize)
                .unwrap_or(blk.source_start_char);
            target_char
                .map(|c| {
                    c.clamp(
                        blk.source_start_char,
                        blk.source_end_char.max(blk.source_start_char),
                    )
                })
                .unwrap_or(fallback)
        };
        let clamped = target_offset.min(buffer.char_count().max(0) as usize);
        let iter = buffer.iter_at_offset(clamped as i32);
        // 移动光标会自动通过 L10a 的 mark-set 同步 active_lines 并立即展开该块；
        // 若光标原本已在块内边界，额外兜底同步一次可见性确保立刻展开。
        buffer.place_cursor(&iter);
        view.grab_focus();
        view.scroll_mark_onscreen(&buffer.get_insert());
        Self::reconcile_visibility_inner(inner, false);
    }

    fn ensure_block_materialized_inner(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) -> bool {
        let (item, col_w, host_cbs, recycled) = {
            let mut st = inner.state.borrow_mut();
            let col_w = st.last_col_w.max(MIN_COLUMN_WIDTH_PX);
            let host_cbs = st.host_callbacks.clone();
            let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id) else {
                return false;
            };
            if blk.slot.is_some() {
                return true;
            }
            let Some(item) = blk.pending_payload.take() else {
                return false;
            };
            let recycled = st.free_slots.pop();
            (item, col_w, host_cbs, recycled)
        };
        let (slot, diagram_card, code_card, code_editor, embed_card, table_card) =
            Self::build_managed_block_widget(inner, block_id, &item, col_w, &host_cbs, recycled);
        {
            let weak = Rc::downgrade(inner);
            slot.set_on_height_changed(Some(Rc::new(move || {
                if let Some(inner) = weak.upgrade() {
                    Self::schedule_reposition_inner(&inner);
                }
            })));
        }
        let mounted = inner
            .view
            .upgrade()
            .is_some_and(|v| is_child_of_view(&v, &slot));
        let mut st = inner.state.borrow_mut();
        if let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id) {
            blk.slot = Some(slot);
            blk.diagram_card = diagram_card;
            blk.code_card = code_card;
            blk.code_editor = code_editor;
            blk.embed_card = embed_card;
            blk.table_card = table_card;
            blk.mounted = mounted;
            true
        } else {
            false
        }
    }

    fn build_managed_block_widget(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        item: &PreparedEditBlock,
        col_w: i32,
        host_cbs: &LiveBlockHostCallbacks,
        reused_slot: Option<LiveBlockSlot>,
    ) -> BuiltManagedBlock {
        let wrap_slot = |child: &gtk4::Widget| -> LiveBlockSlot {
            if let Some(slot) = reused_slot {
                slot.replace_child(col_w, child);
                slot
            } else {
                LiveBlockSlot::new(col_w, child)
            }
        };

        match &item.data {
            PreparedEditBlockData::Frontmatter { fields } => {
                let prop_label = crate::i18n::tr(crate::i18n::Key::ReadingPropertiesLabel);
                let row =
                    crate::platform::frontmatter::build_edit_frontmatter_bar(prop_label, fields);
                attach_single_click_to_edit(&row, Rc::downgrade(inner), block_id);
                let slot = wrap_slot(row.upcast_ref());
                (slot, None, None, None, None, None)
            }
            PreparedEditBlockData::Mermaid {
                diagram,
                source_text,
                note_path,
                diagram_engine,
            } => {
                let weak_collapse = Rc::downgrade(inner);
                let host_collapse = host_cbs.on_diagram_collapse.clone();
                let weak_scene = Rc::downgrade(inner);
                let host_scene = host_cbs.on_diagram_scene_updated.clone();
                let host_link = host_cbs.on_open_link.clone();
                let host_focus = host_cbs.on_focus_diagram.clone();
                let host_export = host_cbs.on_export_diagram.clone();

                let callbacks = DiagramCallbacks {
                    on_collapse_changed: Rc::new(move |ord, collapsed, scene| {
                        if let Some(ref cb) = host_collapse {
                            cb(ord, collapsed, scene);
                        }
                        if let Some(inner) = weak_collapse.upgrade() {
                            Self::schedule_reposition_inner(&inner);
                        }
                    }),
                    on_scene_updated: Rc::new(move |ord, scene| {
                        if let Some(ref cb) = host_scene {
                            cb(ord, scene);
                        }
                        if let Some(inner) = weak_scene.upgrade() {
                            Self::schedule_reposition_inner(&inner);
                        }
                    }),
                    on_open_link: Rc::new(move |target, heading| {
                        if let Some(ref cb) = host_link {
                            cb(target, heading);
                        }
                    }),
                    on_focus: Rc::new(move |ord| {
                        if let Some(ref cb) = host_focus {
                            cb(ord);
                        }
                    }),
                    on_export: Rc::new(move |kind, meta| {
                        if let Some(ref cb) = host_export {
                            cb(kind, meta);
                        }
                    }),
                };

                let card = build_diagram_card(
                    note_path.clone(),
                    Arc::clone(source_text),
                    false,
                    diagram.clone(),
                    Arc::clone(diagram_engine),
                    callbacks,
                    f64::from(col_w),
                );
                let weak = Rc::downgrade(inner);
                let prepared_line = item.first_line as i64;
                card.set_on_source(Rc::new(move |first, last| {
                    let Some(inner) = weak.upgrade() else { return };
                    let shift = inner
                        .state
                        .borrow()
                        .blocks
                        .iter()
                        .find(|block| block.id == block_id && !block.dirty)
                        .map(|block| block.first_line as i64 - prepared_line);
                    let callback = inner.on_diagram_source.borrow().clone();
                    if let (Some(shift), Some(callback)) = (shift, callback) {
                        let line =
                            |line| (i64::from(line) + shift).clamp(1, i64::from(u32::MAX)) as u32;
                        callback(line(first), line(last));
                    }
                }));
                let root_widget = card.widget().clone();
                // 双击图表空白区进入源码编辑（保留单击折叠节点/专注/导出不冲突）
                attach_double_click_to_edit(&root_widget, Rc::downgrade(inner), block_id);
                root_widget.add_css_class("hortus-live-block-frame");
                let slot = wrap_slot(&root_widget);
                (slot, Some(card), None, None, None, None)
            }
            PreparedEditBlockData::DisplayMath { math } => {
                let block = build_display_math_widget(math, f64::from(col_w));
                let frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                frame.add_css_class("hortus-live-block-frame");
                frame.add_css_class("hortus-live-block-math-card");
                frame.set_hexpand(true);
                frame.set_halign(gtk4::Align::Fill);
                frame.append(block.widget());
                attach_single_click_to_edit(&frame, Rc::downgrade(inner), block_id);
                let slot = wrap_slot(frame.upcast_ref());
                (slot, None, None, None, None, None)
            }
            PreparedEditBlockData::Image { media } => {
                let parent_win = host_cbs
                    .parent_window
                    .as_ref()
                    .and_then(glib::WeakRef::upgrade);
                let block = build_image_widget(media, f64::from(col_w), parent_win.as_ref());
                let frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                frame.add_css_class("hortus-live-block-frame");
                frame.add_css_class("hortus-live-block-image-card");
                frame.set_hexpand(true);
                frame.set_halign(gtk4::Align::Fill);
                frame.append(block.widget());
                attach_single_click_to_edit(&frame, Rc::downgrade(inner), block_id);
                let slot = wrap_slot(frame.upcast_ref());
                (slot, None, None, None, None, None)
            }
            PreparedEditBlockData::Table { media } => {
                let weak_can = Rc::downgrade(inner);
                let weak_click = Rc::downgrade(inner);
                let weak_rclick = Rc::downgrade(inner);
                let weak_key = Rc::downgrade(inner);
                let weak_focus = Rc::downgrade(inner);
                let weak_chg = Rc::downgrade(inner);
                let weak_sel = Rc::downgrade(inner);
                let weak_pre_chg = Rc::downgrade(inner);
                let weak_pre = Rc::downgrade(inner);
                let weak_fmt_sc = Rc::downgrade(inner);
                let callbacks = TableCardCallbacks {
                    can_edit: Rc::new(move || {
                        weak_can
                            .upgrade()
                            .and_then(|i| i.view.upgrade())
                            .is_some_and(|v| v.is_editable())
                    }),
                    on_cell_clicked: Rc::new(move |bid, row, col| {
                        if let Some(i) = weak_click.upgrade() {
                            Self::enter_table_cell(&i, bid, row, col);
                        }
                    }),
                    on_cell_right_clicked: Rc::new(move |bid, row, col, anchor, x, y| {
                        if let Some(i) = weak_rclick.upgrade() {
                            Self::handle_table_cell_right_clicked(&i, bid, row, col, anchor, x, y);
                        }
                    }),
                    on_cell_key: Rc::new(move |bid, row, col, act| {
                        weak_key
                            .upgrade()
                            .is_some_and(|i| Self::handle_table_cell_key(&i, bid, row, col, act))
                    }),
                    on_cell_focus_out: Rc::new(move |bid, row, col| {
                        if let Some(i) = weak_focus.upgrade() {
                            Self::handle_table_cell_focus_out(&i, bid, row, col);
                        }
                    }),
                    on_cell_changed: Rc::new(move |bid, row, col| {
                        if let Some(i) = weak_chg.upgrade() {
                            Self::handle_table_cell_content_changed(&i, bid, row, col);
                        }
                    }),
                    on_cell_selection_changed: Some(Rc::new(move |bid, row, col| {
                        if let Some(i) = weak_sel.upgrade() {
                            Self::handle_table_cell_selection_changed(&i, bid, row, col);
                        }
                    })),
                    on_cell_preedit_changed: Some(Rc::new(move |bid, row, col, active| {
                        if let Some(i) = weak_pre_chg.upgrade() {
                            Self::handle_table_cell_preedit_changed(&i, bid, row, col, active);
                        }
                    })),
                    on_cell_preedit_ended: Rc::new(move |bid, row, col| {
                        if let Some(i) = weak_pre.upgrade() {
                            Self::handle_table_cell_preedit_ended(&i, bid, row, col);
                        }
                    }),
                    on_cell_format_shortcut: Some(Rc::new(move |bid, row, col, action| {
                        weak_fmt_sc.upgrade().is_some_and(|i| {
                            Self::handle_table_cell_format_shortcut(&i, bid, row, col, action)
                        })
                    })),
                    on_open_link: host_cbs.on_open_link.clone(),
                    on_open_uri: host_cbs.on_open_uri.clone(),
                };
                let card = EditableTableCard::new(block_id, media, col_w, callbacks);
                let slot = wrap_slot(card.widget());
                (slot, None, None, None, None, Some(card))
            }
            PreparedEditBlockData::CodeBlock { code, language } => {
                let card = build_editable_code_block_card(code, language.clone());
                card.widget().add_css_class("hortus-live-block-frame");

                let weak_can = Rc::downgrade(inner);
                let weak_act = Rc::downgrade(inner);
                let weak_key = Rc::downgrade(inner);
                let weak_focus = Rc::downgrade(inner);
                let weak_chg = Rc::downgrade(inner);
                let weak_pre = Rc::downgrade(inner);
                let callbacks = CodeCardCallbacks {
                    can_edit: Rc::new(move || {
                        weak_can
                            .upgrade()
                            .and_then(|i| i.view.upgrade())
                            .is_some_and(|v| v.is_editable())
                    }),
                    on_activate: Rc::new(move |bid, char_off| {
                        if let Some(i) = weak_act.upgrade() {
                            Self::enter_code_block(&i, bid, char_off);
                        }
                    }),
                    on_key: Rc::new(move |bid, act| {
                        weak_key
                            .upgrade()
                            .is_some_and(|i| Self::handle_code_block_key(&i, bid, act))
                    }),
                    on_focus_out: Rc::new(move |bid| {
                        if let Some(i) = weak_focus.upgrade() {
                            Self::handle_code_block_focus_out(&i, bid);
                        }
                    }),
                    on_content_changed: Rc::new(move |bid, lines_changed| {
                        if let Some(i) = weak_chg.upgrade() {
                            Self::handle_code_block_content_changed(&i, bid, lines_changed);
                        }
                    }),
                    on_preedit_ended: Rc::new(move |bid| {
                        if let Some(i) = weak_pre.upgrade() {
                            Self::handle_code_block_preedit_ended(&i, bid);
                        }
                    }),
                };
                let editor = InlineCodeBlockEditor::attach(block_id, card.clone(), callbacks);
                let slot = wrap_slot(card.widget());
                (slot, None, Some(card), Some(editor), None, None)
            }
            PreparedEditBlockData::Embed {
                target,
                heading,
                alias,
                note_path,
                vault_root,
                font_size,
                dark,
                handle,
                core,
                diagram_engine,
                math_service,
                prepared,
            } => {
                let host_link = host_cbs.on_open_link.clone();
                let host_uri = host_cbs.on_open_uri.clone();
                let host_tag = host_cbs.on_open_tag.clone();
                let host_export = host_cbs.on_export_diagram.clone();
                let host_focus_note = host_cbs.on_open_focus_note.clone();
                let embed_cbs = EmbedCallbacks {
                    on_open_note: Rc::new(move |t, h| {
                        if let Some(ref cb) = host_link {
                            cb(t, h);
                        }
                    }),
                    on_open_external: Rc::new(move |u| {
                        if let Some(ref cb) = host_uri {
                            cb(u);
                        }
                    }),
                    on_open_tag: Rc::new(move |tag| {
                        if let Some(ref cb) = host_tag {
                            cb(tag);
                        }
                    }),
                    on_export_diagram: Rc::new(move |kind, meta| {
                        if let Some(ref cb) = host_export {
                            cb(kind, meta);
                        }
                    }),
                    on_open_focus: Rc::new(move |target_note, ord| {
                        if let Some(ref cb) = host_focus_note {
                            cb(target_note, ord);
                        }
                    }),
                };
                let embed_req = EmbedRequest {
                    source_path: note_path.clone(),
                    target: target.clone(),
                    heading: heading.clone(),
                    alias: alias.clone(),
                    ancestors: vec![note_path.clone()],
                    width: f64::from(col_w),
                    font_size: *font_size,
                    dark: *dark,
                    vault_root: vault_root.clone(),
                    handle: Arc::clone(handle),
                    core: Arc::clone(core),
                    diagram_engine: Arc::clone(diagram_engine),
                    math_service: Arc::clone(math_service),
                };
                let card = build_embed_card(
                    embed_req,
                    Some(prepared.clone()),
                    embed_cbs,
                    make_embed_body_builder(),
                );
                // 双击嵌入卡片空白/正文区展开 `![[...]]` 源码（保留单击标题跳转、卡片内双链与滚动透传）
                attach_double_click_to_edit(card.widget(), Rc::downgrade(inner), block_id);
                card.widget().add_css_class("hortus-live-block-frame");
                let slot = wrap_slot(card.widget());
                (slot, None, None, None, Some(card), None)
            }
        }
    }

    fn apply_fold_tags_on_range(
        buffer: &gtk4::TextBuffer,
        hidden: Option<&gtk4::TextTag>,
        masked: Option<&gtk4::TextTag>,
        collapsed_line: &gtk4::TextTag,
        first_line: usize,
        last_line: usize,
    ) {
        let total_lines = buffer.line_count().max(1) as usize;
        let f0 = first_line.min(total_lines - 1);
        let f1 = last_line.min(total_lines - 1).max(f0);
        let Some(range_start) = buffer.iter_at_line(f0 as i32) else {
            return;
        };
        let Some(mut range_end_incl_nl) = buffer.iter_at_line(f1 as i32) else {
            return;
        };
        if !range_end_incl_nl.ends_line() {
            let _ = range_end_incl_nl.forward_to_line_end();
        }
        if !range_end_incl_nl.is_end() && range_end_incl_nl.char() == '\n' {
            let _ = range_end_incl_nl.forward_char();
        }
        if let Some(tag) = hidden {
            buffer.remove_tag(tag, &range_start, &range_end_incl_nl);
        }
        if let Some(tag) = masked {
            buffer.remove_tag(tag, &range_start, &range_end_incl_nl);
        }
        buffer.remove_tag(collapsed_line, &range_start, &range_end_incl_nl);

        // 铁律：严禁对任何 `\n` 或折叠块行挂载 `live_hidden`（`invisible(true)`）。
        // GTK4 4.22.5 的 `gtk_text_layout_get_iter_at_position` 在 `bottom_margin` 命中时会把原始行字节数传给
        // `gtk_text_iter_set_visible_line_index`（GNOME/gtk#8346）；改用 `live_masked`（零 `invisible`）+
        // `live_block_collapsed_line`（`size(1)` + `line_height(0.0)` + 零段距 + 透明段落底色）逐行折叠，
        // 既避免跨行 `GtkTextLineDisplay` 拼接、也避免 `last_line` 挂 `live_block_pad_<px>` 时因原始/可见字节差越界崩溃。
        let Some(mut line_iter) = buffer.iter_at_line(f0 as i32) else {
            return;
        };
        for line_idx in f0..=f1 {
            let mut line_end = line_iter;
            if !line_end.ends_line() {
                let _ = line_end.forward_to_line_end();
            }
            if let Some(tag) = masked
                && line_end.offset() > line_iter.offset()
            {
                buffer.apply_tag(tag, &line_iter, &line_end);
            }
            let mut collapsed_end = line_end;
            if (line_idx < f1 || line_end.offset() == line_iter.offset())
                && !collapsed_end.is_end()
                && collapsed_end.char() == '\n'
            {
                let _ = collapsed_end.forward_char();
            }
            if collapsed_end.offset() > line_iter.offset() {
                buffer.apply_tag(collapsed_line, &line_iter, &collapsed_end);
            }
            if line_idx < f1 && !line_iter.forward_line() {
                break;
            }
        }
    }

    fn clear_block_tags_on_range(
        inner: &Rc<LivePreviewBlocksInner>,
        buffer: &gtk4::TextBuffer,
        first_line: usize,
        last_line: usize,
        pad_px: Option<i32>,
    ) {
        let (collapsed_tag, pad_tag) = {
            let st = inner.state.borrow();
            (
                st.collapsed_line_tag.clone(),
                pad_px.and_then(|px| st.pad_tags.get(&px).cloned()),
            )
        };
        Self::clear_block_tags_on_range_with_tags(
            buffer,
            inner.live_hidden.upgrade().as_ref(),
            inner.live_masked.upgrade().as_ref(),
            collapsed_tag.as_ref(),
            pad_tag.as_ref(),
            first_line,
            last_line,
        );
    }

    fn clear_block_tags_on_range_with_tags(
        buffer: &gtk4::TextBuffer,
        hidden: Option<&gtk4::TextTag>,
        masked: Option<&gtk4::TextTag>,
        collapsed_line: Option<&gtk4::TextTag>,
        pad_tag: Option<&gtk4::TextTag>,
        first_line: usize,
        last_line: usize,
    ) {
        let total_lines = buffer.line_count().max(1) as usize;
        let f0 = first_line.min(total_lines - 1);
        let f1 = last_line.min(total_lines - 1).max(f0);
        let Some(start) = buffer.iter_at_line(f0 as i32) else {
            return;
        };
        let Some(mut end) = buffer.iter_at_line(f1 as i32) else {
            return;
        };
        if !end.ends_line() {
            let _ = end.forward_to_line_end();
        }
        if !end.is_end() && end.char() == '\n' {
            let _ = end.forward_char();
        }
        if let Some(tag) = hidden {
            buffer.remove_tag(tag, &start, &end);
        }
        if let Some(tag) = masked {
            buffer.remove_tag(tag, &start, &end);
        }
        if let Some(tag) = collapsed_line {
            buffer.remove_tag(tag, &start, &end);
        }
        if let Some(tag) = pad_tag {
            buffer.remove_tag(tag, &start, &end);
        }
    }

    fn notify_owned_ranges(inner: &Rc<LivePreviewBlocksInner>, ranges: Vec<(usize, usize)>) {
        let cb = inner.set_owned_ranges_cb.borrow().clone();
        if let Some(cb) = cb {
            cb(ranges);
        }
    }

    fn queue_overlay_draw(inner: &Rc<LivePreviewBlocksInner>) {
        let cb = inner.queue_overlay_draw_cb.borrow().clone();
        if let Some(cb) = cb {
            cb();
        }
    }

    fn queue_floating_bar_reposition(inner: &Rc<LivePreviewBlocksInner>) {
        let bar_visible = inner
            .state
            .borrow()
            .table_action_bar
            .as_ref()
            .is_some_and(TableFloatingActionBar::is_visible);
        if bar_visible && let Some(ov) = inner.edit_overlay.upgrade() {
            ov.queue_allocate();
        }
    }

    fn any_inline_session(inner: &LivePreviewBlocksInner) -> bool {
        inner.state.borrow().inline_session.is_some()
    }

    fn preserve_viewport_inner(inner: &Rc<LivePreviewBlocksInner>) {
        let occupied = inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter(|b| b.folded)
            .map(|b| (b.first_line, b.last_line))
            .collect::<Vec<_>>();
        let anchor = inner.viewport_anchor.borrow().clone();
        anchor.preserve(None, &occupied);
    }

    fn read_buffer_line_slice(
        buffer: &gtk4::TextBuffer,
        first_line: usize,
        last_line: usize,
    ) -> Option<(gtk4::TextIter, gtk4::TextIter, String)> {
        let total = buffer.line_count().max(1) as usize;
        if first_line >= total || last_line >= total || last_line < first_line {
            return None;
        }
        let start = buffer.iter_at_line(first_line as i32)?;
        let mut end = buffer.iter_at_line(last_line as i32)?;
        if !end.ends_line() {
            let _ = end.forward_to_line_end();
        }
        let text = buffer.text(&start, &end, true).to_string();
        Some((start, end, text))
    }

    /// 表格与代码块原位编辑器共用的外层缓冲原子写回事务：
    /// 统一处理旧 pad 清理、外层 undo 回退对齐、封口 GTK 撤销组、`delete`/`insert`、
    /// 重贴折叠标签、重测高度与视口保锚。
    #[allow(clippy::too_many_arguments)]
    fn writeback_folded_block_source(
        inner: &Rc<LivePreviewBlocksInner>,
        buffer: &gtk4::TextBuffer,
        is_table: bool,
        block_id: u64,
        first_line: usize,
        last_line: usize,
        serialized: &str,
        undo_steps: Option<usize>,
        on_committed: impl FnOnce(&mut BlocksState, usize, u64, bool),
    ) -> FoldedWritebackResult {
        let Some((old_start, old_end, old_slice)) =
            Self::read_buffer_line_slice(buffer, first_line, last_line)
        else {
            return FoldedWritebackResult::Aborted;
        };
        let owns_source = {
            let st = inner.state.borrow();
            st.inline_session
                .as_ref()
                .filter(|s| s.is_table() == is_table)
                .is_some_and(|s| {
                    s.block_id == block_id
                        && s.synced_source == old_slice
                        && !s.anchor_mark.is_deleted()
                        && buffer.iter_at_mark(&s.anchor_mark).line() == first_line as i32
                })
        };
        if !owns_source {
            return FoldedWritebackResult::Aborted;
        }
        if serialized == old_slice {
            return FoldedWritebackResult::Unchanged;
        }

        let set_writing = |st: &mut BlocksState, val: Option<u64>| {
            st.writing_inline_block_id = val;
        };

        Self::preserve_viewport_inner(inner);
        let old_line_count = last_line - first_line + 1;
        let new_line_count = serialized.bytes().filter(|&b| b == b'\n').count() + 1;
        let line_count_changed = new_line_count != old_line_count;

        let insert = buffer.iter_at_mark(&buffer.get_insert());
        let bound = buffer.iter_at_mark(&buffer.selection_bound());
        let saved_insert = (insert < old_start || insert > old_end)
            .then(|| buffer.create_mark(None, &insert, false));
        let saved_bound =
            (bound < old_start || bound > old_end).then(|| buffer.create_mark(None, &bound, false));
        let restore_selection = |new_last_line: usize| {
            let restore = |saved: &Option<gtk4::TextMark>, mark: &gtk4::TextMark| {
                let current = buffer.iter_at_mark(mark);
                if let Some(saved) = saved
                    && (first_line..=new_last_line).contains(&(current.line() as usize))
                {
                    return buffer.iter_at_mark(saved);
                }
                current
            };
            let insert = restore(&saved_insert, &buffer.get_insert());
            let bound = restore(&saved_bound, &buffer.selection_bound());
            if insert != buffer.iter_at_mark(&buffer.get_insert())
                || bound != buffer.iter_at_mark(&buffer.selection_bound())
            {
                buffer.select_range(&insert, &bound);
            }
            for mark in [&saved_insert, &saved_bound].into_iter().flatten() {
                buffer.delete_mark(mark);
            }
        };
        let (old_pad_px, pad_tag_to_remove) = {
            let mut st = inner.state.borrow_mut();
            set_writing(&mut st, Some(block_id));
            let old_pad = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.applied_pad_px);
            let remove_tag = if (line_count_changed || undo_steps.is_some())
                && let Some(px) = old_pad
            {
                if let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id) {
                    blk.applied_pad_px = None;
                }
                st.pad_tags.get(&px).cloned()
            } else {
                None
            };
            (old_pad, remove_tag)
        };
        if let Some(tag) = pad_tag_to_remove {
            apply_or_remove_tag_on_lines(buffer, &tag, first_line, last_line, false);
        }

        // 若本地 Ctrl+Z 退回到空闲同步之前的已同步状态，通过撤销外层对应步数回退，
        // 避免把旧文本当作一笔新编辑重复压入外层撤销栈。
        if let Some(steps) = undo_steps {
            let mut applied_steps = 0;
            while applied_steps < steps && buffer.can_undo() {
                buffer.undo();
                applied_steps += 1;
            }
            let new_last_line = inner
                .state
                .borrow()
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .map_or(first_line + new_line_count - 1, |b| b.last_line);
            if applied_steps != steps
                || Self::read_buffer_line_slice(buffer, first_line, new_last_line)
                    .is_none_or(|(_, _, source)| source != serialized)
            {
                for _ in 0..applied_steps {
                    if !buffer.can_redo() {
                        break;
                    }
                    buffer.redo();
                }
                restore_selection(last_line);
                set_writing(&mut inner.state.borrow_mut(), None);
                Self::reconcile_visibility_inner(inner, true);
                return FoldedWritebackResult::Aborted;
            }
            restore_selection(new_last_line);
            let hidden = inner.live_hidden.upgrade();
            let masked = inner.live_masked.upgrade();
            let collapsed_tag = {
                let mut st = inner.state.borrow_mut();
                set_writing(&mut st, None);
                let outer_gen = st.non_self_edit_gen;
                on_committed(&mut st, new_last_line, outer_gen, true);
                let collapsed_tag =
                    get_or_create_collapsed_line_tag(buffer, &mut st.collapsed_line_tag);
                if let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id) {
                    blk.last_line = new_last_line;
                    blk.folded = true;
                    blk.fingerprint = 0;
                }
                collapsed_tag
            };
            Self::apply_fold_tags_on_range(
                buffer,
                hidden.as_ref(),
                masked.as_ref(),
                &collapsed_tag,
                first_line,
                new_last_line,
            );
            Self::reposition_all_inner(inner);
            return FoldedWritebackResult::Committed;
        }

        // 原子单步原生用户动作写回：支持单步 Ctrl+Z 完整撤销与 Ctrl+Shift+Z 重做；
        // 在写入前封口 GTK4 `GtkTextHistory`（避免紧接 `redo()` 后的程序化改动被合并进上一撤销组）。
        let pause_cursor_reflow = inner.pause_cursor_reflow.borrow().clone();
        if let Some(pause) = &pause_cursor_reflow {
            pause(true);
        }
        seal_gtk_undo_group(buffer);
        let (mut range_start, mut range_end) = (old_start, old_end);
        buffer.begin_user_action();
        buffer.delete(&mut range_start, &mut range_end);
        buffer.insert(&mut range_start, serialized);
        buffer.end_user_action();

        // 写回后将活动会话锚点重新钉在 first_line 起点，确保后续 380ms 刷新精确对齐
        if let Some(anchor_it) = buffer.iter_at_line(first_line as i32) {
            let st = inner.state.borrow();
            if let Some(ref sess) = st.inline_session
                && sess.block_id == block_id
                && !sess.anchor_mark.is_deleted()
            {
                buffer.move_mark(&sess.anchor_mark, &anchor_it);
            }
        }

        let new_last_line = first_line + new_line_count - 1;
        restore_selection(new_last_line);
        let hidden = inner.live_hidden.upgrade();
        let masked = inner.live_masked.upgrade();
        let mut need_reposition = line_count_changed;
        let (collapsed_tag, pad_tag_to_apply, measure_target) = {
            let mut st = inner.state.borrow_mut();
            set_writing(&mut st, None);
            let outer_gen = st.non_self_edit_gen;
            on_committed(&mut st, new_last_line, outer_gen, false);
            let collapsed_tag =
                get_or_create_collapsed_line_tag(buffer, &mut st.collapsed_line_tag);
            let pad_tag = if !line_count_changed && let Some(px) = old_pad_px {
                st.pad_tags.get(&px).cloned()
            } else {
                None
            };
            let col_w = st.last_col_w.max(MIN_COLUMN_WIDTH_PX);
            let measure_target = if let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id)
            {
                blk.last_line = new_last_line;
                blk.folded = true;
                blk.fingerprint = 0;
                blk.slot
                    .as_ref()
                    .map(|slot| (slot.clone(), col_w, blk.last_size.1))
            } else {
                None
            };
            (collapsed_tag, pad_tag, measure_target)
        };
        Self::apply_fold_tags_on_range(
            buffer,
            hidden.as_ref(),
            masked.as_ref(),
            &collapsed_tag,
            first_line,
            new_last_line,
        );
        if let Some(pad_tag) = pad_tag_to_apply {
            apply_or_remove_tag_on_lines(buffer, &pad_tag, new_last_line, new_last_line, true);
        }
        if let Some((slot, col_w, last_h)) = measure_target {
            let measured_h = slot.measure_full_height(col_w);
            if (measured_h - last_h).abs() > 1 {
                need_reposition = true;
            }
        }

        if let Some(pause) = &pause_cursor_reflow {
            pause(false);
        }
        {
            let active = crate::editor::live_preview::current_active_line_range(buffer);
            inner.state.borrow_mut().active_lines = Some(active);
        }
        Self::reconcile_visibility_inner(inner, false);
        if need_reposition {
            Self::reposition_all_inner(inner);
        }
        FoldedWritebackResult::Committed
    }

    fn outside_block_iter(
        inner: &LivePreviewBlocksInner,
        buffer: &gtk4::TextBuffer,
        above: bool,
        first_line: usize,
        last_line: usize,
    ) -> Option<gtk4::TextIter> {
        let st = inner.state.borrow();
        let in_block = |line| {
            st.blocks
                .iter()
                .any(|b| (b.first_line..=b.last_line).contains(&line))
        };
        if above {
            let line = (0..first_line).rev().find(|line| !in_block(*line))?;
            let mut iter = buffer.iter_at_line(line as i32)?;
            if !iter.ends_line() {
                iter.forward_to_line_end();
            }
            Some(iter)
        } else {
            let line =
                (last_line + 1..buffer.line_count() as usize).find(|line| !in_block(*line))?;
            buffer.iter_at_line(line as i32)
        }
    }

    fn place_cursor_outside_block(
        inner: &Rc<LivePreviewBlocksInner>,
        above: bool,
        first_line: usize,
        last_line: usize,
    ) {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        if let Some(iter) = Self::outside_block_iter(inner, &buffer, above, first_line, last_line) {
            buffer.place_cursor(&iter);
            view.grab_focus();
        }
    }

    fn inline_exit_iter(
        inner: &LivePreviewBlocksInner,
        buffer: &gtk4::TextBuffer,
        first: usize,
        last: usize,
    ) -> Option<gtk4::TextIter> {
        let next = Self::outside_block_iter(inner, buffer, false, first, last);
        if let Some(iter) = next
            && iter.ends_line()
            && let Some(following) =
                Self::outside_block_iter(inner, buffer, false, first, iter.line() as usize)
            && following.line() == iter.line() + 1
            && !following.ends_line()
        {
            return Some(following);
        }
        next.or_else(|| Self::outside_block_iter(inner, buffer, true, first, last))
    }

    fn preserve_inline_height_change(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        let first = inner
            .state
            .borrow()
            .blocks
            .iter()
            .find(|block| block.id == block_id)
            .map(|block| block.first_line);
        if let Some(line) = first
            && let Some(iter) = buffer.iter_at_line(line as i32)
        {
            let anchor = inner.viewport_anchor.borrow().clone();
            // 重新锚定到块顶，避免复用指向块后方的旧锚点而被下方行高增长带偏滚动位置。
            anchor.cancel();
            anchor.preserve_block_top(&view, &iter);
        }
    }

    fn preserve_inline_exit(inner: &Rc<LivePreviewBlocksInner>, first: usize, last: usize) {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        if let Some(iter) = Self::inline_exit_iter(inner, &buffer, first, last) {
            let rect = view.iter_location(&iter);
            let visible = view.visible_rect();
            if rect.y() >= visible.y() && rect.y() < visible.y() + visible.height() {
                inner.viewport_anchor.borrow().preserve_iter(&view, &iter);
            }
        }
    }

    fn focus_after_inline_close(inner: &Rc<LivePreviewBlocksInner>, first: usize, last: usize) {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        let iter = Self::inline_exit_iter(inner, &buffer, first, last)
            .or_else(|| Self::read_buffer_line_slice(&buffer, first, last).map(|(_, end, _)| end));
        if let Some(iter) = iter {
            buffer.place_cursor(&iter);
            view.grab_focus();
            inner.viewport_anchor.borrow().apply();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FoldedWritebackResult {
    Unchanged,
    Committed,
    Aborted,
}

fn estimate_block_height(item: &PreparedEditBlock) -> i32 {
    match &item.data {
        PreparedEditBlockData::Frontmatter { fields } => 40 + (fields.len().min(6) as i32 * 22),
        PreparedEditBlockData::Mermaid { .. } => 260,
        PreparedEditBlockData::DisplayMath { .. } => 84,
        PreparedEditBlockData::Image { .. } => 240,
        PreparedEditBlockData::Table { media } => {
            (media.block.rows.min(36) as i32 * 38 + 44).clamp(72, 1400)
        }
        PreparedEditBlockData::CodeBlock { code, .. } => {
            (code.lines().count().clamp(1, 24) as i32 * 20 + 44).clamp(64, 520)
        }
        PreparedEditBlockData::Embed { .. } => 180,
    }
}

/// 通过一次空内容用户动作内触发 `place_cursor`，封口 GTK4 `GtkTextHistory` 在 `redo()` 后残留的未封口分组，
/// 确保下一次表格原子写回独立入栈且支持单步撤销，同时不移动光标也不增加多余撤销步。
fn seal_gtk_undo_group(buffer: &gtk4::TextBuffer) {
    let cursor = buffer.iter_at_mark(&buffer.get_insert());
    let bound = buffer.iter_at_mark(&buffer.selection_bound());
    buffer.begin_user_action();
    buffer.select_range(&cursor, &bound);
    buffer.end_user_action();
}

fn measure_blank_line_height(
    view: &gtk4::TextView,
    buffer: &gtk4::TextBuffer,
    blank_tag: Option<&gtk4::TextTag>,
    line_idx: usize,
) -> Option<i32> {
    let it = buffer.iter_at_line(line_idx as i32)?;
    let mut end = it;
    if !end.ends_line() {
        let _ = end.forward_to_line_end();
    }
    let text = buffer.text(&it, &end, true);
    if !text.trim().is_empty() {
        return None;
    }
    let has_blank = blank_tag.is_some_and(|t| it.has_tag(t));
    if !has_blank && end.offset() == it.offset() && end.is_end() {
        return None;
    }
    let (_, h) = view.line_yrange(&it);
    Some(h.max(0))
}

fn attach_single_click_to_edit(
    widget: &impl IsA<gtk4::Widget>,
    weak: Weak<LivePreviewBlocksInner>,
    block_id: u64,
) {
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Bubble);
    click.connect_pressed(move |gesture, n_press, _, _| {
        if n_press != 1 {
            return;
        }
        if let Some(inner) = weak.upgrade() {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            LivePreviewBlocksController::enter_block_source_inner(&inner, block_id, None);
        }
    });
    widget.add_controller(click);
}

fn attach_double_click_to_edit(
    widget: &impl IsA<gtk4::Widget>,
    weak: Weak<LivePreviewBlocksInner>,
    block_id: u64,
) {
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak_widget = widget.downgrade();
    click.connect_pressed(move |gesture, n_press, x, y| {
        if n_press != 2
            || gesture.current_event_state().intersects(
                gtk4::gdk::ModifierType::CONTROL_MASK
                    | gtk4::gdk::ModifierType::ALT_MASK
                    | gtk4::gdk::ModifierType::SHIFT_MASK
                    | gtk4::gdk::ModifierType::SUPER_MASK
                    | gtk4::gdk::ModifierType::META_MASK,
            )
        {
            return;
        }
        if let Some(w) = weak_widget.upgrade()
            && let Some(picked) = w.pick(x, y, gtk4::PickFlags::DEFAULT)
        {
            // 不拦截工具按钮上的点击（专注/导出/打开笔记等）
            if picked.ancestor(gtk4::Button::static_type()).is_some()
                || picked.ancestor(gtk4::MenuButton::static_type()).is_some()
            {
                return;
            }
        }
        if let Some(inner) = weak.upgrade() {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            LivePreviewBlocksController::enter_block_source_inner(&inner, block_id, None);
        }
    });
    widget.add_controller(click);
}

pub(super) fn delete_mark_if_valid(buffer: &gtk4::TextBuffer, mark: &gtk4::TextMark) {
    if !mark.is_deleted() {
        buffer.delete_mark(mark);
    }
}

/// 按稳定源身份（GTK TextMark 实时锚点行 > 源指纹+同类序号 > 锚点区间最近距离）
/// 在新 `payload.blocks` 中为活动表格或代码块选择唯一最佳匹配项（B-CB6）。
#[allow(clippy::too_many_arguments)]
fn select_stable_active_block_match(
    blocks: &[PreparedEditBlock],
    total_lines: usize,
    kind: EditBlockKind,
    anchor_line: usize,
    sess_first: usize,
    sess_last: usize,
    source_fingerprint: u64,
    same_kind_ordinal: usize,
) -> Option<usize> {
    let mut best: Option<(u8, usize, usize, usize)> = None;
    let mut kind_idx = 0usize;
    for (idx, item) in blocks.iter().enumerate() {
        if item.kind != kind {
            continue;
        }
        let cur_ord = kind_idx;
        kind_idx += 1;
        if item.first_line >= total_lines || item.last_line >= total_lines {
            continue;
        }
        let dist = item.first_line.abs_diff(anchor_line);
        let ord_diff = cur_ord.abs_diff(same_kind_ordinal);
        let tier = if item.first_line == anchor_line {
            Some(0u8)
        } else if item.fingerprint == source_fingerprint {
            Some(1u8)
        } else if anchor_line >= item.first_line && anchor_line <= item.last_line {
            Some(2u8)
        } else if item.first_line == sess_first
            || (cur_ord == same_kind_ordinal
                && item.first_line <= sess_last
                && item.last_line >= sess_first)
        {
            Some(3u8)
        } else {
            None
        };
        if let Some(t) = tier {
            let key = (t, dist, ord_diff, idx);
            if best.is_none_or(|b| key < b) {
                best = Some(key);
            }
        }
    }
    best.map(|(_, _, _, idx)| idx)
}

fn block_viewport_height(height: i32) -> i32 {
    if height > 0 { (height - 8).max(1) } else { 0 }
}

fn inner_column_width(inner: &LivePreviewBlocksInner, view: &gtk4::TextView) -> i32 {
    let (content, fallback) = {
        let state = inner.state.borrow();
        (state.content_w, state.last_col_w.max(MIN_COLUMN_WIDTH_PX))
    };
    if content > 0 {
        content
    } else {
        crate::platform::viewport::edit_column_width(view, fallback)
    }
}

fn compute_effective_column_width(view: &gtk4::TextView, fallback: f64) -> i32 {
    crate::platform::viewport::edit_column_width(view, fallback.round() as i32)
}

fn is_child_of_view(view: &gtk4::TextView, slot: &LiveBlockSlot) -> bool {
    slot.parent().is_some() && slot.is_ancestor(view)
}

fn close_and_unparent_popover(pop: &gtk4::Popover) {
    pop.popdown();
    if pop.parent().is_some() {
        pop.unparent();
    }
}

fn find_overlay_container(view: &gtk4::TextView, slot: &LiveBlockSlot) -> Option<gtk4::Widget> {
    let view_widget: &gtk4::Widget = view.upcast_ref();
    let parent = slot.parent()?;
    (parent.parent().as_ref() == Some(view_widget) && parent.type_().name() == "GtkTextViewChild")
        .then_some(parent)
}

/// 彻底卸载 `GtkTextView::add_overlay` 内部的 `GtkTextViewChild` 覆盖层容器：
/// GTK4 4.22 中 `gtk_text_view_remove(view, overlay_child)` 对直接子块会告警不移除，
/// 传入其内部容器 `GtkTextViewChild` 会由 GTK 原生完整触发 `gtk_text_view_child_dispose` 零告警清理全部覆盖控件。
fn detach_overlay_slots(
    view: &gtk4::TextView,
    block_slots: &[LiveBlockSlot],
    mut free_slots: Vec<LiveBlockSlot>,
) {
    let overlay_parent = block_slots
        .iter()
        .find_map(|s| find_overlay_container(view, s))
        .or_else(|| {
            free_slots
                .iter()
                .find_map(|s| find_overlay_container(view, s))
        });
    if let Some(parent) = overlay_parent {
        view.remove(&parent);
        drop(parent);
    }
    for slot in block_slots {
        if slot.parent().is_some() {
            slot.unparent();
        }
    }
    for slot in free_slots.drain(..) {
        slot.clear_child();
        if slot.parent().is_some() {
            slot.unparent();
        }
    }
}

fn detach_overlay_container(
    view: &gtk4::TextView,
    blocks: &mut [ManagedBlock],
    free_slots: &mut Vec<LiveBlockSlot>,
) {
    let overlay_parent = blocks
        .iter()
        .find_map(|b| {
            b.slot
                .as_ref()
                .and_then(|s| find_overlay_container(view, s))
        })
        .or_else(|| {
            free_slots
                .iter()
                .find_map(|s| find_overlay_container(view, s))
        });
    if let Some(parent) = overlay_parent {
        view.remove(&parent);
        drop(parent);
    }
    for blk in blocks.iter_mut() {
        if let Some(ref slot) = blk.slot
            && slot.parent().is_some()
        {
            slot.unparent();
        }
        blk.mounted = false;
        blk.last_pos = None;
    }
    for slot in free_slots.drain(..) {
        slot.clear_child();
        if slot.parent().is_some() {
            slot.unparent();
        }
    }
}

fn apply_or_remove_tag_on_lines(
    buffer: &gtk4::TextBuffer,
    tag: &gtk4::TextTag,
    first_line: usize,
    last_line: usize,
    apply: bool,
) {
    let total_lines = buffer.line_count().max(1) as usize;
    let f0 = first_line.min(total_lines - 1);
    let f1 = last_line.min(total_lines - 1).max(f0);
    let Some(start) = buffer.iter_at_line(f0 as i32) else {
        return;
    };
    let Some(mut end) = buffer.iter_at_line(f1 as i32) else {
        return;
    };
    if !end.ends_line() {
        let _ = end.forward_to_line_end();
    }
    if end.offset() == start.offset() && !end.is_end() {
        let _ = end.forward_char();
    }
    if apply {
        buffer.apply_tag(tag, &start, &end);
    } else {
        buffer.remove_tag(tag, &start, &end);
    }
}

fn get_or_create_collapsed_line_tag(
    buffer: &gtk4::TextBuffer,
    slot: &mut Option<gtk4::TextTag>,
) -> gtk4::TextTag {
    if let Some(existing) = slot.as_ref() {
        return existing.clone();
    }
    const NAME: &str = "live_block_collapsed_line";
    let table = buffer.tag_table();
    let tag = if let Some(found) = table.lookup(NAME) {
        found
    } else {
        // 严守 F03：仅压缩折叠块源码行高并清除 codeblock 段落底色，严禁设置 left_margin / right_margin；
        // 字号取 64（1/16 pt）：既维持 0px 折叠行盒高度不引起长文 pad 漂移，又避免 1/1024 pt 在位图 Emoji 回退下触发 Pango 临界告警。
        // 优先级低于 live_block_pad_<px> 与 find_match，使 last_line 上的 pad 补偿标签可准确覆盖 pixels_below_lines。
        let transparent = crate::platform::style::TRANSPARENT_RGBA;
        let created = gtk4::TextTag::builder()
            .name(NAME)
            .size(64)
            .line_height(0.0)
            .pixels_above_lines(0)
            .pixels_below_lines(0)
            .pixels_inside_wrap(0)
            .paragraph_background_rgba(&transparent)
            .build();
        table.add(&created);
        if let Some(find_match) = table.lookup("find_match") {
            let p = find_match.priority();
            if p > 1 {
                created.set_priority(p - 2);
            } else if p > 0 {
                created.set_priority(p - 1);
            }
        }
        created
    };
    *slot = Some(tag.clone());
    tag
}

fn get_or_create_pad_tag(
    buffer: &gtk4::TextBuffer,
    pool: &mut HashMap<i32, gtk4::TextTag>,
    pad_px: i32,
) -> gtk4::TextTag {
    if let Some(existing) = pool.get(&pad_px) {
        return existing.clone();
    }
    let name = format!("live_block_pad_{pad_px}");
    let table = buffer.tag_table();
    let tag = if let Some(found) = table.lookup(&name) {
        found
    } else {
        // 仅设置 pixels_below_lines 与透明段落底色（覆盖 codeblock 底色避免圆角外露出灰框），
        // 严禁设置 left_margin / right_margin（严格守住 F03）。
        let transparent = crate::platform::style::TRANSPARENT_RGBA;
        let created = gtk4::TextTag::builder()
            .name(&name)
            .pixels_below_lines(pad_px)
            .paragraph_background_rgba(&transparent)
            .build();
        table.add(&created);
        if let Some(find_match) = table.lookup("find_match") {
            let p = find_match.priority();
            if p > 0 {
                created.set_priority(p - 1);
            }
        }
        created
    };
    pool.insert(pad_px, tag.clone());
    tag
}

fn prune_unused_pad_tags(
    buffer: &gtk4::TextBuffer,
    pool: &mut HashMap<i32, gtk4::TextTag>,
    in_use: &HashSet<i32>,
) {
    if pool.len() <= MAX_PAD_TAG_POOL {
        return;
    }
    let table = buffer.tag_table();
    let stale_keys: Vec<i32> = pool
        .keys()
        .copied()
        .filter(|px| !in_use.contains(px))
        .collect();
    for px in stale_keys {
        if pool.len() <= MAX_PAD_TAG_POOL {
            break;
        }
        if let Some(tag) = pool.remove(&px)
            && let Some(name) = tag.name()
            && table.lookup(name.as_str()).is_some()
        {
            table.remove(&tag);
        }
    }
}
