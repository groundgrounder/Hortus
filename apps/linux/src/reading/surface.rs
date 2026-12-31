// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 分段块级 Reading View 表面组装：合并连续文本段（随 `HortusReadingViewport` 统一居中列宽）+ 原生块级控件，
//! 支持原地宽度重排（零销毁重建）、精准跨段滚动锚点与双链坐标命中。

use crate::core::Utf16Mapper;
use crate::platform::callout::{self, CalloutKind};
use crate::platform::list_markers::{
    self, InlineCodePillBounds, ListMarkerColors, draw_inline_code_pill, draw_task_checkbox,
    draw_unordered_bullet,
};
use crate::platform::source_styles::MASK_CALLOUT_BLOCK;
use crate::platform::style::{
    MaskTagSet, ThemeContext, apply_mask_tags_cached, create_reading_tag_table_for_font,
};
use crate::platform::typography::{
    BLOCK_CARD_SPACING_PX, ListMarkerKind, MonotonicListStack, PAGE_BOTTOM_MARGIN_PX,
    PAGE_TOP_MARGIN_PX, bullet_slot_letter_spacing_pango, h1_rule_alpha, h1_rule_y,
    measure_prefix_width_px_with_spacing, reading_list_layout_metrics, sync_first_line_no_top_pad,
    unified_list_above_px, unified_prose_above_px, unordered_bullet_for_depth,
};
#[cfg(feature = "automation")]
use crate::reading::assemble::compute_stats;
use crate::reading::assemble::{
    AssembledSegment, DisplaySourceSpan, DisplaySpanKind, InlineAnchor, LinkAction, LinkSpan,
    ReadingCalloutMeta, TextSegmentData, assemble_reading_segments,
    assemble_reading_segments_with_source_mapper, convert_embed_to_model, make_diagram_callbacks,
};
#[cfg(feature = "automation")]
use crate::reading::prepare::NoteReadingStats;
use crate::reading::prepare::{PreparedInlineMarkdown, PreparedReadingNote};
use crate::render::code_block::CodeBlockCard;
use crate::render::diagram::RenderedDiagram;
use crate::render::diagram_card::{DiagramCard, build_diagram_card};
use crate::render::embed::{
    EmbedBodyBuilder, EmbedBodyResult, EmbedCallbacks, EmbedCard, EmbedInteractiveCheck,
    EmbedRequest, PreparedEmbed,
};
use crate::render::math::{MathRenderService, PreparedMathBlock};
use crate::render::math_widgets::DisplayMathBlock;
use crate::render::media::{ImageBlock, PreparedMedia, TableBlock};
use crate::window::reading_dblclick::{
    ReadingDoubleClickRequest, ReadingDoubleClickTarget, map_display_char_to_source_byte,
};
use gtk4::gdk;
use gtk4::gio;
use gtk4::graphene;
use gtk4::pango;
use gtk4::prelude::*;
use hortus_ffi::{
    DiagramEngine, EmbedContentInfo, KnowledgeMarkupInfo, VaultHandle, WorkspaceCore,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone)]
pub struct ReadingEnv {
    pub note_path: String,
    pub shared_note_path: Rc<RefCell<String>>,
    pub vault_root: String,
    pub core: Arc<WorkspaceCore>,
    pub handle: Option<Arc<VaultHandle>>,
    pub diagram_engine: Arc<DiagramEngine>,
    pub math_service: Arc<MathRenderService>,
    pub font_size: f64,
    pub content_width: f64,
    pub ancestors: Vec<String>,
    pub parent_window: Option<gtk4::Window>,
    pub scrolled: Option<gtk4::ScrolledWindow>,
    pub callbacks: EmbedCallbacks,
    /// 非嵌入阅读表面全元素双击路由回调（嵌入子表面固定为 `None` 以防误用子笔记字节偏移）。
    pub on_double_click: Option<Rc<dyn Fn(ReadingDoubleClickRequest)>>,
    /// 阅读视图内点击 `#标签` 时切到标签面板并筛选。
    pub on_open_tag: Rc<dyn Fn(String)>,
}

#[derive(Clone)]
struct ReadingDoubleClickCtx {
    shared_note_path: Rc<RefCell<String>>,
    reading_revision: u64,
    surface_id: u64,
    scrolled: gtk4::glib::WeakRef<gtk4::ScrolledWindow>,
    on_double_click: Rc<dyn Fn(ReadingDoubleClickRequest)>,
}

impl ReadingDoubleClickCtx {
    fn emit(
        &self,
        source_byte_start: u64,
        source_byte_end: u64,
        viewport_offset_y: f64,
        target: ReadingDoubleClickTarget,
    ) {
        let note_path = self.shared_note_path.borrow().clone();
        (self.on_double_click)(ReadingDoubleClickRequest {
            note_path,
            reading_revision: self.reading_revision,
            surface_id: self.surface_id,
            source_byte_start,
            source_byte_end,
            viewport_offset_y,
            target,
        });
    }

    fn measure_viewport_y(&self, widget: &gtk4::Widget, x: f64, y: f64) -> f64 {
        let Some(scrolled) = self.scrolled.upgrade() else {
            return 0.0;
        };
        widget
            .compute_point(&scrolled, &graphene::Point::new(x as f32, y as f32))
            .map_or(0.0, |pt| f64::from(pt.y()))
    }

    fn measure_source_block_viewport_y(&self, widget: &gtk4::Widget, click_y: f64) -> f64 {
        let top_y = self.measure_viewport_y(widget, 0.0, 0.0);
        if top_y >= 0.0 {
            top_y
        } else {
            let Some(scrolled) = self.scrolled.upgrade() else {
                return 0.0;
            };
            let page_h = scrolled.vadjustment().page_size().max(240.0);
            self.measure_viewport_y(widget, 0.0, click_y)
                .clamp(16.0, (page_h - 48.0).max(16.0))
        }
    }
}

/// 归属于 `ReadingSurfaceHandle` 的双击目标生存期槽：
/// 让图表/内嵌卡片的 `GestureClick` 闭包仅持有 `Weak`，防止 GObject ↔ 闭包强引用环。
#[derive(Default)]
struct DoubleClickTargets {
    diagrams: Vec<Rc<DiagramCard>>,
    embeds: Vec<Rc<EmbedCard>>,
}

fn has_no_dblclick_modifiers(gesture: &gtk4::GestureClick) -> bool {
    !gesture.current_event_state().intersects(
        gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::SUPER_MASK
            | gdk::ModifierType::META_MASK,
    )
}

fn is_chrome_widget(widget: &gtk4::Widget) -> bool {
    widget.ancestor(gtk4::Button::static_type()).is_some()
        || widget.ancestor(gtk4::MenuButton::static_type()).is_some()
        || widget.ancestor(gtk4::Popover::static_type()).is_some()
        || widget.ancestor(gtk4::Scrollbar::static_type()).is_some()
}

#[derive(Clone)]
struct ReadingListLineMeta {
    line_idx: i32,
    depth: usize,
    quote_extra: i32,
    marker_text: String,
    marker_char_offset: i32,
    kind: ListMarkerKind,
    is_reading_symbol: bool,
}

#[derive(Clone)]
struct ReadingListLayoutState {
    font_size: f64,
    embedded: bool,
    is_first_segment: bool,
    last_avail_w: Rc<std::cell::Cell<i32>>,
    lines: Rc<Vec<ReadingListLineMeta>>,
    applied_tags: Rc<RefCell<Vec<gtk4::TextTag>>>,
}

#[derive(Clone)]
pub struct TextSegment {
    pub view: gtk4::TextView,
    pub buffer: gtk4::TextBuffer,
    pub source_anchors: Vec<(u64, i32)>,
    pub source_start: u64,
    pub source_end: u64,
    #[cfg_attr(not(feature = "automation"), allow(dead_code))]
    pub link_spans: Rc<Vec<LinkSpan>>,
    #[cfg_attr(not(feature = "automation"), allow(dead_code))]
    pub link_dispatcher: Option<Rc<LinkDispatcher>>,
    list_layout: Option<ReadingListLayoutState>,
}

#[derive(Clone)]
pub enum ReadingSegment {
    Text(TextSegment),
    Diagram {
        card: DiagramCard,
        source_start: u64,
        source_end: u64,
    },
    Table {
        table: TableBlock,
        source_start: u64,
        source_end: u64,
    },
    Image {
        image: ImageBlock,
        source_start: u64,
        source_end: u64,
    },
    DisplayMath {
        math: DisplayMathBlock,
        source_start: u64,
        source_end: u64,
    },
    Embed {
        embed: EmbedCard,
        source_start: u64,
        source_end: u64,
    },
    CodeBlock {
        card: CodeBlockCard,
        source_start: u64,
        source_end: u64,
    },
    Hr {
        root: gtk4::Box,
        separator: gtk4::Separator,
        source_start: u64,
        source_end: u64,
    },
}

impl ReadingSegment {
    fn widget(&self) -> &gtk4::Widget {
        match self {
            Self::Text(seg) => seg.view.upcast_ref(),
            Self::Diagram { card, .. } => card.widget(),
            Self::Table { table, .. } => table.widget(),
            Self::Image { image, .. } => image.widget(),
            Self::DisplayMath { math, .. } => math.widget(),
            Self::Embed { embed, .. } => embed.widget(),
            Self::CodeBlock { card, .. } => card.widget(),
            Self::Hr { root, .. } => root.upcast_ref(),
        }
    }

    fn source_start(&self) -> u64 {
        match self {
            Self::Text(seg) => seg.source_start,
            Self::Diagram { source_start, .. }
            | Self::Table { source_start, .. }
            | Self::Image { source_start, .. }
            | Self::DisplayMath { source_start, .. }
            | Self::Embed { source_start, .. }
            | Self::CodeBlock { source_start, .. }
            | Self::Hr { source_start, .. } => *source_start,
        }
    }

    fn source_end(&self) -> u64 {
        match self {
            Self::Text(seg) => seg.source_end,
            Self::Diagram { source_end, .. }
            | Self::Table { source_end, .. }
            | Self::Image { source_end, .. }
            | Self::DisplayMath { source_end, .. }
            | Self::Embed { source_end, .. }
            | Self::CodeBlock { source_end, .. }
            | Self::Hr { source_end, .. } => *source_end,
        }
    }

    fn apply_theme(&self, ctx: ThemeContext) {
        match self {
            Self::CodeBlock { card, .. } => {
                card.apply_theme(ctx);
                crate::platform::style::apply_tag_table_theme_with(
                    &card.buffer().tag_table(),
                    ctx.is_dark,
                    ctx.accent,
                    ctx.high_contrast,
                );
                card.text_view().queue_draw();
            }
            Self::Text(t) => {
                crate::platform::style::apply_tag_table_theme_with(
                    &t.buffer.tag_table(),
                    ctx.is_dark,
                    ctx.accent,
                    ctx.high_contrast,
                );
                queue_draw_widget_tree(t.view.upcast_ref());
                if let Some(parent) = t.view.parent() {
                    parent.queue_draw();
                }
            }
            Self::Table { table, .. } => {
                table.apply_theme(ctx);
                queue_draw_widget_tree(table.widget());
            }
            Self::DisplayMath { math, .. } => {
                queue_draw_widget_tree(math.widget());
            }
            Self::Image { image, .. } => {
                image.widget().queue_draw();
            }
            Self::Hr { separator, .. } => {
                if ctx.high_contrast {
                    separator.add_css_class("hortus-reading-hr-hc");
                } else {
                    separator.remove_css_class("hortus-reading-hr-hc");
                }
            }
            Self::Embed { embed, .. } => embed.apply_theme(ctx),
            Self::Diagram { card, .. } => {
                queue_draw_widget_tree(card.widget());
            }
        }
    }

    fn apply_code_font(&self, family: &str) {
        match self {
            Self::Text(t) => {
                crate::platform::style::apply_tag_table_monospace_family(
                    &t.buffer.tag_table(),
                    family,
                );
                t.view.queue_draw();
                if let Some(parent) = t.view.parent() {
                    parent.queue_draw();
                }
            }
            Self::Table { table, .. } => table.apply_code_font(family),
            Self::Embed { embed, .. } => embed.apply_code_font(family),
            // CodeBlockCard 字体家族由 CSS `.hortus-code-view` 统一驱动，其标签表无 `"code"` 标签，无需空转遍历。
            _ => {}
        }
    }

    fn relayout_to_width(&self, avail_w: f64, rounded_w: i32) {
        match self {
            Self::Text(t) => {
                if let Some(ref layout) = t.list_layout
                    && (rounded_w - layout.last_avail_w.get()).abs() >= 4
                {
                    apply_reading_list_layout(&t.view, &t.buffer, layout, avail_w);
                }
            }
            Self::Diagram { card, .. } => card.relayout_to_width(avail_w),
            Self::Embed { embed, .. } => embed.relayout_to_width(avail_w),
            Self::Table { table, .. } => table.relayout_to_width(avail_w),
            _ => {}
        }
    }
}

const READING_LAZY_SEGMENT_THRESHOLD: usize = 24;
const READING_LAZY_INITIAL_SEGMENTS: usize = 16;

struct LazySegmentSlot {
    source_start: u64,
    source_end: u64,
    placeholder: Option<gtk4::Box>,
    pending: Option<AssembledSegment>,
    mounted: Option<ReadingSegment>,
}

struct LazyReadingState {
    content_box: gtk4::Box,
    env: ReadingEnv,
    dblclick_ctx: Option<ReadingDoubleClickCtx>,
    text_resize: TextResizeCoalescer,
    double_click_targets: Rc<RefCell<DoubleClickTargets>>,
    slots: RefCell<Vec<LazySegmentSlot>>,
    last_theme: std::cell::Cell<Option<ThemeContext>>,
    last_code_font: RefCell<Option<String>>,
    last_avail_w: std::cell::Cell<Option<f64>>,
    pending_scroll_materialize: std::cell::Cell<bool>,
    scroll_handler: RefCell<Option<(gtk4::Adjustment, gtk4::glib::SignalHandlerId)>>,
}

impl LazyReadingState {
    fn materialize_index(&self, idx: usize) -> Option<ReadingSegment> {
        let (pending, placeholder, is_first) = {
            let mut slots = self.slots.borrow_mut();
            let slot = slots.get_mut(idx)?;
            if let Some(ref seg) = slot.mounted {
                return Some(seg.clone());
            }
            (slot.pending.take()?, slot.placeholder.take(), idx == 0)
        };
        let (new_widget, mounted) = mount_single_segment(
            &self.content_box,
            pending,
            is_first,
            &self.env,
            false,
            self.dblclick_ctx.as_ref(),
            &self.text_resize,
            Some(&self.double_click_targets),
        );
        if let Some(ph) = placeholder {
            let prev = ph.prev_sibling();
            self.content_box
                .insert_child_after(&new_widget, prev.as_ref());
            self.content_box.remove(&ph);
        } else {
            self.content_box.append(&new_widget);
        }
        if let Some(theme) = self.last_theme.get() {
            mounted.apply_theme(theme);
        }
        if let Some(ref fam) = *self.last_code_font.borrow() {
            mounted.apply_code_font(fam);
        }
        if let Some(w) = self.last_avail_w.get() {
            mounted.relayout_to_width(w, w.round().max(120.0) as i32);
        }
        if let Some(slot) = self.slots.borrow_mut().get_mut(idx) {
            slot.mounted = Some(mounted.clone());
        }
        Some(mounted)
    }

    fn materialize_for_viewport(&self, top_y: f64, viewport_h: f64) {
        let overscan = viewport_h.max(320.0);
        let lo_y = (top_y - overscan).max(0.0);
        let hi_y = top_y + viewport_h.max(240.0) + overscan;
        let to_mount: Vec<usize> = {
            let slots = self.slots.borrow();
            let mut y = f64::from(self.content_box.margin_top());
            let spacing = f64::from(self.content_box.spacing());
            let mut indices = Vec::new();
            for (idx, slot) in slots.iter().enumerate() {
                let h = if let Some(ref ph) = slot.placeholder {
                    f64::from(ph.height().max(ph.height_request()).max(48))
                } else if let Some(ref m) = slot.mounted {
                    f64::from(m.widget().height().max(32))
                } else {
                    120.0
                };
                if y + h >= lo_y && y <= hi_y && slot.pending.is_some() {
                    indices.push(idx);
                }
                y += h + spacing;
            }
            indices
        };
        for idx in to_mount {
            let _ = self.materialize_index(idx);
        }
    }

    fn materialize_for_source_utf16(&self, target_utf16: u64) {
        let idx_opt = {
            let slots = self.slots.borrow();
            slots
                .iter()
                .position(|s| target_utf16 <= s.source_end)
                .or_else(|| slots.len().checked_sub(1))
        };
        if let Some(idx) = idx_opt {
            let start = idx.saturating_sub(2);
            let end = (idx + 4).min(self.slots.borrow().len());
            for i in start..end {
                let _ = self.materialize_index(i);
            }
        }
    }

    #[cfg(test)]
    fn mounted_count(&self) -> usize {
        self.slots
            .borrow()
            .iter()
            .filter(|s| s.mounted.is_some())
            .count()
    }

    #[cfg(test)]
    fn total_count(&self) -> usize {
        self.slots.borrow().len()
    }
}

fn estimate_segment_height_px(seg: &AssembledSegment) -> i32 {
    match seg {
        AssembledSegment::Text(data) => {
            let lines = data.text.lines().count().max(1);
            (lines * 24).clamp(48, 2400) as i32
        }
        AssembledSegment::Table { .. } => 280,
        AssembledSegment::Diagram { .. } => 260,
        AssembledSegment::CodeBlock { .. } => 180,
        AssembledSegment::DisplayMath { .. } => 72,
        AssembledSegment::Image { .. } => 220,
        AssembledSegment::Embed { .. } => 200,
        AssembledSegment::Hr { .. } => 24,
    }
}

fn assembled_source_bounds(seg: &AssembledSegment) -> (u64, u64) {
    match seg {
        AssembledSegment::Text(data) => (data.source_start, data.source_end),
        AssembledSegment::Diagram {
            source_start,
            source_end,
            ..
        }
        | AssembledSegment::Table {
            source_start,
            source_end,
            ..
        }
        | AssembledSegment::Image {
            source_start,
            source_end,
            ..
        }
        | AssembledSegment::DisplayMath {
            source_start,
            source_end,
            ..
        }
        | AssembledSegment::Embed {
            source_start,
            source_end,
            ..
        }
        | AssembledSegment::CodeBlock {
            source_start,
            source_end,
            ..
        }
        | AssembledSegment::Hr {
            source_start,
            source_end,
            ..
        } => (*source_start, *source_end),
    }
}

static NEXT_SURFACE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn alloc_surface_id() -> u64 {
    NEXT_SURFACE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

const TEXT_RESIZE_RETRY_LIMIT: u8 = 3;
const TEXT_RESIZE_RETRY_DELAY_MS: u64 = 35;
const TEXT_RESIZE_SHORT_TEXT_MAX_CHARS: i32 = 8192;

#[derive(Clone, Default)]
struct TextResizeCoalescer {
    pending: Rc<std::cell::Cell<bool>>,
    retries_left: Rc<std::cell::Cell<u8>>,
    views: Rc<RefCell<Vec<glib::WeakRef<gtk4::TextView>>>>,
}

impl TextResizeCoalescer {
    fn register(&self, view: &gtk4::TextView, container: &gtk4::Box) {
        self.views.borrow_mut().push(view.downgrade());
        let this = self.clone();
        let container_weak = container.downgrade();
        view.connect_map(move |_| {
            this.schedule(container_weak.clone());
        });
    }

    fn schedule(&self, container: glib::WeakRef<gtk4::Box>) {
        if self.views.borrow().is_empty() {
            return;
        }
        self.retries_left.set(TEXT_RESIZE_RETRY_LIMIT);
        if self.pending.replace(true) {
            return;
        }
        let this = self.clone();
        glib::idle_add_local_once(move || {
            this.pending.set(false);
            this.recheck(container);
        });
    }

    /// 仅在主循环空闲/延迟回调中执行：不在 `allocate` 周期内同步触发 `queue_resize`。
    fn recheck(&self, container: glib::WeakRef<gtk4::Box>) {
        let mut queued = false;
        let mut layout_pending = false;
        {
            let mut views = self.views.borrow_mut();
            views.retain(|weak| {
                let Some(tv) = weak.upgrade() else {
                    return false;
                };
                if !tv.is_mapped() {
                    return true;
                }
                let w = tv.width();
                let h = tv.height();
                let buf = tv.buffer();
                // 仅对短文本读取内容底边；长文档绝不调用 `iter_location`/逐行扫描。
                let content_min_h = if w > 0 && buf.char_count() <= TEXT_RESIZE_SHORT_TEXT_MAX_CHARS
                {
                    let end_rect = tv.iter_location(&buf.end_iter());
                    if end_rect.height() > 0 {
                        let (_, end_bottom) = tv.buffer_to_window_coords(
                            gtk4::TextWindowType::Widget,
                            0,
                            end_rect.y() + end_rect.height(),
                        );
                        Some(end_bottom + tv.bottom_margin())
                    } else {
                        layout_pending = true;
                        None
                    }
                } else {
                    if w == 0 {
                        layout_pending = true;
                    }
                    None
                };
                // GtkTextView(WordChar) 上报 ConstantSize + measure(H, -1) = (0, 0)，
                // 首次映射/切宽后可能滞留在 0px 塌缩态、单字折行超高态或分配高度小于内容底边。
                let needs_resize = if w > 0 {
                    let (_, nat_h, _, _) = tv.measure(gtk4::Orientation::Vertical, w);
                    (h - nat_h).abs() > 1 || content_min_h.is_some_and(|min_h| h < min_h)
                } else {
                    true
                };
                if needs_resize {
                    tv.queue_resize();
                    if let Some(parent) = tv.parent() {
                        parent.queue_resize();
                    }
                    queued = true;
                }
                true
            });
        }
        if queued
            && let Some(box_w) = container.upgrade()
            && box_w.is_mapped()
        {
            box_w.queue_resize();
        }
        if (queued || layout_pending) && self.retries_left.get() > 0 {
            self.retries_left.set(self.retries_left.get() - 1);
            if !self.pending.replace(true) {
                let this = self.clone();
                glib::timeout_add_local_once(
                    std::time::Duration::from_millis(TEXT_RESIZE_RETRY_DELAY_MS),
                    move || {
                        this.pending.set(false);
                        this.recheck(container);
                    },
                );
            }
        }
    }
}

#[derive(Clone)]
pub struct ReadingSurfaceHandle {
    pub root: gtk4::Widget,
    pub content_box: gtk4::Box,
    pub scrolled: gtk4::ScrolledWindow,
    pub segments: Vec<ReadingSegment>,
    lazy: Option<Rc<LazyReadingState>>,
    surface_id: u64,
    scroll_token: Rc<std::cell::Cell<u64>>,
    programmatic_scroll: Rc<std::cell::Cell<bool>>,
    text_resize: TextResizeCoalescer,
    double_click_targets: Rc<RefCell<DoubleClickTargets>>,
    #[cfg(feature = "automation")]
    pub stats: NoteReadingStats,
}

#[derive(Clone)]
pub struct LinkDispatcher {
    spans: Rc<Vec<LinkSpan>>,
    callbacks: EmbedCallbacks,
    open_tag: Rc<dyn Fn(String)>,
}

impl LinkDispatcher {
    fn activate_at_point(&self, text_view: &gtk4::TextView, x: f64, y: f64) -> bool {
        let (bx, by) =
            text_view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
        let Some(it) = text_view.iter_at_location(bx, by) else {
            return false;
        };
        let off = it.offset();
        let Some(span) = self
            .spans
            .iter()
            .find(|s| off >= s.char_start && off < s.char_end)
        else {
            return false;
        };
        match &span.action {
            LinkAction::Wiki {
                target,
                heading,
                resolved_path,
            } => {
                let target = resolved_path
                    .as_ref()
                    .filter(|_| heading.is_none() && !target.contains(':'))
                    .unwrap_or(target);
                (self.callbacks.on_open_note)(target.clone(), heading.clone());
            }
            LinkAction::ExternalUrl(url) => {
                (self.callbacks.on_open_external)(url.clone());
            }
            LinkAction::Tag(tag) => {
                (self.open_tag)(tag.clone());
            }
        }
        true
    }
}

impl ReadingSurfaceHandle {
    /// 主动拆除阅读表面全部子控件与双击弱引用锚点，确保替换/关标签/关窗后底层 GObject 零泄漏。
    pub fn teardown(&self) {
        if let Some(ref lazy) = self.lazy {
            if let Some((adj, hid)) = lazy.scroll_handler.borrow_mut().take() {
                adj.disconnect(hid);
            }
            lazy.slots.borrow_mut().clear();
        }
        self.text_resize.views.borrow_mut().clear();
        {
            let mut targets = self.double_click_targets.borrow_mut();
            targets.diagrams.clear();
            targets.embeds.clear();
        }
        crate::knowledge::clear_box(&self.content_box);
    }

    #[cfg(test)]
    pub fn total_segment_count(&self) -> usize {
        self.lazy
            .as_ref()
            .map_or(self.segments.len(), |l| l.total_count())
    }

    #[cfg(test)]
    pub fn mounted_segment_count(&self) -> usize {
        self.lazy
            .as_ref()
            .map_or(self.segments.len(), |l| l.mounted_count())
    }

    pub fn text_views(&self) -> Vec<(gtk4::TextView, gtk4::TextBuffer)> {
        if let Some(ref lazy) = self.lazy {
            return lazy
                .slots
                .borrow()
                .iter()
                .filter_map(|s| s.mounted.as_ref())
                .filter_map(|seg| match seg {
                    ReadingSegment::Text(t) => Some((t.view.clone(), t.buffer.clone())),
                    ReadingSegment::CodeBlock { card, .. } => {
                        Some((card.text_view().clone(), card.buffer().clone()))
                    }
                    _ => None,
                })
                .collect();
        }
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Text(t) => Some((t.view.clone(), t.buffer.clone())),
                ReadingSegment::CodeBlock { card, .. } => {
                    Some((card.text_view().clone(), card.buffer().clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// 主题变更时是否需要重建阅读表面（仅含需要按暗/亮色重绘 Mermaid 场景的图表或嵌入段时返回 `true`）。
    pub fn needs_theme_rebuild(&self) -> bool {
        if let Some(ref lazy) = self.lazy {
            return lazy.slots.borrow().iter().any(|slot| {
                if let Some(ref seg) = slot.mounted {
                    matches!(
                        seg,
                        ReadingSegment::Diagram { .. } | ReadingSegment::Embed { .. }
                    )
                } else {
                    matches!(
                        slot.pending.as_ref(),
                        Some(AssembledSegment::Diagram { .. } | AssembledSegment::Embed { .. })
                    )
                }
            });
        }
        self.segments.iter().any(|seg| {
            matches!(
                seg,
                ReadingSegment::Diagram { .. } | ReadingSegment::Embed { .. }
            )
        })
    }

    pub fn apply_code_theme(&self, ctx: crate::platform::style::ThemeContext) {
        if let Some(ref lazy) = self.lazy {
            lazy.last_theme.set(Some(ctx));
            for slot in lazy.slots.borrow().iter() {
                if let Some(ref seg) = slot.mounted {
                    seg.apply_theme(ctx);
                }
            }
            return;
        }
        for seg in &self.segments {
            seg.apply_theme(ctx);
        }
    }

    /// 代码字体变更时同步刷新当前阅读表面所有文本段、表格单元格与嵌入卡片的代码字体标签。
    pub fn apply_code_font(&self, family: &str) {
        if let Some(ref lazy) = self.lazy {
            *lazy.last_code_font.borrow_mut() = Some(family.to_string());
            for slot in lazy.slots.borrow().iter() {
                if let Some(ref seg) = slot.mounted {
                    seg.apply_code_font(family);
                }
            }
            return;
        }
        for seg in &self.segments {
            seg.apply_code_font(family);
        }
    }

    pub fn plain_text(&self) -> String {
        let mut parts = Vec::new();
        for seg in &self.segments {
            match seg {
                ReadingSegment::Text(t) => {
                    let raw = t
                        .buffer
                        .text(&t.buffer.start_iter(), &t.buffer.end_iter(), false)
                        .to_string();
                    let cleaned = raw.replace('\u{fffc}', "");
                    if !cleaned.trim().is_empty() {
                        parts.push(cleaned);
                    }
                }
                ReadingSegment::CodeBlock { card, .. } => {
                    let code = card.code_text();
                    if !code.trim().is_empty() {
                        parts.push(code);
                    }
                }
                _ => {}
            }
        }
        parts.join("\n\n")
    }

    pub fn relayout_to_width(&self, avail_w: f64) {
        let rounded_w = avail_w.round().max(120.0) as i32;
        if let Some(ref lazy) = self.lazy {
            lazy.last_avail_w.set(Some(avail_w));
            for slot in lazy.slots.borrow().iter() {
                if let Some(ref seg) = slot.mounted {
                    seg.relayout_to_width(avail_w, rounded_w);
                }
            }
            self.text_resize.schedule(self.content_box.downgrade());
            return;
        }
        for seg in &self.segments {
            seg.relayout_to_width(avail_w, rounded_w);
        }
        self.text_resize.schedule(self.content_box.downgrade());
    }

    #[cfg(feature = "automation")]
    pub fn has_pending_diagram_relayout(&self) -> bool {
        self.segments.iter().any(|seg| match seg {
            ReadingSegment::Diagram { card, .. } => card.is_relayout_pending(),
            ReadingSegment::Embed { embed, .. } => embed.is_relayout_pending(),
            _ => false,
        })
    }

    /// 自动化回归：按可见文字命中阅读视图双链，并走真实坐标命中与路由逻辑。
    #[cfg(feature = "automation")]
    pub fn click_wikilink(&self, label: &str) -> Option<(String, Option<String>)> {
        for seg in &self.segments {
            let ReadingSegment::Text(t) = seg else {
                continue;
            };
            // F41：保留 TextChildAnchor（U+FFFC）1 字符占位，防止行内公式导致后续双链偏移漂移。
            let text = t
                .buffer
                .slice(&t.buffer.start_iter(), &t.buffer.end_iter(), true)
                .to_string();
            let Some(byte) = text.find(label) else {
                continue;
            };
            let char_off = text[..byte].chars().count() as i32;
            let Some(span) = t
                .link_spans
                .iter()
                .find(|s| char_off >= s.char_start && char_off < s.char_end)
            else {
                continue;
            };
            let LinkAction::Wiki {
                target, heading, ..
            } = span.action.clone()
            else {
                continue;
            };
            let iter = t.buffer.iter_at_offset(char_off);
            let rect = t.view.iter_location(&iter);
            let (wx, wy) = t.view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                rect.x() + 2,
                rect.y() + rect.height().max(1) / 2,
            );
            if let Some(pt) = t.view.compute_point(
                &self.content_box,
                &graphene::Point::new(wx as f32, wy as f32),
            ) {
                let adj = self.scrolled.vadjustment();
                let target_y = (f64::from(pt.y()) - adj.page_size() * 0.25).max(0.0);
                let max_y = (adj.upper() - adj.page_size()).max(0.0);
                adj.set_value(target_y.min(max_y));
            }
            if let Some(ref dispatcher) = t.link_dispatcher {
                dispatcher.activate_at_point(&t.view, f64::from(wx), f64::from(wy));
            }
            return Some((target, heading));
        }
        None
    }

    pub fn surface_id(&self) -> u64 {
        self.surface_id
    }

    pub fn scroll_token(&self) -> u64 {
        self.scroll_token.get()
    }

    pub fn notify_user_scroll(&self) {
        if !self.programmatic_scroll.get() {
            self.bump_scroll_token();
        }
    }

    fn bump_scroll_token(&self) {
        self.scroll_token
            .set(self.scroll_token.get().wrapping_add(1));
    }

    pub fn source_utf16_doc_y(&self, target_utf16: u64) -> Option<f64> {
        if let Some(ref lazy) = self.lazy {
            lazy.materialize_for_source_utf16(target_utf16);
            let slots = lazy.slots.borrow();
            let slot = slots
                .iter()
                .find(|s| target_utf16 <= s.source_end)
                .or_else(|| slots.last())?;
            let margin_top = f64::from(self.content_box.margin_top());
            let target_y = if let Some(ref seg) = slot.mounted {
                match seg {
                    ReadingSegment::Text(t) => {
                        let char_off =
                            map_source_utf16_to_reading_char(&t.source_anchors, target_utf16);
                        let iter = t
                            .buffer
                            .iter_at_offset(char_off.clamp(0, t.buffer.char_count()));
                        let (line_by, _) = t.view.line_yrange(&iter);
                        let seg_y = t
                            .view
                            .compute_bounds(&self.content_box)
                            .map(|b| f64::from(b.y()))
                            .unwrap_or(0.0);
                        seg_y + f64::from(line_by)
                    }
                    other => other
                        .widget()
                        .compute_bounds(&self.content_box)
                        .map(|b| f64::from(b.y()))
                        .unwrap_or(0.0),
                }
            } else {
                slot.placeholder
                    .as_ref()
                    .and_then(|ph| ph.compute_bounds(&self.content_box))
                    .map(|b| f64::from(b.y()))
                    .unwrap_or(0.0)
            };
            return Some(margin_top + target_y);
        }
        if self.segments.is_empty() {
            return None;
        }
        let seg = self
            .segments
            .iter()
            .find(|s| target_utf16 <= s.source_end())
            .or_else(|| self.segments.last())?;
        let margin_top = f64::from(self.content_box.margin_top());
        let target_y = match seg {
            ReadingSegment::Text(t) => {
                let char_off = map_source_utf16_to_reading_char(&t.source_anchors, target_utf16);
                let iter = t
                    .buffer
                    .iter_at_offset(char_off.clamp(0, t.buffer.char_count()));
                let (line_by, _) = t.view.line_yrange(&iter);
                let seg_y = t
                    .view
                    .compute_bounds(&self.content_box)
                    .map(|b| f64::from(b.y()))
                    .unwrap_or(0.0);
                seg_y + f64::from(line_by)
            }
            other => other
                .widget()
                .compute_bounds(&self.content_box)
                .map(|b| f64::from(b.y()))
                .unwrap_or(0.0),
        };
        Some(margin_top + target_y)
    }

    pub fn scroll_to_anchor(&self, anchor: crate::window::mode_anchor::ModeSwitchAnchor) {
        self.bump_scroll_token();
        let adj = self.scrolled.vadjustment();
        if anchor.is_top() {
            self.programmatic_scroll.set(true);
            adj.set_value(0.0);
            self.programmatic_scroll.set(false);
            return;
        }
        if let Some(ref lazy) = self.lazy {
            lazy.materialize_for_source_utf16(anchor.source_utf16);
        }
        let Some(doc_y) = self.source_utf16_doc_y(anchor.source_utf16) else {
            return;
        };
        let max_y = (adj.upper() - adj.page_size()).max(0.0);
        self.programmatic_scroll.set(true);
        adj.set_value((doc_y - anchor.viewport_offset_y).clamp(0.0, max_y));
        self.programmatic_scroll.set(false);
    }

    pub(crate) fn source_highlight_targets(
        &self,
        start: u64,
        end: u64,
    ) -> (Vec<(gtk4::TextBuffer, i32, i32)>, Vec<gtk4::Widget>) {
        let mut tags = Vec::new();
        let mut cards = Vec::new();
        let requested_end = end.max(start.saturating_add(1));
        if let Some(ref lazy) = self.lazy {
            lazy.materialize_for_source_utf16(start);
            let slots = lazy.slots.borrow();
            let last_index = slots.len().saturating_sub(1);
            for (index, slot) in slots.iter().enumerate() {
                let trailing_clamp = index == last_index && start >= slot.source_end;
                if (slot.source_end <= start && !trailing_clamp)
                    || slot.source_start >= requested_end
                {
                    continue;
                }
                let Some(ref segment) = slot.mounted else {
                    continue;
                };
                if let ReadingSegment::Text(text) = segment {
                    let begin = map_source_utf16_to_reading_char(&text.source_anchors, start);
                    let mut first = text.buffer.iter_at_offset(begin);
                    first.set_line_offset(0);
                    let mut after = if end > text.source_end {
                        text.buffer.end_iter()
                    } else {
                        text.buffer.iter_at_offset(map_source_utf16_to_reading_char(
                            &text.source_anchors,
                            end,
                        ))
                    };
                    if !after.starts_line() && !after.forward_line() {
                        after = text.buffer.end_iter();
                    }
                    if after.offset() <= first.offset() {
                        after = first;
                        after.forward_line();
                    }
                    tags.push((text.buffer.clone(), first.offset(), after.offset()));
                } else {
                    cards.push(segment.widget().clone());
                }
            }
            return (tags, cards);
        }
        let last_index = self.segments.len().saturating_sub(1);
        for (index, segment) in self.segments.iter().enumerate() {
            let trailing_clamp = index == last_index && start >= segment.source_end();
            if (segment.source_end() <= start && !trailing_clamp)
                || segment.source_start() >= requested_end
            {
                continue;
            }
            if let ReadingSegment::Text(text) = segment {
                let begin = map_source_utf16_to_reading_char(&text.source_anchors, start);
                let mut first = text.buffer.iter_at_offset(begin);
                first.set_line_offset(0);
                let mut after = if end > text.source_end {
                    text.buffer.end_iter()
                } else {
                    text.buffer
                        .iter_at_offset(map_source_utf16_to_reading_char(&text.source_anchors, end))
                };
                if !after.starts_line() && !after.forward_line() {
                    after = text.buffer.end_iter();
                }
                if after.offset() <= first.offset() {
                    after = first;
                    after.forward_line();
                }
                tags.push((text.buffer.clone(), first.offset(), after.offset()));
            } else {
                cards.push(segment.widget().clone());
            }
        }
        (tags, cards)
    }

    pub fn scroll_to_source_utf16(&self, target_utf16: u64) {
        let anchor = if target_utf16 == 0 {
            crate::window::mode_anchor::ModeSwitchAnchor::TOP
        } else {
            crate::window::mode_anchor::ModeSwitchAnchor {
                source_utf16: target_utf16,
                viewport_offset_y: 12.0,
            }
        };
        self.scroll_to_anchor(anchor);
    }

    pub fn capture_anchor(&self) -> crate::window::mode_anchor::ModeSwitchAnchor {
        let scroll_val = self.scrolled.vadjustment().value();
        if scroll_val <= 1.0 {
            return crate::window::mode_anchor::ModeSwitchAnchor::TOP;
        }
        let margin_top = f64::from(self.content_box.margin_top());
        let viewport_h = self.scrolled.vadjustment().page_size().max(240.0);
        for seg in &self.segments {
            let w = seg.widget();
            let Some(bounds) = w.compute_bounds(&self.content_box) else {
                continue;
            };
            let seg_doc_top = margin_top + f64::from(bounds.y());
            let seg_doc_bottom = seg_doc_top + f64::from(bounds.height());
            if seg_doc_bottom <= scroll_val + 1.0 {
                continue;
            }
            return match seg {
                ReadingSegment::Text(t) => {
                    let local_y = (scroll_val - seg_doc_top).max(0.0);
                    let (_, by) = t.view.window_to_buffer_coords(
                        gtk4::TextWindowType::Widget,
                        0,
                        local_y as i32,
                    );
                    let (iter, _) = t.view.line_at_y(by.max(0));
                    let (src_u16, anchor_ch) =
                        resolve_reading_anchor_pair(&t.source_anchors, iter.offset());
                    let anchor_it = t
                        .buffer
                        .iter_at_offset(anchor_ch.clamp(0, t.buffer.char_count()));
                    let (anchor_by, _) = t.view.line_yrange(&anchor_it);
                    let offset_y = seg_doc_top + f64::from(anchor_by) - scroll_val;
                    if offset_y < -viewport_h * 0.5
                        && let Some((next_src, next_ch)) =
                            next_reading_anchor_pair(&t.source_anchors, anchor_ch)
                    {
                        let next_it = t
                            .buffer
                            .iter_at_offset(next_ch.clamp(0, t.buffer.char_count()));
                        let (next_by, _) = t.view.line_yrange(&next_it);
                        let next_off = seg_doc_top + f64::from(next_by) - scroll_val;
                        if next_off <= viewport_h * 0.75 {
                            return crate::window::mode_anchor::ModeSwitchAnchor {
                                source_utf16: next_src,
                                viewport_offset_y: next_off,
                            };
                        }
                    }
                    crate::window::mode_anchor::ModeSwitchAnchor {
                        source_utf16: src_u16,
                        viewport_offset_y: offset_y,
                    }
                }
                _ => crate::window::mode_anchor::ModeSwitchAnchor {
                    source_utf16: seg.source_start(),
                    viewport_offset_y: seg_doc_top - scroll_val,
                },
            };
        }
        crate::window::mode_anchor::ModeSwitchAnchor::TOP
    }

    pub fn current_source_utf16(&self) -> u64 {
        self.capture_anchor().source_utf16
    }

    pub fn scroll_fraction(&self, fraction: f64) {
        self.bump_scroll_token();
        let adj = self.scrolled.vadjustment();
        let max_y = (adj.upper() - adj.page_size()).max(0.0);
        let target_y = (max_y * fraction.clamp(0.0, 1.0)).max(0.0);
        if let Some(ref lazy) = self.lazy {
            lazy.materialize_for_viewport(target_y, adj.page_size().max(240.0));
        }
        self.programmatic_scroll.set(true);
        adj.set_value(target_y);
        self.programmatic_scroll.set(false);
    }

    #[cfg(feature = "automation")]
    pub fn diagram_widgets(&self) -> Vec<gtk4::Widget> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Diagram { card, .. } => Some(card.widget().clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn table_blocks_for_test(&self) -> Vec<TableBlock> {
        if let Some(ref lazy) = self.lazy {
            return lazy
                .slots
                .borrow()
                .iter()
                .filter_map(|s| match s.mounted.as_ref() {
                    Some(ReadingSegment::Table { table, .. }) => Some(table.clone()),
                    _ => None,
                })
                .collect();
        }
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Table { table, .. } => Some(table.clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn table_widgets(&self) -> Vec<gtk4::Widget> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Table { table, .. } => Some(table.widget().clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn image_widgets(&self) -> Vec<gtk4::Widget> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Image { image, .. } => Some(image.measured_widget().clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn embed_widgets(&self) -> Vec<gtk4::Widget> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Embed { embed, .. } => Some(embed.widget().clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn math_widgets(&self) -> Vec<gtk4::Widget> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::DisplayMath { math, .. } => Some(math.widget().clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn text_segment_widgets(&self) -> Vec<gtk4::Widget> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Text(t) => Some(t.view.clone().upcast()),
                ReadingSegment::CodeBlock { card, .. } => Some(card.widget().clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn code_block_widgets(&self) -> Vec<gtk4::Widget> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::CodeBlock { card, .. } => Some(card.widget().clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn hr_widgets(&self) -> Vec<gtk4::Widget> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Hr { separator, .. } => Some(separator.clone().upcast()),
                _ => None,
            })
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn diagram_horizontal_overflows(&self) -> Vec<bool> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Diagram { card, .. } => Some(card.has_horizontal_overflow()),
                _ => None,
            })
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn text_segment_layouts(&self) -> Vec<(i32, f64)> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Text(t) => {
                    let x = t
                        .view
                        .compute_point(&self.content_box, &graphene::Point::new(0.0, 0.0))
                        .map(|pt| f64::from(pt.x()))
                        .unwrap_or(0.0);
                    Some((t.view.width(), x))
                }
                _ => None,
            })
            .collect()
    }

    #[cfg(test)]
    pub fn debug_block_card_rects(&self) -> Vec<(&'static str, i32, i32)> {
        let top_pad = self.content_box.margin_top();
        self.segments
            .iter()
            .filter_map(|seg| {
                let (kind, w): (&'static str, gtk4::Widget) = match seg {
                    ReadingSegment::DisplayMath { math, .. } => {
                        ("DisplayMath", math.widget().clone())
                    }
                    ReadingSegment::Table { table, .. } => ("Table", table.widget().clone()),
                    ReadingSegment::CodeBlock { card, .. } => ("CodeBlock", card.widget().clone()),
                    ReadingSegment::Embed { embed, .. } => ("Embed", embed.widget().clone()),
                    ReadingSegment::Diagram { card, .. } => ("Diagram", card.widget().clone()),
                    ReadingSegment::Image { image, .. } => ("Image", image.widget().clone()),
                    _ => return None,
                };
                let bounds = w
                    .compute_bounds(&self.content_box)
                    .unwrap_or_else(|| graphene::Rect::new(0.0, 0.0, 0.0, w.height() as f32));
                Some((
                    kind,
                    top_pad + bounds.y().round() as i32,
                    bounds.height().round() as i32,
                ))
            })
            .collect()
    }

    #[cfg(feature = "automation")]
    pub fn text_segment_scrolled_offsets(&self) -> Vec<f64> {
        self.segments
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Text(t) => t
                    .view
                    .compute_point(&self.scrolled, &graphene::Point::new(0.0, 0.0))
                    .map(|pt| f64::from(pt.x())),
                _ => None,
            })
            .collect()
    }
}

fn map_source_utf16_to_reading_char(anchors: &[(u64, i32)], target: u64) -> i32 {
    if anchors.is_empty() {
        return 0;
    }
    let idx = anchors.partition_point(|(src, _)| *src < target);
    if idx < anchors.len() {
        if anchors[idx].0 == target || idx == 0 {
            anchors[idx].1
        } else {
            let prev = anchors[idx - 1];
            let next = anchors[idx];
            if target.saturating_sub(prev.0) <= next.0.saturating_sub(target) {
                prev.1
            } else {
                next.1
            }
        }
    } else {
        anchors.last().map(|(_, c)| *c).unwrap_or(0)
    }
}

fn resolve_reading_anchor_pair(anchors: &[(u64, i32)], char_off: i32) -> (u64, i32) {
    if anchors.is_empty() {
        return (0, 0);
    }
    let idx = anchors.partition_point(|(_, c)| *c <= char_off);
    if idx > 0 {
        anchors[idx - 1]
    } else {
        anchors[0]
    }
}

fn next_reading_anchor_pair(anchors: &[(u64, i32)], after_char: i32) -> Option<(u64, i32)> {
    let idx = anchors.partition_point(|(_, c)| *c <= after_char);
    anchors.get(idx).copied()
}

fn has_uri_scheme(destination: &str) -> bool {
    let Some(colon) = destination.find(':') else {
        return false;
    };
    let prefix = &destination[..colon];
    if prefix.is_empty() || prefix.contains(['/', '?', '#']) {
        return false;
    }
    let mut chars = prefix.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic()
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return false;
    }
    let rest = &destination[colon + 1..];
    if rest.starts_with("//") {
        return true;
    }
    // `file.rs:42` 等相对路径带行号后缀含 `.` 且冒号后紧跟数字，不应误判为 URI scheme。
    !(prefix.contains('.') && rest.chars().next().is_some_and(|c| c.is_ascii_digit()))
}

fn lexical_normalize_path(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 将内嵌子笔记（例如 `sub/child.md`）中的相对链接或页内锚点重定基到子笔记自身路径，
/// 避免错误地按外层宿主笔记目录解析。
fn rebase_embedded_destination(vault_root: &str, note_rel: &str, destination: String) -> String {
    let trimmed = destination.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed == "~"
        || trimmed.starts_with("~/")
        || has_uri_scheme(trimmed)
    {
        return destination;
    }
    let child_abs = std::path::Path::new(vault_root).join(note_rel);
    if trimmed.starts_with('#') {
        return format!(
            "{}{}",
            lexical_normalize_path(&child_abs).display(),
            trimmed
        );
    }
    let (raw_path, suffix) = match trimmed.find('#') {
        Some(idx) => (&trimmed[..idx], &trimmed[idx..]),
        None => (trimmed, ""),
    };
    let base_dir = child_abs
        .parent()
        .unwrap_or_else(|| std::path::Path::new(vault_root));
    let resolved = lexical_normalize_path(&base_dir.join(raw_path));
    format!("{}{}", resolved.display(), suffix)
}

pub fn make_embed_body_builder() -> EmbedBodyBuilder {
    Rc::new(|req, info, media, math, diagrams, callbacks| {
        let mut next_ancestors = req.ancestors.clone();
        if let Some(ref p) = info.resolved_path {
            next_ancestors.push(p.clone());
        }
        let note_rel = info
            .resolved_path
            .clone()
            .unwrap_or_else(|| req.target.clone());
        let vault_root_ext = req.vault_root.clone();
        let note_rel_ext = note_rel.clone();
        let parent_open_external = callbacks.on_open_external.clone();
        let parent_open_note = callbacks.on_open_note.clone();
        let note_rel_wiki = note_rel.clone();
        let mut child_callbacks = callbacks.clone();
        child_callbacks.on_open_external = Rc::new(move |destination| {
            let rebased = rebase_embedded_destination(&vault_root_ext, &note_rel_ext, destination);
            (parent_open_external)(rebased);
        });
        child_callbacks.on_open_note = Rc::new(move |target, heading| {
            if target.trim().is_empty() && heading.is_some() {
                (parent_open_note)(note_rel_wiki.clone(), heading);
            } else {
                (parent_open_note)(target, heading);
            }
        });
        let env = ReadingEnv {
            note_path: note_rel.clone(),
            shared_note_path: Rc::new(RefCell::new(note_rel)),
            vault_root: req.vault_root.clone(),
            core: Arc::clone(&req.core),
            handle: Some(Arc::clone(&req.handle)),
            diagram_engine: Arc::clone(&req.diagram_engine),
            math_service: Arc::clone(&req.math_service),
            font_size: req.font_size,
            content_width: EmbedRequest::content_width(req.width),
            ancestors: next_ancestors,
            parent_window: None,
            scrolled: None,
            callbacks: child_callbacks,
            on_double_click: None,
            on_open_tag: callbacks.on_open_tag.clone(),
        };
        build_embedded_note_body(&env, info, media, math, diagrams)
    })
}

/// 在 GTK 主线程组装分段块级阅读表面（纯消费后台准备好的数据，零阻塞计算）。
pub fn build_reading_surface(
    prepared: &PreparedReadingNote,
    env: &ReadingEnv,
    on_diagram_collapse: Rc<dyn Fn(u32, Vec<String>, hortus_ffi::SceneData)>,
    on_diagram_scene_updated: Rc<dyn Fn(u32, hortus_ffi::SceneData)>,
) -> ReadingSurfaceHandle {
    #[cfg(feature = "automation")]
    let stats = compute_stats(prepared);

    let scrolled = env.scrolled.clone().unwrap_or_else(|| {
        gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .build()
    });

    let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, BLOCK_CARD_SPACING_PX);
    content_box.add_css_class("hortus-reading-box");
    content_box.set_margin_top(PAGE_TOP_MARGIN_PX);
    content_box.set_margin_bottom(PAGE_BOTTOM_MARGIN_PX);
    content_box.set_hexpand(true);
    content_box.set_vexpand(true);

    let surface_id = alloc_surface_id();
    let double_click_targets = Rc::new(RefCell::new(DoubleClickTargets::default()));
    let dblclick_ctx = env
        .on_double_click
        .as_ref()
        .map(|cb| ReadingDoubleClickCtx {
            shared_note_path: Rc::clone(&env.shared_note_path),
            reading_revision: prepared.revision,
            surface_id,
            scrolled: scrolled.downgrade(),
            on_double_click: Rc::clone(cb),
        });

    if let Some(vp) = scrolled
        .child()
        .and_then(|c| c.downcast::<gtk4::Viewport>().ok())
    {
        vp.set_scroll_to_focus(!prepared.is_plain_text);
    }

    if prepared.is_mmd {
        let diag = prepared
            .diagrams
            .first()
            .cloned()
            .unwrap_or(RenderedDiagram {
                ordinal: 1,
                source_start: 0,
                source_end: prepared.source_text.len() as u64,
                scene: None,
                failure: Some(crate::i18n::tr(crate::i18n::Key::DiagramNotReady).into()),
                collapsed: Vec::new(),
                previous: None,
            });
        let card = build_diagram_card(
            prepared.path.clone(),
            Arc::from(prepared.source_text.as_str()),
            true,
            diag,
            Arc::clone(&env.diagram_engine),
            make_diagram_callbacks(
                env,
                prepared.path.clone(),
                on_diagram_collapse,
                on_diagram_scene_updated,
            ),
            env.content_width,
        );
        if let Some(ref ctx) = dblclick_ctx {
            attach_reading_diagram_double_click(
                &card,
                0,
                prepared.source_text.len() as u64,
                ctx.clone(),
                &double_click_targets,
            );
        }
        content_box.append(card.widget());
        let segments = vec![ReadingSegment::Diagram {
            card,
            source_start: 0,
            source_end: prepared.source_text.encode_utf16().count() as u64,
        }];
        return ReadingSurfaceHandle {
            root: content_box.clone().upcast(),
            content_box,
            scrolled,
            segments,
            lazy: None,
            surface_id,
            scroll_token: Rc::new(std::cell::Cell::new(0)),
            programmatic_scroll: Rc::new(std::cell::Cell::new(false)),
            text_resize: TextResizeCoalescer::default(),
            double_click_targets,
            #[cfg(feature = "automation")]
            stats,
        };
    }

    if prepared.is_plain_text {
        let table = crate::platform::plain_text::create_plain_text_reading_tag_table(
            ThemeContext::current(),
        );
        let buffer = gtk4::TextBuffer::new(Some(&table));
        buffer.set_text(&prepared.source_text);
        let _ = crate::platform::plain_text::apply_plain_text_highlighting_for_lang(
            &buffer,
            prepared.syntax_language,
        );
        let view = gtk4::TextView::builder()
            .buffer(&buffer)
            .editable(false)
            .cursor_visible(false)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .left_margin(0)
            .right_margin(0)
            .top_margin(0)
            .bottom_margin(0)
            .pixels_above_lines(0)
            .pixels_below_lines(0)
            .pixels_inside_wrap(2)
            .hexpand(true)
            .vexpand(false)
            .build();
        view.add_css_class("hortus-reading-view");
        view.add_css_class("hortus-plain-text-view");
        if let Some(ref ctx) = dblclick_ctx {
            attach_plain_text_reading_double_click(
                &view,
                Arc::new(prepared.source_text.clone()),
                ctx.clone(),
            );
        }
        let callbacks = env.callbacks.clone();
        crate::window::source_nav::bind_text_source_links(
            &view,
            false,
            Rc::new(move |link| {
                use crate::window::source_nav::SourceLink;
                match link {
                    SourceLink::Markdown(destination) => (callbacks.on_open_external)(destination),
                    SourceLink::Wiki { target, heading } => {
                        (callbacks.on_open_note)(target, heading)
                    }
                }
            }),
        );
        let text_resize = TextResizeCoalescer::default();
        text_resize.register(&view, &content_box);
        content_box.append(&view);
        let source_anchors =
            crate::platform::plain_text::build_plain_text_line_anchors(&prepared.source_text);
        let source_end = prepared.source_text.encode_utf16().count() as u64;
        let segments = vec![ReadingSegment::Text(TextSegment {
            view,
            buffer,
            source_anchors,
            source_start: 0,
            source_end,
            link_spans: Rc::new(Vec::new()),
            link_dispatcher: None,
            list_layout: None,
        })];
        return ReadingSurfaceHandle {
            root: content_box.clone().upcast(),
            content_box,
            scrolled,
            segments,
            lazy: None,
            surface_id,
            scroll_token: Rc::new(std::cell::Cell::new(0)),
            programmatic_scroll: Rc::new(std::cell::Cell::new(false)),
            text_resize,
            double_click_targets,
            #[cfg(feature = "automation")]
            stats,
        };
    }

    let embed_builder = make_embed_body_builder();
    let assembled = assemble_reading_segments_with_source_mapper(
        &prepared.model,
        &prepared.source_text,
        prepared.source_mapper.as_deref(),
        prepared.knowledge.as_ref(),
        &prepared.diagrams,
        &prepared.math,
        &prepared.media,
        &prepared.embeds,
        env,
        on_diagram_collapse,
        on_diagram_scene_updated,
        &embed_builder,
    );

    let text_resize = TextResizeCoalescer::default();
    let (segments, lazy) = if assembled.len() > READING_LAZY_SEGMENT_THRESHOLD {
        let mut initial_segments = Vec::with_capacity(READING_LAZY_INITIAL_SEGMENTS);
        let mut slots = Vec::with_capacity(assembled.len());
        for (idx, item) in assembled.into_iter().enumerate() {
            let (source_start, source_end) = assembled_source_bounds(&item);
            if idx < READING_LAZY_INITIAL_SEGMENTS {
                let (widget_to_append, seg) = mount_single_segment(
                    &content_box,
                    item,
                    idx == 0,
                    env,
                    false,
                    dblclick_ctx.as_ref(),
                    &text_resize,
                    Some(&double_click_targets),
                );
                content_box.append(&widget_to_append);
                initial_segments.push(seg.clone());
                slots.push(LazySegmentSlot {
                    source_start,
                    source_end,
                    placeholder: None,
                    pending: None,
                    mounted: Some(seg),
                });
            } else {
                let ph = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                ph.set_hexpand(true);
                ph.set_height_request(estimate_segment_height_px(&item));
                content_box.append(&ph);
                slots.push(LazySegmentSlot {
                    source_start,
                    source_end,
                    placeholder: Some(ph),
                    pending: Some(item),
                    mounted: None,
                });
            }
        }
        let lazy_state = Rc::new(LazyReadingState {
            content_box: content_box.clone(),
            env: env.clone(),
            dblclick_ctx: dblclick_ctx.clone(),
            text_resize: text_resize.clone(),
            double_click_targets: Rc::clone(&double_click_targets),
            slots: RefCell::new(slots),
            last_theme: std::cell::Cell::new(None),
            last_code_font: RefCell::new(None),
            last_avail_w: std::cell::Cell::new(None),
            pending_scroll_materialize: std::cell::Cell::new(false),
            scroll_handler: RefCell::new(None),
        });
        let adj = scrolled.vadjustment();
        let weak_lazy = Rc::downgrade(&lazy_state);
        let hid = adj.connect_value_changed(move |a| {
            let Some(state) = weak_lazy.upgrade() else {
                return;
            };
            if state.pending_scroll_materialize.replace(true) {
                return;
            }
            let weak_idle = Rc::downgrade(&state);
            let adj_weak = a.downgrade();
            gtk4::glib::idle_add_local_once(move || {
                let (Some(state), Some(adj)) = (weak_idle.upgrade(), adj_weak.upgrade()) else {
                    return;
                };
                state.pending_scroll_materialize.set(false);
                state.materialize_for_viewport(adj.value(), adj.page_size().max(240.0));
            });
        });
        *lazy_state.scroll_handler.borrow_mut() = Some((adj, hid));
        (initial_segments, Some(lazy_state))
    } else {
        let mounted = mount_assembled_segments(
            &content_box,
            assembled,
            env,
            false,
            dblclick_ctx.as_ref(),
            &text_resize,
            Some(&double_click_targets),
        );
        (mounted, None)
    };

    ReadingSurfaceHandle {
        root: content_box.clone().upcast(),
        content_box,
        scrolled,
        segments,
        lazy,
        surface_id,
        scroll_token: Rc::new(std::cell::Cell::new(0)),
        programmatic_scroll: Rc::new(std::cell::Cell::new(false)),
        text_resize,
        double_click_targets,
        #[cfg(feature = "automation")]
        stats,
    }
}

/// 为嵌入卡片（`"note"` 类型）构建内联只读正文部件（同样走分段块级逻辑）。
pub fn build_embedded_note_body(
    env: &ReadingEnv,
    info: &EmbedContentInfo,
    media: &[PreparedMedia],
    math: &[PreparedMathBlock],
    diagrams: &[RenderedDiagram],
) -> EmbedBodyResult {
    let converted = convert_embed_to_model(info);
    let empty_embeds: HashMap<usize, PreparedEmbed> = HashMap::new();
    let know = KnowledgeMarkupInfo {
        links: info.links.clone(),
        tags: info.tags.clone(),
    };
    let on_collapse = Rc::new({
        let core = Arc::clone(&env.core);
        let vault = env.vault_root.clone();
        let note = env.note_path.clone();
        move |ordinal: u32, collapsed: Vec<String>, _| {
            let core_bg = Arc::clone(&core);
            let vault_bg = vault.clone();
            let note_bg = note.clone();
            gio::spawn_blocking(move || {
                let _ = core_bg.remember_diagram(vault_bg, note_bg, ordinal, collapsed);
            });
        }
    });
    let embed_builder = make_embed_body_builder();
    let assembled = assemble_reading_segments(
        &converted,
        &info.content,
        Some(&know),
        diagrams,
        math,
        media,
        &empty_embeds,
        env,
        on_collapse,
        Rc::new(|_, _| {}),
        &embed_builder,
    );

    let body_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    body_box.set_hexpand(true);
    body_box.set_halign(gtk4::Align::Fill);

    let text_resize = TextResizeCoalescer::default();
    let segments =
        mount_assembled_segments(&body_box, assembled, env, true, None, &text_resize, None);
    let tr = text_resize.clone();
    let bw = body_box.downgrade();
    let text_resize_cb: Rc<dyn Fn()> = Rc::new(move || tr.schedule(bw.clone()));
    let mut nested_diagrams = Vec::new();
    let mut code_cards = Vec::new();
    let mut text_views = Vec::new();
    let mut list_relayouts: Vec<Rc<dyn Fn(f64)>> = Vec::new();
    let mut hr_separators = Vec::new();
    let mut nested_embeds = Vec::new();
    let mut link_hit_checks: Vec<EmbedInteractiveCheck> = Vec::new();
    for seg in segments {
        match seg {
            ReadingSegment::Diagram { card, .. } => nested_diagrams.push(card),
            ReadingSegment::CodeBlock { card, .. } => code_cards.push(card),
            ReadingSegment::Text(t) => {
                if !t.link_spans.is_empty() {
                    let tv_weak = t.view.downgrade();
                    let spans_cb = Rc::clone(&t.link_spans);
                    link_hit_checks.push(Rc::new(move |root: &gtk4::Widget, x: f64, y: f64| {
                        let Some(tv) = tv_weak.upgrade() else {
                            return false;
                        };
                        let Some(pt) =
                            root.compute_point(&tv, &graphene::Point::new(x as f32, y as f32))
                        else {
                            return false;
                        };
                        let tx = f64::from(pt.x());
                        let ty = f64::from(pt.y());
                        tx >= 0.0
                            && ty >= 0.0
                            && tx <= f64::from(tv.width())
                            && ty <= f64::from(tv.height())
                            && is_point_over_text_link(&tv, &spans_cb, tx, ty)
                    }));
                }
                if let Some(layout) = t.list_layout {
                    let tv_weak = t.view.downgrade();
                    let buf_weak = t.buffer.downgrade();
                    list_relayouts.push(Rc::new(move |w: f64| {
                        let rounded_w = w.round().max(120.0) as i32;
                        if (rounded_w - layout.last_avail_w.get()).abs() >= 4
                            && let (Some(tv), Some(buf)) = (tv_weak.upgrade(), buf_weak.upgrade())
                        {
                            apply_reading_list_layout(&tv, &buf, &layout, w);
                        }
                    }));
                }
                text_views.push((t.view, t.buffer));
            }
            ReadingSegment::Table { table, .. } => {
                for cell in table.cells() {
                    if cell.link_ranges.is_some() {
                        let cell_cb = cell.clone();
                        link_hit_checks.push(Rc::new(
                            move |root: &gtk4::Widget, x: f64, y: f64| {
                                let Some(pt) = root.compute_point(
                                    &cell_cb.frame,
                                    &graphene::Point::new(x as f32, y as f32),
                                ) else {
                                    return false;
                                };
                                let cx = f64::from(pt.x());
                                let cy = f64::from(pt.y());
                                cx >= 0.0
                                    && cy >= 0.0
                                    && cx <= f64::from(cell_cb.frame.width())
                                    && cy <= f64::from(cell_cb.frame.height())
                                    && cell_cb.is_point_over_link(cx, cy)
                            },
                        ));
                    }
                }
            }
            ReadingSegment::Hr { separator, .. } => hr_separators.push(separator),
            ReadingSegment::Embed { embed, .. } => nested_embeds.push(embed),
            _ => {}
        }
    }

    EmbedBodyResult {
        widget: body_box.upcast(),
        diagrams: nested_diagrams,
        code_cards,
        text_views,
        list_relayouts,
        hr_separators,
        nested_embeds,
        link_hit_checks,
        text_resize: text_resize_cb,
    }
}

/// 内联富 Markdown 渲染表面句柄（供 Agent 回复气泡等嵌入式容器复用原生阅读组件），
/// 支持主题热同步、代码字体更新、窄栏宽度重排与关闭解环。
#[derive(Clone)]
pub struct InlineMarkdownSurface {
    root: gtk4::Box,
    segments: Rc<RefCell<Vec<ReadingSegment>>>,
    text_resize: TextResizeCoalescer,
}

impl InlineMarkdownSurface {
    pub fn root(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn has_diagrams(&self) -> bool {
        self.segments
            .borrow()
            .iter()
            .any(|seg| matches!(seg, ReadingSegment::Diagram { .. }))
    }

    pub fn apply_theme(&self, ctx: ThemeContext) {
        for seg in self.segments.borrow().iter() {
            seg.apply_theme(ctx);
        }
    }

    pub fn apply_code_font(&self, family: &str) {
        for seg in self.segments.borrow().iter() {
            seg.apply_code_font(family);
        }
    }

    pub fn relayout_to_width(&self, avail_w: f64) {
        let rounded_w = avail_w.round().max(120.0) as i32;
        for seg in self.segments.borrow().iter() {
            seg.relayout_to_width(avail_w, rounded_w);
        }
        self.text_resize.schedule(self.root.downgrade());
    }

    /// 显式拆除全部子控件与分段引用，配合外层卡片销毁确保零 `Rc` 引用环。
    pub fn teardown(&self) {
        self.segments.borrow_mut().clear();
        crate::knowledge::widgets::clear_box(&self.root);
    }

    #[cfg(test)]
    pub fn code_block_cards(&self) -> Vec<CodeBlockCard> {
        self.segments
            .borrow()
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::CodeBlock { card, .. } => Some(card.clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(test)]
    pub fn diagram_count(&self) -> usize {
        self.segments
            .borrow()
            .iter()
            .filter(|seg| matches!(seg, ReadingSegment::Diagram { .. }))
            .count()
    }

    #[cfg(test)]
    pub fn display_math_count(&self) -> usize {
        self.segments
            .borrow()
            .iter()
            .filter(|seg| matches!(seg, ReadingSegment::DisplayMath { .. }))
            .count()
    }

    #[cfg(test)]
    pub fn table_count(&self) -> usize {
        self.segments
            .borrow()
            .iter()
            .filter(|seg| matches!(seg, ReadingSegment::Table { .. }))
            .count()
    }

    #[cfg(test)]
    pub fn text_segment_count(&self) -> usize {
        self.segments
            .borrow()
            .iter()
            .filter(|seg| matches!(seg, ReadingSegment::Text(_)))
            .count()
    }

    #[cfg(test)]
    pub fn text_views(&self) -> Vec<(gtk4::TextView, gtk4::TextBuffer)> {
        self.segments
            .borrow()
            .iter()
            .filter_map(|seg| match seg {
                ReadingSegment::Text(t) => Some((t.view.clone(), t.buffer.clone())),
                _ => None,
            })
            .collect()
    }

    #[cfg(test)]
    pub fn click_wikilink(&self, label: &str) -> Option<(String, Option<String>)> {
        for seg in self.segments.borrow().iter() {
            let ReadingSegment::Text(t) = seg else {
                continue;
            };
            let text = t
                .buffer
                .slice(&t.buffer.start_iter(), &t.buffer.end_iter(), true)
                .to_string();
            let Some(byte) = text.find(label) else {
                continue;
            };
            let char_off = text[..byte].chars().count() as i32;
            let Some(span) = t
                .link_spans
                .iter()
                .find(|s| char_off >= s.char_start && char_off < s.char_end)
            else {
                continue;
            };
            let LinkAction::Wiki {
                target, heading, ..
            } = span.action.clone()
            else {
                continue;
            };
            let iter = t.buffer.iter_at_offset(char_off);
            let rect = t.view.iter_location(&iter);
            let (wx, wy) = t.view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                rect.x() + 2,
                rect.y() + rect.height().max(1) / 2,
            );
            if let Some(ref dispatcher) = t.link_dispatcher {
                dispatcher.activate_at_point(&t.view, f64::from(wx), f64::from(wy));
            }
            return Some((target, heading));
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn click_markdown_link(&self, label: &str) -> bool {
        self.segments.borrow().iter().any(|segment| {
            let ReadingSegment::Text(text) = segment else {
                return false;
            };
            let raw = text
                .buffer
                .slice(&text.buffer.start_iter(), &text.buffer.end_iter(), true);
            let Some(byte) = raw.find(label) else {
                return false;
            };
            let offset = raw[..byte].chars().count() as i32;
            if !text.link_spans.iter().any(|span| {
                (span.char_start..span.char_end).contains(&offset)
                    && matches!(span.action, LinkAction::ExternalUrl(_))
            }) {
                return false;
            }
            let rect = text.view.iter_location(&text.buffer.iter_at_offset(offset));
            let (x, y) = text.view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                rect.x() + rect.width().max(2) / 2,
                rect.y() + rect.height().max(2) / 2,
            );
            text.link_dispatcher.as_ref().is_some_and(|dispatcher| {
                dispatcher.activate_at_point(&text.view, f64::from(x), f64::from(y))
            })
        })
    }

    #[cfg(test)]
    pub fn click_tag(&self, tag_name: &str) -> bool {
        let needle = tag_name.trim_start_matches('#');
        for seg in self.segments.borrow().iter() {
            let ReadingSegment::Text(t) = seg else {
                continue;
            };
            let Some(span) = t.link_spans.iter().find(|s| match &s.action {
                LinkAction::Tag(tag) => tag.eq_ignore_ascii_case(needle) || tag == needle,
                _ => false,
            }) else {
                continue;
            };
            let iter = t.buffer.iter_at_offset(span.char_start);
            let rect = t.view.iter_location(&iter);
            let (wx, wy) = t.view.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                rect.x() + 2,
                rect.y() + rect.height().max(1) / 2,
            );
            if let Some(ref dispatcher) = t.link_dispatcher {
                return dispatcher.activate_at_point(&t.view, f64::from(wx), f64::from(wy));
            }
        }
        false
    }
}

fn queue_draw_widget_tree(widget: &gtk4::Widget) {
    widget.queue_draw();
    let mut child = widget.first_child();
    while let Some(c) = child {
        queue_draw_widget_tree(&c);
        child = c.next_sibling();
    }
}

/// 在 GTK 主线程复用原生阅读管线构造内联 Markdown 富文本表面（零临时文件、零 WebView），
/// 并收紧块级横向滚动容器最小宽度以兼容 180px 窄右侧栏。
pub fn build_inline_markdown_body(
    prepared: &PreparedInlineMarkdown,
    env: &ReadingEnv,
    code_font_family: Option<&str>,
) -> InlineMarkdownSurface {
    let empty_embeds: HashMap<usize, PreparedEmbed> = HashMap::new();
    let embed_builder = make_embed_body_builder();
    let assembled = assemble_reading_segments(
        &prepared.model,
        &prepared.source_text,
        prepared.knowledge.as_ref(),
        &prepared.diagrams,
        &prepared.math,
        &prepared.media,
        &empty_embeds,
        env,
        Rc::new(|_, _, _| {}),
        Rc::new(|_, _| {}),
        &embed_builder,
    );

    let body_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    body_box.add_css_class("hortus-agent-rich-body");
    body_box.set_hexpand(true);
    body_box.set_halign(gtk4::Align::Fill);

    let text_resize = TextResizeCoalescer::default();
    let segments =
        mount_assembled_segments(&body_box, assembled, env, true, None, &text_resize, None);
    for seg in &segments {
        match seg {
            ReadingSegment::CodeBlock { card, .. } => {
                if let Some(scroll) = card
                    .text_view()
                    .ancestor(gtk4::ScrolledWindow::static_type())
                    .and_downcast::<gtk4::ScrolledWindow>()
                {
                    scroll.set_min_content_width(80);
                }
                if let Some(family) = code_font_family {
                    crate::platform::style::apply_tag_table_monospace_family(
                        &card.buffer().tag_table(),
                        family,
                    );
                }
            }
            ReadingSegment::Table { table, .. } => {
                if let Some(scroll) = table.widget().downcast_ref::<gtk4::ScrolledWindow>() {
                    scroll.set_min_content_width(80);
                }
                if let Some(family) = code_font_family {
                    table.apply_code_font(family);
                }
            }
            ReadingSegment::DisplayMath { math, .. } => {
                if let Some(scroll) = math.widget().downcast_ref::<gtk4::ScrolledWindow>() {
                    scroll.set_min_content_width(80);
                } else {
                    math.widget().set_size_request(-1, -1);
                }
            }
            ReadingSegment::Diagram { card, .. } => {
                if let Some(overlay) = card.widget().downcast_ref::<gtk4::Overlay>() {
                    if let Some(scroll) = overlay.child().and_downcast::<gtk4::ScrolledWindow>() {
                        scroll.set_min_content_width(80);
                    }
                    let mut child = overlay.first_child();
                    while let Some(c) = child {
                        if c.has_css_class("hortus-diagram-tools") {
                            c.set_margin_top(4);
                            c.set_margin_end(4);
                        }
                        child = c.next_sibling();
                    }
                } else {
                    card.widget().set_size_request(-1, -1);
                }
            }
            ReadingSegment::Image { image, .. } => {
                image.widget().set_size_request(-1, -1);
            }
            ReadingSegment::Text(t) => {
                // Agent 内联富回复与下方代码块/表格/细线过程条共享同一左侧基线。
                t.view.set_left_margin(0);
                t.view.set_right_margin(0);
                if let Some(family) = code_font_family {
                    crate::platform::style::apply_tag_table_monospace_family(
                        &t.buffer.tag_table(),
                        family,
                    );
                }
            }
            _ => {}
        }
    }

    InlineMarkdownSurface {
        root: body_box,
        segments: Rc::new(RefCell::new(segments)),
        text_resize,
    }
}

#[allow(clippy::too_many_arguments)]
fn mount_single_segment(
    container: &gtk4::Box,
    item: AssembledSegment,
    is_first: bool,
    env: &ReadingEnv,
    embedded: bool,
    dblclick_ctx: Option<&ReadingDoubleClickCtx>,
    text_resize: &TextResizeCoalescer,
    double_click_targets: Option<&Rc<RefCell<DoubleClickTargets>>>,
) -> (gtk4::Widget, ReadingSegment) {
    match item {
        AssembledSegment::Text(data) => {
            let (widget_to_append, seg) =
                install_text_segment(*data, env, embedded, is_first, dblclick_ctx);
            text_resize.register(&seg.view, container);
            (widget_to_append, ReadingSegment::Text(seg))
        }
        AssembledSegment::Diagram {
            card,
            source_start,
            source_end,
            source_byte_start,
            source_byte_end,
        } => {
            if !embedded
                && let Some(ctx) = dblclick_ctx
                && let Some(targets) = double_click_targets
            {
                attach_reading_diagram_double_click(
                    &card,
                    source_byte_start,
                    source_byte_end,
                    ctx.clone(),
                    targets,
                );
            }
            let w = card.widget().clone();
            (
                w,
                ReadingSegment::Diagram {
                    card,
                    source_start,
                    source_end,
                },
            )
        }
        AssembledSegment::Table {
            table,
            source_start,
            source_end,
            source_byte_start,
            source_byte_end,
        } => {
            if !embedded && let Some(ctx) = dblclick_ctx {
                attach_reading_table_double_click(
                    &table,
                    source_byte_start,
                    source_byte_end,
                    ctx.clone(),
                );
            }
            let w = table.widget().clone();
            (
                w,
                ReadingSegment::Table {
                    table,
                    source_start,
                    source_end,
                },
            )
        }
        AssembledSegment::Image {
            image,
            source_start,
            source_end,
            source_byte_start,
            source_byte_end,
        } => {
            if !embedded && let Some(ctx) = dblclick_ctx {
                attach_reading_source_block_double_click(
                    image.widget(),
                    source_byte_start,
                    source_byte_end,
                    ctx.clone(),
                );
            }
            let w = image.widget().clone();
            (
                w,
                ReadingSegment::Image {
                    image,
                    source_start,
                    source_end,
                },
            )
        }
        AssembledSegment::DisplayMath {
            math,
            source_start,
            source_end,
            source_byte_start,
            source_byte_end,
        } => {
            if !embedded && let Some(ctx) = dblclick_ctx {
                attach_reading_source_block_double_click(
                    math.widget(),
                    source_byte_start,
                    source_byte_end,
                    ctx.clone(),
                );
            }
            let w = math.widget().clone();
            (
                w,
                ReadingSegment::DisplayMath {
                    math,
                    source_start,
                    source_end,
                },
            )
        }
        AssembledSegment::Embed {
            embed,
            source_start,
            source_end,
            source_byte_start,
            source_byte_end,
        } => {
            if !embedded
                && let Some(ctx) = dblclick_ctx
                && let Some(targets) = double_click_targets
            {
                attach_reading_embed_double_click(
                    &embed,
                    source_byte_start,
                    source_byte_end,
                    ctx.clone(),
                    targets,
                );
            }
            let w = embed.widget().clone();
            (
                w,
                ReadingSegment::Embed {
                    embed,
                    source_start,
                    source_end,
                },
            )
        }
        AssembledSegment::CodeBlock {
            card,
            source_start,
            source_end,
            source_byte_start,
            source_byte_end,
        } => {
            if !embedded && let Some(ctx) = dblclick_ctx {
                attach_reading_code_block_double_click(
                    &card,
                    source_byte_start,
                    source_byte_end,
                    ctx.clone(),
                );
            }
            let w = card.widget().clone();
            (
                w,
                ReadingSegment::CodeBlock {
                    card,
                    source_start,
                    source_end,
                },
            )
        }
        AssembledSegment::Hr {
            source_start,
            source_end,
            source_byte_start,
            source_byte_end,
        } => {
            let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
            sep.add_css_class("hortus-reading-hr");
            if ThemeContext::current().high_contrast {
                sep.add_css_class("hortus-reading-hr-hc");
            }
            sep.set_hexpand(true);
            let wrapper = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            wrapper.set_hexpand(true);
            wrapper.append(&sep);
            if !embedded && let Some(ctx) = dblclick_ctx {
                attach_reading_source_block_double_click(
                    wrapper.upcast_ref(),
                    source_byte_start,
                    source_byte_end,
                    ctx.clone(),
                );
            }
            (
                wrapper.clone().upcast(),
                ReadingSegment::Hr {
                    root: wrapper,
                    separator: sep,
                    source_start,
                    source_end,
                },
            )
        }
    }
}

fn mount_assembled_segments(
    container: &gtk4::Box,
    assembled: Vec<AssembledSegment>,
    env: &ReadingEnv,
    embedded: bool,
    dblclick_ctx: Option<&ReadingDoubleClickCtx>,
    text_resize: &TextResizeCoalescer,
    double_click_targets: Option<&Rc<RefCell<DoubleClickTargets>>>,
) -> Vec<ReadingSegment> {
    let mut segments = Vec::with_capacity(assembled.len());
    for (seg_idx, item) in assembled.into_iter().enumerate() {
        let (widget, seg) = mount_single_segment(
            container,
            item,
            seg_idx == 0,
            env,
            embedded,
            dblclick_ctx,
            text_resize,
            double_click_targets,
        );
        container.append(&widget);
        segments.push(seg);
    }
    segments
}

fn attach_plain_text_reading_double_click(
    text_view: &gtk4::TextView,
    source_text: Arc<String>,
    ctx: ReadingDoubleClickCtx,
) {
    let weak_tv = text_view.downgrade();
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(move |gesture, n_press, x, y| {
        if n_press != 2 || !has_no_dblclick_modifiers(gesture) {
            return;
        }
        let Some(tv) = weak_tv.upgrade() else {
            return;
        };
        let (bx, by) = tv.window_to_buffer_coords(
            gtk4::TextWindowType::Widget,
            x.round() as i32,
            y.round() as i32,
        );
        let iter = if let Some((mut it, trailing)) = tv.iter_at_position(bx, by) {
            if trailing > 0 && !it.ends_line() {
                it.forward_chars(trailing);
            }
            it
        } else if let Some(it) = tv.iter_at_location(bx, by) {
            it
        } else {
            tv.line_at_y(by.max(0)).0
        };
        let click_char = iter.offset().max(0) as usize;
        let exact_byte = source_text
            .char_indices()
            .nth(click_char)
            .map_or(source_text.len(), |(b, _)| b) as u64;
        let rect = tv.iter_location(&iter);
        let (_, wy) = tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
        let vp_y = ctx.measure_viewport_y(tv.upcast_ref(), 0.0, f64::from(wy));
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        ctx.emit(
            exact_byte,
            exact_byte,
            vp_y,
            ReadingDoubleClickTarget::Prose {
                exact_source_byte: exact_byte,
            },
        );
    });
    text_view.add_controller(click);
}

fn attach_reading_source_block_double_click(
    widget: &gtk4::Widget,
    source_byte_start: u64,
    source_byte_end: u64,
    ctx: ReadingDoubleClickCtx,
) {
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak_w = widget.downgrade();
    click.connect_pressed(move |gesture, n_press, x, y| {
        if n_press != 2 || !has_no_dblclick_modifiers(gesture) {
            return;
        }
        let Some(w) = weak_w.upgrade() else {
            return;
        };
        if let Some(picked) = w.pick(x, y, gtk4::PickFlags::DEFAULT)
            && is_chrome_widget(&picked)
        {
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let vp_y = ctx.measure_source_block_viewport_y(&w, y);
        ctx.emit(
            source_byte_start,
            source_byte_end,
            vp_y,
            ReadingDoubleClickTarget::SourceBlock,
        );
    });
    widget.add_controller(click);
}

fn attach_reading_diagram_double_click(
    card: &DiagramCard,
    source_byte_start: u64,
    source_byte_end: u64,
    ctx: ReadingDoubleClickCtx,
    targets: &Rc<RefCell<DoubleClickTargets>>,
) {
    let source_ctx = ctx.clone();
    card.set_on_source(Rc::new(move |first_line, last_line| {
        source_ctx.emit(
            source_byte_start,
            source_byte_end,
            12.0,
            ReadingDoubleClickTarget::DiagramNode {
                first_line,
                last_line,
            },
        );
    }));
    let root = card.widget().clone();
    let holder = Rc::new(card.clone());
    let weak_card = Rc::downgrade(&holder);
    targets.borrow_mut().diagrams.push(holder);
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(move |gesture, n_press, x, y| {
        if n_press != 2 || !has_no_dblclick_modifiers(gesture) {
            return;
        }
        let Some(card_cb) = weak_card.upgrade() else {
            return;
        };
        if card_cb.should_exclude_double_click_at(x, y) {
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let vp_y = ctx.measure_source_block_viewport_y(card_cb.widget(), y);
        ctx.emit(
            source_byte_start,
            source_byte_end,
            vp_y,
            ReadingDoubleClickTarget::SourceBlock,
        );
    });
    root.add_controller(click);
}

fn attach_reading_embed_double_click(
    embed: &EmbedCard,
    source_byte_start: u64,
    source_byte_end: u64,
    ctx: ReadingDoubleClickCtx,
    targets: &Rc<RefCell<DoubleClickTargets>>,
) {
    let root = embed.widget().clone();
    let holder = Rc::new(embed.clone());
    let weak_embed = Rc::downgrade(&holder);
    targets.borrow_mut().embeds.push(holder);
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(move |gesture, n_press, x, y| {
        if n_press != 2 || !has_no_dblclick_modifiers(gesture) {
            return;
        }
        let Some(embed_cb) = weak_embed.upgrade() else {
            return;
        };
        if embed_cb.should_exclude_double_click_at(x, y) {
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let vp_y = ctx.measure_source_block_viewport_y(embed_cb.widget(), y);
        ctx.emit(
            source_byte_start,
            source_byte_end,
            vp_y,
            ReadingDoubleClickTarget::SourceBlock,
        );
    });
    root.add_controller(click);
}

fn attach_reading_code_block_double_click(
    card: &CodeBlockCard,
    source_byte_start: u64,
    source_byte_end: u64,
    ctx: ReadingDoubleClickCtx,
) {
    let root = card.widget().clone();
    let tv_weak = card.text_view().downgrade();
    let tools_weak = card.tools_box().downgrade();
    let root_weak = root.downgrade();
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(move |gesture, n_press, x, y| {
        if n_press != 2 || !has_no_dblclick_modifiers(gesture) {
            return;
        }
        let (Some(root_w), Some(tv)) = (root_weak.upgrade(), tv_weak.upgrade()) else {
            return;
        };
        if let Some(picked) = root_w.pick(x, y, gtk4::PickFlags::DEFAULT) {
            if is_chrome_widget(&picked) {
                return;
            }
            if let Some(tools) = tools_weak.upgrade()
                && (picked == tools || picked.is_ancestor(&tools))
            {
                return;
            }
            let in_body = picked == tv || picked.is_ancestor(&tv);
            let (inner_off, iter) = if in_body
                && let Some(pt) =
                    root_w.compute_point(&tv, &graphene::Point::new(x as f32, y as f32))
            {
                let it = crate::editor::code_block_editor::iter_for_widget_point(
                    &tv,
                    f64::from(pt.x()),
                    f64::from(pt.y()),
                );
                (it.offset().max(0) as usize, it)
            } else {
                (0usize, tv.buffer().start_iter())
            };
            let rect = tv.iter_location(&iter);
            let (_, wy) =
                tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
            let vp_y = ctx.measure_viewport_y(tv.upcast_ref(), 0.0, f64::from(wy));
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            ctx.emit(
                source_byte_start,
                source_byte_end,
                vp_y,
                ReadingDoubleClickTarget::CodeBlock {
                    inner_char_offset: Some(inner_off),
                },
            );
        }
    });
    root.add_controller(click);
}

fn attach_single_table_cell_double_click(
    cell: &crate::render::media::ReadingTableCell,
    source_byte_start: u64,
    source_byte_end: u64,
    ctx: ReadingDoubleClickCtx,
) {
    let frame = cell.frame.clone();
    let frame_weak = cell.frame.downgrade();
    let content_weak = cell.content.downgrade();
    let row = cell.row;
    let col = cell.col;
    let link_ranges = cell.link_ranges.clone();
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(move |gesture, n_press, x, y| {
        if n_press != 2 || !has_no_dblclick_modifiers(gesture) {
            return;
        }
        let (Some(frame_w), Some(content_w)) = (frame_weak.upgrade(), content_weak.upgrade())
        else {
            return;
        };
        if let Some(picked) = frame_w.pick(x, y, gtk4::PickFlags::DEFAULT)
            && is_chrome_widget(&picked)
        {
            return;
        }
        if crate::render::media::ReadingTableCell::is_point_over_link_in(
            &frame_w,
            &content_w,
            link_ranges.as_ref(),
            x,
            y,
        ) {
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let vp_y = ctx.measure_viewport_y(frame_w.upcast_ref(), 0.0, 0.0);
        ctx.emit(
            source_byte_start,
            source_byte_end,
            vp_y,
            ReadingDoubleClickTarget::TableCell { row, col },
        );
    });
    frame.add_controller(click);
}

fn attach_reading_table_double_click(
    table: &TableBlock,
    source_byte_start: u64,
    source_byte_end: u64,
    ctx: ReadingDoubleClickCtx,
) {
    for cell in table.cells() {
        attach_single_table_cell_double_click(
            &cell,
            source_byte_start,
            source_byte_end,
            ctx.clone(),
        );
    }
    if table.is_virtualized() {
        table.set_on_row_mounted(Rc::new(move |cell| {
            attach_single_table_cell_double_click(
                cell,
                source_byte_start,
                source_byte_end,
                ctx.clone(),
            );
        }));
    }
}

fn is_point_over_text_link(tv: &gtk4::TextView, spans: &[LinkSpan], x: f64, y: f64) -> bool {
    if spans.is_empty() {
        return false;
    }
    let (bx, by) = tv.window_to_buffer_coords(
        gtk4::TextWindowType::Widget,
        x.round() as i32,
        y.round() as i32,
    );
    tv.iter_at_location(bx, by).is_some_and(|it| {
        let off = it.offset();
        spans
            .iter()
            .any(|s| off >= s.char_start && off < s.char_end)
    })
}

fn attach_reading_text_double_click(
    text_view: &gtk4::TextView,
    link_spans: &Rc<Vec<LinkSpan>>,
    inline_anchors: &[InlineAnchor],
    source_spans: &[DisplaySourceSpan],
    source_anchors: &[(u64, i32)],
    source_text: &Arc<str>,
    ctx: ReadingDoubleClickCtx,
) {
    let weak_tv = text_view.downgrade();
    let spans_cb = Rc::clone(link_spans);
    let inline_meta: Vec<(i32, gtk4::glib::WeakRef<gtk4::Widget>, u64, u64)> = inline_anchors
        .iter()
        .map(|a| {
            (
                a.local_char_pos as i32,
                a.widget.downgrade(),
                a.source_byte_start,
                a.source_byte_end,
            )
        })
        .collect();
    let src_spans: Vec<DisplaySourceSpan> = source_spans.to_vec();
    let src_anchors: Vec<(u64, i32)> = source_anchors.to_vec();
    let shared_src = Arc::clone(source_text);

    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(move |gesture, n_press, x, y| {
        if n_press != 2 || !has_no_dblclick_modifiers(gesture) {
            return;
        }
        let Some(tv) = weak_tv.upgrade() else {
            return;
        };
        if is_point_over_text_link(&tv, &spans_cb, x, y) {
            return;
        }
        let buf = tv.buffer();

        // 1. 优先识别行内数学公式子控件（InlineMathCanvas / TextChildAnchor）
        if let Some(picked) = tv.pick(x, y, gtk4::PickFlags::DEFAULT) {
            for (pos, weak_w, sb0, sb1) in &inline_meta {
                if let Some(w) = weak_w.upgrade()
                    && (picked == w || picked.is_ancestor(&w))
                {
                    let iter = buf.iter_at_offset((*pos).clamp(0, buf.char_count()));
                    let rect = tv.iter_location(&iter);
                    let (_, wy) = tv.buffer_to_window_coords(
                        gtk4::TextWindowType::Widget,
                        rect.x(),
                        rect.y(),
                    );
                    let vp_y = ctx.measure_viewport_y(tv.upcast_ref(), 0.0, f64::from(wy));
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    ctx.emit(
                        *sb0,
                        *sb1,
                        vp_y,
                        ReadingDoubleClickTarget::Prose {
                            exact_source_byte: *sb0,
                        },
                    );
                    return;
                }
            }
        }

        let (bx, by) = tv.window_to_buffer_coords(
            gtk4::TextWindowType::Widget,
            x.round() as i32,
            y.round() as i32,
        );
        let iter = if let Some((mut it, trailing)) = tv.iter_at_position(bx, by) {
            if trailing > 0 && !it.ends_line() {
                it.forward_chars(trailing);
            }
            it
        } else if let Some(it) = tv.iter_at_location(bx, by) {
            it
        } else {
            tv.line_at_y(by.max(0)).0
        };
        let click_char = iter.offset();

        // 也兜底命中 U+FFFC 锚点字符（如点在行内公式边界像素上）
        if let Some((pos, _, sb0, sb1)) = inline_meta
            .iter()
            .find(|(pos, _, _, _)| *pos == click_char || (*pos + 1 == click_char && bx > 0))
        {
            let it_anchor = buf.iter_at_offset((*pos).clamp(0, buf.char_count()));
            let rect = tv.iter_location(&it_anchor);
            let (_, wy) =
                tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
            let vp_y = ctx.measure_viewport_y(tv.upcast_ref(), 0.0, f64::from(wy));
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            ctx.emit(
                *sb0,
                *sb1,
                vp_y,
                ReadingDoubleClickTarget::Prose {
                    exact_source_byte: *sb0,
                },
            );
            return;
        }

        let rect = tv.iter_location(&iter);
        let (_, wy) = tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
        let vp_y = ctx.measure_viewport_y(tv.upcast_ref(), 0.0, f64::from(wy));

        // 2. 命中 DisplaySourceSpan：优先精确区间（含 Frontmatter 条）
        let matched_span = src_spans
            .iter()
            .find(|sp| click_char >= sp.disp_char_start && click_char < sp.disp_char_end)
            .or_else(|| {
                src_spans
                    .iter()
                    .rev()
                    .find(|sp| click_char >= sp.disp_char_start && click_char <= sp.disp_char_end)
            });

        if let Some(sp) = matched_span {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            if sp.kind == DisplaySpanKind::Frontmatter {
                ctx.emit(
                    sp.src_byte_start,
                    sp.src_byte_end,
                    vp_y,
                    ReadingDoubleClickTarget::SourceBlock,
                );
                return;
            }
            let total = buf.char_count();
            let s_it = buf.iter_at_offset(sp.disp_char_start.clamp(0, total));
            let e_it = buf.iter_at_offset(sp.disp_char_end.clamp(0, total));
            let disp_slice = buf.slice(&s_it, &e_it, true).to_string();
            let sb0 = (sp.src_byte_start as usize).min(shared_src.len());
            let sb1 = (sp.src_byte_end as usize).min(shared_src.len()).max(sb0);
            let src_slice = shared_src.get(sb0..sb1).unwrap_or("");
            let rel_char = click_char.saturating_sub(sp.disp_char_start).max(0) as usize;
            let exact_byte = map_display_char_to_source_byte(
                &disp_slice,
                rel_char,
                src_slice,
                sp.src_byte_start,
            );
            ctx.emit(
                sp.src_byte_start,
                sp.src_byte_end,
                vp_y,
                ReadingDoubleClickTarget::Prose {
                    exact_source_byte: exact_byte,
                },
            );
            return;
        }

        // 3. 兜底使用重映射后的 source_anchors 回推源字节偏移
        let (src_u16, _) = resolve_reading_anchor_pair(&src_anchors, click_char);
        let exact_byte = Utf16Mapper::new(&shared_src).utf16_to_byte(src_u16 as usize) as u64;
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        ctx.emit(
            exact_byte,
            exact_byte,
            vp_y,
            ReadingDoubleClickTarget::Prose {
                exact_source_byte: exact_byte,
            },
        );
    });
    text_view.add_controller(click);
}

/// 识别阅读态列表行、直接剥离嵌套列表前导缩进字符区间（取代 `invisible(true)` 以根治 GTK4 4.22 `GNOME/gtk#8346`），
/// 并以单一 O(N) 前缀表同步重映射 `runs`、`inline_anchors`、`link_spans`、`source_anchors`、`source_spans`、`callout_blocks` 与 `marker_char_offset`。
#[cfg_attr(not(test), allow(dead_code))]
fn strip_reading_list_indents<A>(
    text: &mut String,
    runs: &mut Vec<(i32, i32, u32)>,
    inline_anchors: &mut Vec<A>,
    anchor_pos: impl FnMut(&mut A) -> &mut usize,
    link_spans: &mut Vec<LinkSpan>,
    source_anchors: &mut [(u64, i32)],
    source_spans: &mut Vec<DisplaySourceSpan>,
) -> Vec<ReadingListLineMeta> {
    let mut ignored_callouts = Vec::new();
    strip_reading_list_indents_with_callouts(
        text,
        runs,
        inline_anchors,
        anchor_pos,
        link_spans,
        source_anchors,
        source_spans,
        &mut ignored_callouts,
    )
}

#[allow(clippy::too_many_arguments)]
fn strip_reading_list_indents_with_callouts<A>(
    text: &mut String,
    runs: &mut Vec<(i32, i32, u32)>,
    inline_anchors: &mut Vec<A>,
    mut anchor_pos: impl FnMut(&mut A) -> &mut usize,
    link_spans: &mut Vec<LinkSpan>,
    source_anchors: &mut [(u64, i32)],
    source_spans: &mut Vec<DisplaySourceSpan>,
    callout_blocks: &mut Vec<ReadingCalloutMeta>,
) -> Vec<ReadingListLineMeta> {
    let mut stripped_char_ranges: Vec<(usize, usize)> = Vec::new();
    let mut stripped_byte_ranges: Vec<(usize, usize)> = Vec::new();
    let mut list_lines: Vec<ReadingListLineMeta> = Vec::new();
    let mut bullet_replacements: Vec<(usize, usize, char)> = Vec::new();

    let mut stack = MonotonicListStack::new();
    let mut run_cursor = 0usize;
    let mut line_char_start = 0usize;
    let mut line_byte_start = 0usize;

    for (line_idx, raw_line) in text.split_inclusive('\n').enumerate() {
        let line_no_nl = raw_line.trim_end_matches(['\r', '\n']);
        let line_chars = raw_line.chars().count();
        let line_char_end = line_char_start + line_chars;
        let line_cs_i32 = line_char_start as i32;
        let line_ce_i32 = line_char_end as i32;

        while run_cursor < runs.len() && runs[run_cursor].1 <= line_cs_i32 {
            run_cursor += 1;
        }
        let mut combined_mask = 0u32;
        let mut scan = run_cursor;
        while scan < runs.len() && runs[scan].0 < line_ce_i32 {
            if runs[scan].1 > line_cs_i32 {
                combined_mask |= runs[scan].2;
            }
            scan += 1;
        }

        let in_protected = (combined_mask & (32 | 65536 | 16384)) != 0;
        let (group, quote_extra) = if (combined_mask & (4096 | MASK_CALLOUT_BLOCK)) != 0 {
            (2usize, 16i32)
        } else if (combined_mask & 64) != 0 {
            (1usize, 18i32)
        } else {
            (0usize, 0i32)
        };

        if let Some((parsed, depth)) = stack.feed_line(line_no_nl, in_protected, Some(group)) {
            if parsed.indent_char_end > parsed.indent_char_start {
                let indent_byte_start = line_no_nl
                    .char_indices()
                    .nth(parsed.indent_char_start)
                    .map_or(line_no_nl.len(), |(b, _)| b);
                let indent_byte_end = parsed.marker_byte_start;
                if indent_byte_end > indent_byte_start {
                    stripped_char_ranges.push((
                        line_char_start + parsed.indent_char_start,
                        line_char_start + parsed.indent_char_end,
                    ));
                    stripped_byte_ranges.push((
                        line_byte_start + indent_byte_start,
                        line_byte_start + indent_byte_end,
                    ));
                }
            }
            let mut marker_text =
                line_no_nl[parsed.marker_byte_start..parsed.content_byte_start].to_string();
            if parsed.kind == ListMarkerKind::Unordered && parsed.is_reading_symbol {
                let sym = unordered_bullet_for_depth(depth);
                if depth > 0
                    && let Some(first_ch) = marker_text.chars().next()
                {
                    bullet_replacements.push((
                        line_byte_start + parsed.marker_byte_start,
                        first_ch.len_utf8(),
                        sym,
                    ));
                    let mut updated = String::with_capacity(marker_text.len());
                    updated.push(sym);
                    updated.push_str(&marker_text[first_ch.len_utf8()..]);
                    marker_text = updated;
                }
            }
            list_lines.push(ReadingListLineMeta {
                line_idx: line_idx as i32,
                depth,
                quote_extra,
                marker_text,
                marker_char_offset: (line_char_start + parsed.marker_char_start) as i32,
                kind: parsed.kind,
                is_reading_symbol: parsed.is_reading_symbol,
            });
        }

        line_char_start = line_char_end;
        line_byte_start += raw_line.len();
    }

    if !stripped_byte_ranges.is_empty() || !bullet_replacements.is_empty() {
        let mut new_text = String::with_capacity(text.len());
        let mut byte_cursor = 0usize;
        let mut strip_idx = 0usize;
        let mut repl_idx = 0usize;
        while strip_idx < stripped_byte_ranges.len() || repl_idx < bullet_replacements.len() {
            let next_strip = stripped_byte_ranges.get(strip_idx).map(|&(s, _)| s);
            let next_repl = bullet_replacements.get(repl_idx).map(|&(s, _, _)| s);
            match (next_strip, next_repl) {
                (Some(ss), Some(rs)) if ss <= rs => {
                    let (s, e) = stripped_byte_ranges[strip_idx];
                    if s > byte_cursor {
                        new_text.push_str(&text[byte_cursor..s]);
                    }
                    byte_cursor = e.max(byte_cursor);
                    strip_idx += 1;
                }
                (Some(_), None) => {
                    let (s, e) = stripped_byte_ranges[strip_idx];
                    if s > byte_cursor {
                        new_text.push_str(&text[byte_cursor..s]);
                    }
                    byte_cursor = e.max(byte_cursor);
                    strip_idx += 1;
                }
                (_, Some(_)) => {
                    let (s, old_len, sym) = bullet_replacements[repl_idx];
                    if s > byte_cursor {
                        new_text.push_str(&text[byte_cursor..s]);
                    }
                    new_text.push(sym);
                    byte_cursor = (s + old_len).max(byte_cursor);
                    repl_idx += 1;
                }
                (None, None) => break,
            }
        }
        if byte_cursor < text.len() {
            new_text.push_str(&text[byte_cursor..]);
        }
        *text = new_text;
    }

    if !stripped_char_ranges.is_empty() {
        let old_char_len = line_char_start;
        let mut old_to_new = Vec::with_capacity(old_char_len + 1);
        let mut cursor = 0usize;
        let mut new_pos = 0i32;
        for &(rem_s, rem_e) in &stripped_char_ranges {
            let s = rem_s.clamp(cursor, old_char_len);
            let e = rem_e.clamp(s, old_char_len);
            while cursor < s {
                old_to_new.push(new_pos);
                new_pos += 1;
                cursor += 1;
            }
            while cursor < e {
                old_to_new.push(new_pos);
                cursor += 1;
            }
        }
        while cursor <= old_char_len {
            old_to_new.push(new_pos);
            new_pos += 1;
            cursor += 1;
        }

        let map_char = |off: i32| -> i32 {
            let idx = (off.max(0) as usize).min(old_char_len);
            old_to_new[idx]
        };

        runs.retain_mut(|(cs, ce, _)| {
            let ns = map_char(*cs);
            let ne = map_char(*ce);
            *cs = ns;
            *ce = ne;
            ns < ne
        });

        inline_anchors.retain_mut(|anchor| {
            let pos = anchor_pos(anchor);
            if *pos >= old_char_len {
                return false;
            }
            let ns = old_to_new[*pos];
            let ne = old_to_new[*pos + 1];
            if ns < ne {
                *pos = ns as usize;
                true
            } else {
                false
            }
        });

        link_spans.retain_mut(|span| {
            let ns = map_char(span.char_start);
            let ne = map_char(span.char_end);
            span.char_start = ns;
            span.char_end = ne;
            ns < ne
        });

        for (_, ch) in source_anchors.iter_mut() {
            *ch = map_char(*ch);
        }

        source_spans.retain_mut(|sp| {
            let ns = map_char(sp.disp_char_start);
            let ne = map_char(sp.disp_char_end);
            sp.disp_char_start = ns;
            sp.disp_char_end = ne;
            ns < ne
        });

        callout_blocks.retain_mut(|co| {
            let ns = map_char(co.start_char);
            let ne = map_char(co.end_char);
            let nh = map_char(co.header_char).clamp(ns, ne);
            co.start_char = ns;
            co.end_char = ne;
            co.header_char = nh;
            ns < ne
        });

        for meta in list_lines.iter_mut() {
            meta.marker_char_offset = map_char(meta.marker_char_offset);
        }
    }

    list_lines
}

fn apply_reading_list_layout(
    text_view: &gtk4::TextView,
    buffer: &gtk4::TextBuffer,
    layout: &ReadingListLayoutState,
    avail_w: f64,
) {
    let start_all = buffer.start_iter();
    let end_all = buffer.end_iter();
    {
        let applied = layout.applied_tags.borrow();
        for tag in applied.iter() {
            buffer.remove_tag(tag, &start_all, &end_all);
        }
    }

    let tag_table = buffer.tag_table();
    let list_above_base = unified_list_above_px(layout.font_size, layout.embedded);
    let mut width_cache: HashMap<(String, bool), i32> = HashMap::new();
    let mut bullet_sp_cache: HashMap<String, (i32, gtk4::TextTag)> = HashMap::new();
    let mut used_tags: HashMap<(i32, i32, i32), gtk4::TextTag> = HashMap::new();

    for meta in layout.lines.iter() {
        let Some(line_start) = buffer.iter_at_line(meta.line_idx) else {
            continue;
        };
        let mut line_end = line_start;
        if !line_end.ends_line() {
            let _ = line_end.forward_to_line_end();
        }
        if line_end.offset() == line_start.offset() && !line_end.is_end() {
            let _ = line_end.forward_char();
        }
        if line_end.offset() <= line_start.offset() {
            continue;
        }

        let is_task = matches!(meta.kind, ListMarkerKind::Task { .. });
        let is_unordered_sym =
            meta.is_reading_symbol && matches!(meta.kind, ListMarkerKind::Unordered);
        let bullet_sp = if is_unordered_sym {
            let (sp, sp_tag) = bullet_sp_cache
                .entry(meta.marker_text.clone())
                .or_insert_with(|| {
                    let sp = bullet_slot_letter_spacing_pango(
                        text_view,
                        &meta.marker_text,
                        layout.font_size,
                    );
                    let tag_name = match meta.depth % 3 {
                        0 => "reading_bullet_spacing",
                        1 => "reading_bullet_spacing_1",
                        _ => "reading_bullet_spacing_2",
                    };
                    let tag = if let Some(existing) = tag_table.lookup(tag_name) {
                        existing
                    } else {
                        let created = gtk4::TextTag::builder().name(tag_name).build();
                        tag_table.add(&created);
                        created
                    };
                    tag.set_letter_spacing(sp);
                    (sp, tag)
                });
            let ms = meta.marker_char_offset;
            let me = ms + meta.marker_text.chars().count() as i32;
            let total = buffer.char_count();
            if ms >= 0 && me <= total {
                buffer.apply_tag(
                    sp_tag,
                    &buffer.iter_at_offset(ms),
                    &buffer.iter_at_offset(me),
                );
            }
            Some(*sp)
        } else {
            None
        };
        let marker_w = *width_cache
            .entry((meta.marker_text.clone(), is_task))
            .or_insert_with(|| {
                let first_len = meta.marker_text.chars().next().map_or(0, char::len_utf8);
                let semibold = is_task.then_some((0, first_len));
                let sp_span = bullet_sp.map(|sp| (0, meta.marker_text.len(), sp));
                measure_prefix_width_px_with_spacing(
                    text_view,
                    &meta.marker_text,
                    semibold,
                    sp_span,
                    false,
                )
            });

        let (left_margin, neg_indent) = reading_list_layout_metrics(
            layout.font_size,
            avail_w,
            meta.depth,
            meta.quote_extra,
            marker_w,
        );

        let above_px = if layout.is_first_segment && meta.line_idx == 0 {
            0
        } else {
            list_above_base
        };
        let tag = used_tags
            .entry((left_margin, neg_indent, above_px))
            .or_insert_with(|| {
                let name = format!(
                    "reading_list_m{left_margin}_i{}_a{above_px}",
                    (-neg_indent).max(0)
                );
                if let Some(existing) = tag_table.lookup(&name) {
                    existing
                } else {
                    let created = gtk4::TextTag::builder()
                        .name(&name)
                        .left_margin(left_margin)
                        .indent(neg_indent)
                        .pixels_above_lines(above_px)
                        .pixels_below_lines(0)
                        .build();
                    tag_table.add(&created);
                    created
                }
            });
        buffer.apply_tag(tag, &line_start, &line_end);
    }

    *layout.applied_tags.borrow_mut() = used_tags.into_values().collect();
    layout.last_avail_w.set(avail_w.round().max(120.0) as i32);
}

fn install_text_segment(
    mut data: TextSegmentData,
    env: &ReadingEnv,
    embedded: bool,
    is_first_segment: bool,
    dblclick_ctx: Option<&ReadingDoubleClickCtx>,
) -> (gtk4::Widget, TextSegment) {
    let tag_table = create_reading_tag_table_for_font(env.font_size, embedded);
    let tag_set = MaskTagSet::new(&tag_table);
    let list_lines = strip_reading_list_indents_with_callouts(
        &mut data.text,
        &mut data.runs,
        &mut data.inline_anchors,
        |anchor| &mut anchor.local_char_pos,
        &mut data.link_spans,
        &mut data.source_anchors,
        &mut data.source_spans,
        &mut data.callout_blocks,
    );

    let buffer = gtk4::TextBuffer::new(Some(&tag_table));
    buffer.set_text(&data.text);
    let spans = Rc::new(data.link_spans);

    let has_accent_bars = data
        .runs
        .iter()
        .any(|(_, _, mask)| (mask & (64 | 4096 | MASK_CALLOUT_BLOCK)) != 0);
    let has_h1 = data
        .runs
        .iter()
        .any(|(_, _, mask)| ((mask >> 24) & 0xff) == 1);
    let has_inline_code = data.runs.iter().any(|(_, _, mask)| (mask & 16) != 0);
    for (cs, ce, mask) in data.runs {
        if cs < ce {
            apply_mask_tags_cached(
                &buffer,
                &tag_set,
                &buffer.iter_at_offset(cs),
                &buffer.iter_at_offset(ce),
                mask,
            );
        }
    }

    // 应用结构化 Frontmatter 键/值/徽章/标签微胶囊层次标签
    if let Some(ref fm) = data.frontmatter_layout {
        let total = buffer.char_count();
        let apply_fm_span = |tag_name: &str, (s, e): (i32, i32)| {
            if let Some(tag) = tag_table.lookup(tag_name) {
                let cs = s.clamp(0, total);
                let ce = e.clamp(cs, total);
                if ce > cs {
                    buffer.apply_tag(&tag, &buffer.iter_at_offset(cs), &buffer.iter_at_offset(ce));
                }
            }
        };
        apply_fm_span("fm_badge", fm.badge_span);
        for &sp in &fm.key_spans {
            apply_fm_span("fm_key", sp);
        }
        for &sp in &fm.value_spans {
            apply_fm_span("fm_value", sp);
        }
        for &sp in &fm.tag_spans {
            apply_fm_span("fm_tag", sp);
        }
        for &sp in &fm.sep_spans {
            apply_fm_span("fm_sep", sp);
        }
    }

    // 为阅读态每个 Callout 标题行施加首行图标缩进（为 14.5px 矢量图标 + 6.5px 间距留槽）
    if let Some(indent_tag) = tag_table.lookup("callout_icon_indent") {
        let total = buffer.char_count();
        for co in &data.callout_blocks {
            let hc = co.header_char.clamp(0, total);
            let s_it = buffer.iter_at_offset(hc);
            let mut e_it = s_it;
            if !e_it.ends_line() {
                let _ = e_it.forward_to_line_end();
            }
            if e_it.offset() > s_it.offset() {
                buffer.apply_tag(&indent_tag, &s_it, &e_it);
            }
        }
    }

    // 对阅读态无序符号（•/◦/▪）与任务符号（☐/☑）施加透明占位标签，由覆盖层调用共享 Cairo 矢量绘制函数原位绘制；
    // 同时对已完成任务行正文施加轻度视觉退后标签（task_done_text）。
    let reading_bullet_masked = tag_table.lookup("reading_bullet_masked");
    let reading_task_masked = tag_table.lookup("reading_task_masked");
    let task_done_text_tag = tag_table.lookup("task_done_text");
    let total_chars = buffer.char_count();
    for meta in &list_lines {
        if !meta.is_reading_symbol {
            continue;
        }
        let s = meta.marker_char_offset;
        let e = s + 1;
        if s < 0 || e > total_chars {
            continue;
        }
        match meta.kind {
            ListMarkerKind::Unordered => {
                if let Some(ref tag) = reading_bullet_masked {
                    buffer.apply_tag(tag, &buffer.iter_at_offset(s), &buffer.iter_at_offset(e));
                }
            }
            ListMarkerKind::Task { checked } => {
                if let Some(ref tag) = reading_task_masked {
                    buffer.apply_tag(tag, &buffer.iter_at_offset(s), &buffer.iter_at_offset(e));
                }
                if checked
                    && let Some(ref done_tag) = task_done_text_tag
                    && let Some(line_start_it) = buffer.iter_at_line(meta.line_idx)
                {
                    let content_start = (s + meta.marker_text.chars().count() as i32)
                        .clamp(line_start_it.offset(), total_chars);
                    let s_it = buffer.iter_at_offset(content_start);
                    let mut e_it = s_it;
                    if !e_it.ends_line() {
                        let _ = e_it.forward_to_line_end();
                    }
                    if e_it.offset() > s_it.offset() {
                        buffer.apply_tag(done_tag, &s_it, &e_it);
                    }
                }
            }
            ListMarkerKind::Ordered => {}
        }
    }

    if let Some(blank_tag) = tag_table.lookup("blank_line") {
        let codeblock_tag = tag_table.lookup("codeblock");
        let mut cursor = buffer.start_iter();
        for segment in data.text.split_inclusive('\n') {
            let seg_chars = segment.chars().count() as i32;
            let mut next = cursor;
            next.forward_chars(seg_chars);
            if segment.ends_with('\n') && segment.trim().is_empty() {
                let in_codeblock = codeblock_tag.as_ref().is_some_and(|ct| cursor.has_tag(ct));
                if !in_codeblock {
                    buffer.apply_tag(&blank_tag, &cursor, &next);
                }
            }
            cursor = next;
        }
    }

    if is_first_segment {
        sync_first_line_no_top_pad(&buffer);
    }

    let is_agent_inline =
        embedded && env.note_path == crate::agent::message_renderer::VIRTUAL_AGENT_DOC_ID;
    let h_margin = if embedded && !is_agent_inline { 4 } else { 0 };
    let text_view = gtk4::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .left_margin(h_margin)
        .right_margin(h_margin)
        .top_margin(if embedded { 2 } else { 0 })
        .bottom_margin(if embedded { 2 } else { 0 })
        .pixels_above_lines(unified_prose_above_px(env.font_size, embedded))
        .pixels_below_lines(0)
        .pixels_inside_wrap(2)
        .vexpand(false)
        .hexpand(true)
        .build();
    text_view.add_css_class(if embedded {
        "hortus-embedded-reading-view"
    } else {
        "hortus-reading-view"
    });
    if embedded {
        // Agent 富回复与嵌入阅读块：退掉 `.view`，交给 `.inline` 透明文本类，
        // 避免用户级 libadwaita 样式表把正文涂成实心底色；普通全页阅读视图保持原样。
        text_view.remove_css_class("view");
        text_view.add_css_class("inline");
    }

    // 按 0.5px 精度在当前分段 tag_table 内缓存去重 rise 标签，避免每个行内公式新建匿名 TextTag。
    let mut rise_tags: HashMap<i32, gtk4::TextTag> = HashMap::new();
    let rise_step = (pango::SCALE / 2).max(1);
    for anchor_item in data.inline_anchors.iter().rev() {
        let off = anchor_item.local_char_pos as i32;
        if off < 0 || off >= buffer.char_count() {
            continue;
        }
        let mut s_it = buffer.iter_at_offset(off);
        let mut e_it = buffer.iter_at_offset(off + 1);
        buffer.delete(&mut s_it, &mut e_it);
        let anchor = buffer.create_child_anchor(&mut s_it);
        text_view.add_child_at_anchor(&anchor_item.widget, &anchor);
        if anchor_item.rise_pango != 0 {
            let q_rise = ((f64::from(anchor_item.rise_pango) / f64::from(rise_step)).round()
                as i32)
                * rise_step;
            if q_rise != 0 {
                let tag = rise_tags.entry(q_rise).or_insert_with(|| {
                    let t = gtk4::TextTag::builder().rise(q_rise).build();
                    tag_table.add(&t);
                    t
                });
                let s_anchor = buffer.iter_at_child_anchor(&anchor);
                let mut e_anchor = s_anchor;
                e_anchor.forward_char();
                buffer.apply_tag(tag, &s_anchor, &e_anchor);
            }
        }
    }

    let list_lines_rc = Rc::new(list_lines);
    let has_vector_markers = list_lines_rc.iter().any(|m| {
        m.is_reading_symbol
            && matches!(
                m.kind,
                ListMarkerKind::Unordered | ListMarkerKind::Task { .. }
            )
    });
    let list_layout = if list_lines_rc.is_empty() {
        None
    } else {
        let state = ReadingListLayoutState {
            font_size: env.font_size,
            embedded,
            is_first_segment,
            last_avail_w: Rc::new(std::cell::Cell::new(0)),
            lines: Rc::clone(&list_lines_rc),
            applied_tags: Rc::new(RefCell::new(Vec::new())),
        };
        apply_reading_list_layout(&text_view, &buffer, &state, env.content_width);
        // 控件映射至真实窗口并完成 CSS 字号级联后，用真实 Pango 上下文校准列表悬挂缩进（仅持 Weak，零循环引用）
        {
            let tv_weak = text_view.downgrade();
            let buf_weak = buffer.downgrade();
            let state_map = state.clone();
            text_view.connect_map(move |_| {
                if let (Some(tv), Some(buf)) = (tv_weak.upgrade(), buf_weak.upgrade()) {
                    let w = f64::from(state_map.last_avail_w.get()).max(120.0);
                    apply_reading_list_layout(&tv, &buf, &state_map, w);
                }
            });
        }
        Some(state)
    };

    let mut link_dispatcher = None;
    if !spans.is_empty() {
        let hovered_span: Rc<std::cell::Cell<Option<(i32, i32)>>> =
            Rc::new(std::cell::Cell::new(None));
        let motion = gtk4::EventControllerMotion::new();
        {
            let tv_weak = text_view.downgrade();
            let spans_m = spans.clone();
            let hovered_m = Rc::clone(&hovered_span);
            motion.connect_motion(move |_, x, y| {
                let Some(tv_m) = tv_weak.upgrade() else {
                    return;
                };
                let (bx, by) =
                    tv_m.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
                let hit = tv_m.iter_at_location(bx, by).and_then(|it| {
                    let off = it.offset();
                    spans_m
                        .iter()
                        .find(|s| off >= s.char_start && off < s.char_end)
                        .map(|s| (s.char_start, s.char_end))
                });
                tv_m.set_cursor_from_name(if hit.is_some() { Some("pointer") } else { None });
                if hovered_m.get() != hit {
                    let buf = tv_m.buffer();
                    if let Some(hover_tag) = buf.tag_table().lookup("link_hover") {
                        let total = buf.char_count();
                        if let Some((ps, pe)) = hovered_m.get() {
                            buf.remove_tag(
                                &hover_tag,
                                &buf.iter_at_offset(ps.clamp(0, total)),
                                &buf.iter_at_offset(pe.clamp(0, total)),
                            );
                        }
                        if let Some((ns, ne)) = hit {
                            buf.apply_tag(
                                &hover_tag,
                                &buf.iter_at_offset(ns.clamp(0, total)),
                                &buf.iter_at_offset(ne.clamp(0, total)),
                            );
                        }
                    }
                    hovered_m.set(hit);
                }
            });
        }
        {
            let tv_weak = text_view.downgrade();
            let hovered_l = Rc::clone(&hovered_span);
            motion.connect_leave(move |_| {
                if let Some((ps, pe)) = hovered_l.take()
                    && let Some(tv_l) = tv_weak.upgrade()
                {
                    tv_l.set_cursor_from_name(None);
                    let buf = tv_l.buffer();
                    if let Some(hover_tag) = buf.tag_table().lookup("link_hover") {
                        let total = buf.char_count();
                        buf.remove_tag(
                            &hover_tag,
                            &buf.iter_at_offset(ps.clamp(0, total)),
                            &buf.iter_at_offset(pe.clamp(0, total)),
                        );
                    }
                }
            });
        }
        text_view.add_controller(motion);

        let dispatcher = Rc::new(LinkDispatcher {
            spans: spans.clone(),
            callbacks: env.callbacks.clone(),
            open_tag: env.on_open_tag.clone(),
        });

        let click = gtk4::GestureClick::new();
        click.set_button(1);
        {
            let tv_weak = text_view.downgrade();
            let disp = Rc::clone(&dispatcher);
            click.connect_released(move |_, n_press, x, y| {
                // A-L19-3：链接单击严格限定 n_press == 1，避免双击链接文字重复跳转或误切编辑
                if n_press != 1 {
                    return;
                }
                if let Some(tv) = tv_weak.upgrade() {
                    disp.activate_at_point(&tv, x, y);
                }
            });
        }
        text_view.add_controller(click);
        link_dispatcher = Some(dispatcher);
    }

    if !embedded && let Some(ctx) = dblclick_ctx {
        attach_reading_text_double_click(
            &text_view,
            &spans,
            &data.inline_anchors,
            &data.source_spans,
            &data.source_anchors,
            &data.source_text,
            ctx.clone(),
        );
    }

    let callout_blocks_rc = Rc::new(data.callout_blocks);
    let root_widget: gtk4::Widget =
        if has_accent_bars || has_h1 || has_vector_markers || has_inline_code {
            wrap_reading_block_bars(&text_view, list_lines_rc, callout_blocks_rc)
        } else {
            text_view.clone().upcast()
        };

    let seg = TextSegment {
        view: text_view,
        buffer,
        source_anchors: data.source_anchors,
        source_start: data.source_start,
        source_end: data.source_end,
        link_spans: spans,
        link_dispatcher,
        list_layout,
    };
    (root_widget, seg)
}

fn visible_buffer_char_window(
    tv: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    cr: &cairo::Context,
) -> (i32, i32) {
    let total = buf.char_count().max(0);
    if total == 0 {
        return (0, 0);
    }
    let tv_h = f64::from(tv.height().max(1));
    let mut wy0 = 0.0_f64;
    let mut wy1 = tv_h;

    let vis = tv.visible_rect();
    if vis.height() > 0 {
        let (_, v_top) = tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, vis.y());
        let (_, v_bot) =
            tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, vis.y() + vis.height());
        wy0 = wy0.max(f64::from(v_top));
        wy1 = wy1.min(f64::from(v_bot));
    }
    if let Ok((_, cy0, _, cy1)) = cr.clip_extents()
        && cy0.is_finite()
        && cy1.is_finite()
        && cy1 > cy0
    {
        wy0 = wy0.max(cy0);
        wy1 = wy1.min(cy1);
    }
    if wy1 <= wy0 {
        return (0, 0);
    }

    let margin = 64.0;
    let q_y0 = (wy0 - margin).max(0.0).floor() as i32;
    let q_y1 = (wy1 + margin).min(tv_h).ceil() as i32;
    let (_, by0) = tv.window_to_buffer_coords(gtk4::TextWindowType::Widget, 0, q_y0);
    let (_, by1) = tv.window_to_buffer_coords(gtk4::TextWindowType::Widget, 0, q_y1);
    let (start_it, _) = tv.line_at_y(by0.max(0));
    let (mut end_it, _) = tv.line_at_y(by1.max(0));
    if !end_it.ends_line() {
        end_it.forward_to_line_end();
    }
    (
        start_it.offset().clamp(0, total),
        end_it.offset().clamp(0, total),
    )
}

fn tag_start_iter_for_window(
    buf: &gtk4::TextBuffer,
    tag: &gtk4::TextTag,
    vis_start_char: i32,
) -> gtk4::TextIter {
    let mut iter = buf.iter_at_offset(vis_start_char.clamp(0, buf.char_count()));
    if iter.has_tag(tag) && !iter.starts_tag(Some(tag)) {
        let _ = iter.backward_to_tag_toggle(Some(tag));
    }
    iter
}

fn wrap_reading_block_bars(
    text_view: &gtk4::TextView,
    list_lines: Rc<Vec<ReadingListLineMeta>>,
    callout_blocks: Rc<Vec<ReadingCalloutMeta>>,
) -> gtk4::Widget {
    let overlay = gtk4::Overlay::new();
    overlay.set_hexpand(true);
    overlay.set_vexpand(false);
    overlay.set_child(Some(text_view));

    let bars = gtk4::DrawingArea::new();
    bars.set_can_target(false);
    bars.set_focusable(false);
    bars.set_hexpand(true);
    bars.set_vexpand(true);

    let tv_weak = text_view.downgrade();
    bars.set_draw_func(move |_, cr, _, _| {
        let Some(tv) = tv_weak.upgrade() else { return };
        let buf = tv.buffer();
        let (vis_start, vis_end) = visible_buffer_char_window(&tv, &buf, cr);
        if vis_end < vis_start {
            return;
        }
        let table = buf.tag_table();
        let theme = ThemeContext::current();
        let fg = tv.color();

        if let Some(tag) = table.lookup("quote_block") {
            let color = list_markers::quote_bar_color(theme, &fg);
            draw_tag_left_bars(
                cr,
                &tv,
                &buf,
                &tag,
                list_markers::QUOTE_LEFT_BAR_OFFSET_X,
                list_markers::BLOCK_LEFT_BAR_WIDTH_PX,
                &color,
                vis_start,
                vis_end,
            );
        }
        if !callout_blocks.is_empty() {
            draw_reading_callout_cards(cr, &tv, &buf, &callout_blocks, theme, vis_start, vis_end);
        } else if let Some(tag) = table.lookup("callout_block") {
            draw_reading_callout_cards_from_tag(cr, &tv, &buf, &tag, theme, vis_start, vis_end);
        }
        if let Some(tag) = table.lookup("h1") {
            let h1_alpha = f64::from(h1_rule_alpha(theme));
            draw_reading_h1_rules(
                cr,
                &tv,
                &buf,
                &tag,
                (
                    f64::from(fg.red()),
                    f64::from(fg.green()),
                    f64::from(fg.blue()),
                    h1_alpha,
                ),
                vis_start,
                vis_end,
            );
        }
        if let Some(code_tag) = table.lookup("code") {
            draw_reading_inline_code_pills(cr, &tv, &buf, &code_tag, theme, vis_start, vis_end);
        }
        if !list_lines.is_empty() {
            let colors = ListMarkerColors::from_theme(theme, &fg);
            let total_chars = buf.char_count();
            let first_idx = list_lines.partition_point(|m| m.marker_char_offset < vis_start);
            for meta in &list_lines[first_idx..] {
                if meta.marker_char_offset > vis_end {
                    break;
                }
                if !meta.is_reading_symbol
                    || meta.marker_char_offset < 0
                    || meta.marker_char_offset >= total_chars
                {
                    continue;
                }
                let marker_iter = buf.iter_at_offset(meta.marker_char_offset);
                let rect = tv.iter_location(&marker_iter);
                let (wx, wy) =
                    tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
                match meta.kind {
                    ListMarkerKind::Unordered => {
                        draw_unordered_bullet(
                            cr,
                            f64::from(wx),
                            f64::from(wy),
                            f64::from(rect.height()),
                            meta.depth,
                            &colors,
                        );
                    }
                    ListMarkerKind::Task { checked } => {
                        draw_task_checkbox(
                            cr,
                            f64::from(wx),
                            f64::from(wy),
                            f64::from(rect.height()),
                            checked,
                            &colors,
                        );
                    }
                    ListMarkerKind::Ordered => {}
                }
            }
        }
    });

    overlay.add_overlay(&bars);
    overlay.set_measure_overlay(&bars, false);
    overlay.upcast()
}

fn draw_reading_callout_cards(
    cr: &cairo::Context,
    tv: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    callouts: &[ReadingCalloutMeta],
    theme: ThemeContext,
    vis_start: i32,
    vis_end: i32,
) {
    let total = buf.char_count();
    let x0 = f64::from(tv.left_margin().max(0));
    let x1 = f64::from((tv.width() - tv.right_margin().max(0)).max(tv.left_margin() + 24));
    let card_w = (x1 - x0).max(0.0);
    let view_h = f64::from(tv.height().max(1));
    if card_w < 16.0 {
        return;
    }
    let first = callouts.partition_point(|co| co.end_char < vis_start);
    for co in &callouts[first..] {
        if co.start_char > vis_end {
            break;
        }
        let cs = co.start_char.clamp(0, total);
        let ce = co.end_char.clamp(cs, total);
        if ce <= cs {
            continue;
        }
        let span_start = buf.iter_at_offset(cs);
        let mut last_line_iter = buf.iter_at_offset(ce);
        if last_line_iter.offset() > span_start.offset() && last_line_iter.starts_line() {
            last_line_iter.backward_char();
        }
        let (by0, _) = tv.line_yrange(&span_start);
        let (by1, bh1) = tv.line_yrange(&last_line_iter);
        let (_, wy0) = tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, by0);
        let (_, wy1) = tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, by1 + bh1);
        let card_top = f64::from(wy0) + 2.0;
        let card_bot = (f64::from(wy1) + 4.0).min(view_h - 0.5);
        let card_h = (card_bot - card_top).max(12.0);
        callout::draw_callout_card(cr, x0, card_top, card_w, card_h, co.kind, theme);

        let hc = co.header_char.clamp(0, total);
        if hc < total {
            let hdr_it = buf.iter_at_offset(hc);
            let rect = tv.iter_location(&hdr_it);
            let (_, glyph_wy) =
                tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, rect.x(), rect.y());
            let icon_x = x0 + 16.0;
            callout::draw_callout_icon(
                cr,
                icon_x,
                f64::from(glyph_wy),
                f64::from(rect.height()),
                co.kind,
                theme,
            );
        }
    }
}

fn draw_reading_callout_cards_from_tag(
    cr: &cairo::Context,
    tv: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    tag: &gtk4::TextTag,
    theme: ThemeContext,
    vis_start: i32,
    vis_end: i32,
) {
    let x0 = f64::from(tv.left_margin().max(0));
    let x1 = f64::from((tv.width() - tv.right_margin().max(0)).max(tv.left_margin() + 24));
    let card_w = (x1 - x0).max(0.0);
    let view_h = f64::from(tv.height().max(1));
    if card_w < 16.0 {
        return;
    }
    let mut iter = tag_start_iter_for_window(buf, tag, vis_start);
    while !iter.is_end() && iter.offset() <= vis_end {
        if !iter.has_tag(tag) {
            if !iter.forward_to_tag_toggle(Some(tag)) || iter.offset() > vis_end {
                break;
            }
            if !iter.has_tag(tag) {
                continue;
            }
        }
        let span_start = iter;
        let mut span_end = span_start;
        if !span_end.forward_to_tag_toggle(Some(tag)) {
            span_end = buf.end_iter();
        }
        let mut last_line_iter = span_end;
        if last_line_iter.offset() > span_start.offset() && last_line_iter.starts_line() {
            last_line_iter.backward_char();
        }
        let (by0, _) = tv.line_yrange(&span_start);
        let (by1, bh1) = tv.line_yrange(&last_line_iter);
        let (_, wy0) = tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, by0);
        let (_, wy1) = tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, by1 + bh1);
        let card_top = f64::from(wy0) + 2.0;
        let card_bot = (f64::from(wy1) + 4.0).min(view_h - 0.5);
        callout::draw_callout_card(
            cr,
            x0,
            card_top,
            card_w,
            (card_bot - card_top).max(12.0),
            CalloutKind::Note,
            theme,
        );
        iter = span_end;
    }
}

fn draw_reading_inline_code_pills(
    cr: &cairo::Context,
    tv: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    code_tag: &gtk4::TextTag,
    theme: ThemeContext,
    vis_start: i32,
    vis_end: i32,
) {
    let min_x = f64::from(tv.left_margin().max(0));
    let max_x = f64::from((tv.width() - tv.right_margin().max(0)).max(tv.left_margin() + 16));
    let mut iter = tag_start_iter_for_window(buf, code_tag, vis_start);
    while !iter.is_end() && iter.offset() <= vis_end {
        if !iter.has_tag(code_tag) {
            if !iter.forward_to_tag_toggle(Some(code_tag)) || iter.offset() > vis_end {
                break;
            }
            if !iter.has_tag(code_tag) {
                continue;
            }
        }
        let span_start = iter;
        let mut span_end = span_start;
        if !span_end.forward_to_tag_toggle(Some(code_tag)) {
            span_end = buf.end_iter();
        }
        let end_off = span_end.offset().min(vis_end.saturating_add(1));
        let mut seg_s = span_start;
        while seg_s.offset() < end_off {
            if seg_s.char() == '\n' {
                if !seg_s.forward_char() {
                    break;
                }
                continue;
            }
            let r_start = tv.iter_location(&seg_s);
            let line_y = r_start.y();
            let mut seg_last = seg_s;
            let mut probe = seg_s;
            while probe.forward_char() && probe.offset() < end_off {
                if probe.char() == '\n' {
                    break;
                }
                let rp = tv.iter_location(&probe);
                if rp.y() != line_y {
                    break;
                }
                seg_last = probe;
            }
            let r_end = tv.iter_location(&seg_last);
            let (wx0, wy0) =
                tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, r_start.x(), r_start.y());
            let (wx1, _) = tv.buffer_to_window_coords(
                gtk4::TextWindowType::Widget,
                r_end.x() + r_end.width(),
                r_end.y(),
            );
            draw_inline_code_pill(
                cr,
                InlineCodePillBounds {
                    x0: f64::from(wx0),
                    x1: f64::from(wx1),
                    rect_y: f64::from(wy0),
                    rect_h: f64::from(r_start.height().max(r_end.height())),
                    min_x,
                    max_x,
                },
                theme,
            );
            if probe.offset() <= seg_s.offset() {
                break;
            }
            seg_s = probe;
        }
        iter = span_end;
    }
}

fn draw_reading_h1_rules(
    cr: &cairo::Context,
    tv: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    tag: &gtk4::TextTag,
    rgba: (f64, f64, f64, f64),
    vis_start: i32,
    vis_end: i32,
) {
    let x0 = f64::from(tv.left_margin().max(0));
    let x1 = f64::from((tv.width() - tv.right_margin().max(0)).max(tv.left_margin() + 8));
    if x1 <= x0 + 8.0 {
        return;
    }
    let mut iter = tag_start_iter_for_window(buf, tag, vis_start);
    cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
    cr.set_line_width(1.0);
    while !iter.is_end() && iter.offset() <= vis_end {
        if !iter.has_tag(tag) {
            if !iter.forward_to_tag_toggle(Some(tag)) || iter.offset() > vis_end {
                break;
            }
            if !iter.has_tag(tag) {
                continue;
            }
        }
        let span_start = iter;
        let mut span_end = span_start;
        if !span_end.forward_to_tag_toggle(Some(tag)) {
            span_end = buf.end_iter();
        }
        let mut last_line_iter = span_end;
        if last_line_iter.offset() > span_start.offset() && last_line_iter.starts_line() {
            last_line_iter.backward_char();
        }
        let (by1, bh1) = tv.line_yrange(&last_line_iter);
        let (_, wy1) = tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, by1 + bh1);
        let rule_y = h1_rule_y(f64::from(wy1)).min(f64::from(tv.height().max(2)) - 0.5);
        cr.move_to(x0, rule_y);
        cr.line_to(x1, rule_y);
        let _ = cr.stroke();
        iter = span_end;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_tag_left_bars(
    cr: &cairo::Context,
    tv: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    tag: &gtk4::TextTag,
    x: f64,
    width: f64,
    rgba: &gtk4::gdk::RGBA,
    vis_start: i32,
    vis_end: i32,
) {
    let mut iter = tag_start_iter_for_window(buf, tag, vis_start);
    list_markers::set_source_rgba(cr, rgba);
    while !iter.is_end() && iter.offset() <= vis_end {
        if !iter.has_tag(tag) {
            if !iter.forward_to_tag_toggle(Some(tag)) || iter.offset() > vis_end {
                break;
            }
            if !iter.has_tag(tag) {
                continue;
            }
        }
        let span_start = iter;
        let mut span_end = span_start;
        if !span_end.forward_to_tag_toggle(Some(tag)) {
            span_end = buf.end_iter();
        }
        let mut last_line_iter = span_end;
        if last_line_iter.offset() > span_start.offset() && last_line_iter.starts_line() {
            last_line_iter.backward_char();
        }
        let (by0, _) = tv.line_yrange(&span_start);
        let (by1, bh1) = tv.line_yrange(&last_line_iter);
        let (_, wy0) = tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, by0);
        let (_, wy1) = tv.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, by1 + bh1);
        let pad = list_markers::BLOCK_LEFT_BAR_VERTICAL_PAD_PX;
        let y = f64::from(wy0) + pad;
        let h = (f64::from(wy1 - wy0) - pad * 2.0).max(4.0);
        let r = list_markers::BLOCK_LEFT_BAR_RADIUS_PX.min(width * 0.5);
        list_markers::draw_rounded_rect(cr, x, y, width, h, r);
        let _ = cr.fill();
        iter = span_end;
    }
}

#[cfg(test)]
#[path = "surface_tests.rs"]
mod tests;
