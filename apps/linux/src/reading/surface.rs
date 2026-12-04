// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 分段块级 Reading View 表面组装：合并连续文本段（随 `HortusReadingViewport` 统一居中列宽）+ 原生块级控件，
//! 支持原地宽度重排（零销毁重建）、精准跨段滚动锚点与双链坐标命中。

use crate::platform::list_markers::{ListMarkerColors, draw_task_checkbox, draw_unordered_bullet};
use crate::platform::source_styles::MASK_CALLOUT_BLOCK;
use crate::platform::style::{
    MaskTagSet, ThemeContext, apply_mask_tags_cached, create_reading_tag_table_for_font,
};
use crate::platform::typography::{
    BLOCK_CARD_SPACING_PX, ListMarkerKind, MonotonicListStack, PAGE_BOTTOM_MARGIN_PX,
    PAGE_TOP_MARGIN_PX, measure_prefix_width_px_with_spacing, reading_bullet_letter_spacing_pango,
    reading_list_layout_metrics, reading_task_letter_spacing_pango, sync_first_line_no_top_pad,
    unified_list_above_px, unified_prose_above_px, unordered_bullet_for_depth,
};
#[cfg(feature = "automation")]
use crate::reading::assemble::compute_stats;
use crate::reading::assemble::{
    AssembledSegment, LinkAction, LinkSpan, TextSegmentData, assemble_reading_segments,
    convert_embed_to_model, make_diagram_callbacks,
};
#[cfg(feature = "automation")]
use crate::reading::prepare::NoteReadingStats;
use crate::reading::prepare::PreparedReadingNote;
use crate::render::code_block::CodeBlockCard;
use crate::render::diagram::RenderedDiagram;
use crate::render::diagram_card::{DiagramCard, build_diagram_card};
use crate::render::embed::{
    EmbedBodyBuilder, EmbedBodyResult, EmbedCallbacks, EmbedCard, EmbedRequest, PreparedEmbed,
};
use crate::render::math::{MathRenderService, PreparedMathBlock};
use crate::render::math_widgets::DisplayMathBlock;
use crate::render::media::{ImageBlock, PreparedMedia, TableBlock};
use gtk4::gio;
#[cfg(any(test, feature = "automation"))]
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
    pub handle: Arc<VaultHandle>,
    pub diagram_engine: Arc<DiagramEngine>,
    pub math_service: Arc<MathRenderService>,
    pub font_size: f64,
    pub content_width: f64,
    pub ancestors: Vec<String>,
    pub depth: u32,
    pub parent_window: Option<gtk4::Window>,
    pub scrolled: Option<gtk4::ScrolledWindow>,
    pub callbacks: EmbedCallbacks,
    pub on_open_source: Rc<dyn Fn(u64, u64)>,
    /// 阅读视图内点击 `#标签` 时切到标签面板并筛选。
    pub on_open_tag: Rc<dyn Fn(String)>,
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
            Self::Hr { separator, .. } => separator.upcast_ref(),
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
}

static NEXT_SURFACE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn alloc_surface_id() -> u64 {
    NEXT_SURFACE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone)]
pub struct ReadingSurfaceHandle {
    pub root: gtk4::Widget,
    pub content_box: gtk4::Box,
    pub scrolled: gtk4::ScrolledWindow,
    pub segments: Vec<ReadingSegment>,
    surface_id: u64,
    scroll_token: Rc<std::cell::Cell<u64>>,
    programmatic_scroll: Rc<std::cell::Cell<bool>>,
    #[cfg(feature = "automation")]
    pub stats: NoteReadingStats,
}

#[derive(Clone)]
pub struct LinkDispatcher {
    spans: Rc<Vec<LinkSpan>>,
    callbacks: EmbedCallbacks,
    handle: Arc<VaultHandle>,
    src_note: Rc<RefCell<String>>,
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
                if let Some(p) = resolved_path {
                    (self.callbacks.on_open_note)(p.clone(), heading.clone());
                } else {
                    let src = self.src_note.borrow().clone();
                    let res = self.handle.resolve_link(src, target.clone());
                    if let Some(p) = res.resolved_path {
                        (self.callbacks.on_open_note)(p, heading.clone());
                    } else {
                        (self.callbacks.on_open_note)(target.clone(), heading.clone());
                    }
                }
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
    pub fn text_views(&self) -> Vec<(gtk4::TextView, gtk4::TextBuffer)> {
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

    pub fn apply_code_theme(&self, ctx: crate::platform::style::ThemeContext) {
        for seg in &self.segments {
            match seg {
                ReadingSegment::CodeBlock { card, .. } => card.apply_theme(ctx),
                ReadingSegment::Text(t) => {
                    t.view.queue_draw();
                    if let Some(parent) = t.view.parent() {
                        parent.queue_draw();
                    }
                }
                ReadingSegment::Hr { separator, .. } => {
                    if ctx.high_contrast {
                        separator.add_css_class("hortus-reading-hr-hc");
                    } else {
                        separator.remove_css_class("hortus-reading-hr-hc");
                    }
                }
                ReadingSegment::Embed { embed, .. } => embed.apply_theme(ctx),
                _ => {}
            }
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
        for seg in &self.segments {
            match seg {
                ReadingSegment::Text(t) => {
                    if let Some(ref layout) = t.list_layout
                        && (rounded_w - layout.last_avail_w.get()).abs() >= 4
                    {
                        apply_reading_list_layout(&t.view, &t.buffer, layout, avail_w);
                    }
                }
                ReadingSegment::Diagram { card, .. } => card.relayout_to_width(avail_w),
                ReadingSegment::Embed { embed, .. } => embed.relayout_to_width(avail_w),
                _ => {}
            }
        }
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
            let text = t
                .buffer
                .text(&t.buffer.start_iter(), &t.buffer.end_iter(), false)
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
        let Some(doc_y) = self.source_utf16_doc_y(anchor.source_utf16) else {
            return;
        };
        let max_y = (adj.upper() - adj.page_size()).max(0.0);
        self.programmatic_scroll.set(true);
        adj.set_value((doc_y - anchor.viewport_offset_y).clamp(0.0, max_y));
        self.programmatic_scroll.set(false);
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
        self.programmatic_scroll.set(true);
        adj.set_value((max_y * fraction.clamp(0.0, 1.0)).max(0.0));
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
        let env = ReadingEnv {
            note_path: note_rel.clone(),
            shared_note_path: Rc::new(RefCell::new(note_rel)),
            vault_root: req.vault_root.clone(),
            core: Arc::clone(&req.core),
            handle: Arc::clone(&req.handle),
            diagram_engine: Arc::clone(&req.diagram_engine),
            math_service: Arc::clone(&req.math_service),
            font_size: req.font_size,
            content_width: EmbedRequest::content_width(req.width),
            ancestors: next_ancestors,
            depth: req.depth + 1,
            parent_window: None,
            scrolled: None,
            callbacks: callbacks.clone(),
            on_open_source: Rc::new(|_, _| {}),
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
            surface_id: alloc_surface_id(),
            scroll_token: Rc::new(std::cell::Cell::new(0)),
            programmatic_scroll: Rc::new(std::cell::Cell::new(false)),
            #[cfg(feature = "automation")]
            stats,
        };
    }

    let embed_builder = make_embed_body_builder();
    let assembled = assemble_reading_segments(
        &prepared.model,
        &prepared.source_text,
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

    let segments = mount_assembled_segments(&content_box, assembled, env, false);

    ReadingSurfaceHandle {
        root: content_box.clone().upcast(),
        content_box,
        scrolled,
        segments,
        surface_id: alloc_surface_id(),
        scroll_token: Rc::new(std::cell::Cell::new(0)),
        programmatic_scroll: Rc::new(std::cell::Cell::new(false)),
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

    let segments = mount_assembled_segments(&body_box, assembled, env, true);
    let mut nested_diagrams = Vec::new();
    let mut code_cards = Vec::new();
    let mut text_views = Vec::new();
    let mut hr_separators = Vec::new();
    let mut nested_embeds = Vec::new();
    for seg in segments {
        match seg {
            ReadingSegment::Diagram { card, .. } => nested_diagrams.push(card),
            ReadingSegment::CodeBlock { card, .. } => code_cards.push(card),
            ReadingSegment::Text(t) => text_views.push((t.view, t.buffer)),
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
        hr_separators,
        nested_embeds,
    }
}

fn mount_assembled_segments(
    container: &gtk4::Box,
    assembled: Vec<AssembledSegment>,
    env: &ReadingEnv,
    embedded: bool,
) -> Vec<ReadingSegment> {
    let mut segments = Vec::with_capacity(assembled.len());
    for (seg_idx, item) in assembled.into_iter().enumerate() {
        match item {
            AssembledSegment::Text(data) => {
                let (widget_to_append, seg) =
                    install_text_segment(data, env, embedded, seg_idx == 0);
                container.append(&widget_to_append);
                segments.push(ReadingSegment::Text(seg));
            }
            AssembledSegment::Diagram {
                card,
                source_start,
                source_end,
            } => {
                container.append(card.widget());
                segments.push(ReadingSegment::Diagram {
                    card,
                    source_start,
                    source_end,
                });
            }
            AssembledSegment::Table {
                table,
                source_start,
                source_end,
            } => {
                container.append(table.widget());
                segments.push(ReadingSegment::Table {
                    table,
                    source_start,
                    source_end,
                });
            }
            AssembledSegment::Image {
                image,
                source_start,
                source_end,
            } => {
                container.append(image.widget());
                segments.push(ReadingSegment::Image {
                    image,
                    source_start,
                    source_end,
                });
            }
            AssembledSegment::DisplayMath {
                math,
                source_start,
                source_end,
            } => {
                container.append(math.widget());
                segments.push(ReadingSegment::DisplayMath {
                    math,
                    source_start,
                    source_end,
                });
            }
            AssembledSegment::Embed {
                embed,
                source_start,
                source_end,
            } => {
                container.append(embed.widget());
                segments.push(ReadingSegment::Embed {
                    embed,
                    source_start,
                    source_end,
                });
            }
            AssembledSegment::CodeBlock {
                card,
                source_start,
                source_end,
            } => {
                container.append(card.widget());
                segments.push(ReadingSegment::CodeBlock {
                    card,
                    source_start,
                    source_end,
                });
            }
            AssembledSegment::Hr {
                source_start,
                source_end,
            } => {
                let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
                sep.add_css_class("hortus-reading-hr");
                if ThemeContext::current().high_contrast {
                    sep.add_css_class("hortus-reading-hr-hc");
                }
                sep.set_hexpand(true);
                container.append(&sep);
                segments.push(ReadingSegment::Hr {
                    separator: sep,
                    source_start,
                    source_end,
                });
            }
        }
    }
    segments
}

/// 识别阅读态列表行、直接剥离嵌套列表前导缩进字符区间（取代 `invisible(true)` 以根治 GTK4 4.22 `GNOME/gtk#8346`），
/// 并以单一 O(N) 前缀表同步重映射 `runs`、`inline_anchors`、`link_spans`、`source_anchors` 与 `marker_char_offset`。
fn strip_reading_list_indents<A>(
    text: &mut String,
    runs: &mut Vec<(i32, i32, u32)>,
    inline_anchors: &mut Vec<A>,
    mut anchor_pos: impl FnMut(&mut A) -> &mut usize,
    link_spans: &mut Vec<LinkSpan>,
    source_anchors: &mut [(u64, i32)],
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
    let bullet_spacing = reading_bullet_letter_spacing_pango(layout.font_size, layout.embedded);
    let task_spacing = reading_task_letter_spacing_pango(layout.font_size, layout.embedded);
    let mut width_cache: HashMap<(String, u8), i32> = HashMap::new();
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

        let style_key: u8 = if !meta.is_reading_symbol {
            0
        } else {
            match meta.kind {
                ListMarkerKind::Unordered => 1,
                ListMarkerKind::Task { .. } => 2,
                ListMarkerKind::Ordered => 0,
            }
        };
        let marker_w = *width_cache
            .entry((meta.marker_text.clone(), style_key))
            .or_insert_with(|| {
                let first_len = meta.marker_text.chars().next().map_or(0, char::len_utf8);
                let semibold =
                    matches!(meta.kind, ListMarkerKind::Task { .. }).then_some((0, first_len));
                let spacing = match style_key {
                    1 if first_len > 0 && bullet_spacing != 0 => {
                        Some((0, first_len, bullet_spacing))
                    }
                    2 if first_len > 0 && task_spacing != 0 => Some((0, first_len, task_spacing)),
                    _ => None,
                };
                measure_prefix_width_px_with_spacing(
                    text_view,
                    &meta.marker_text,
                    semibold,
                    spacing,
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
) -> (gtk4::Widget, TextSegment) {
    let tag_table = create_reading_tag_table_for_font(env.font_size, embedded);
    let tag_set = MaskTagSet::new(&tag_table);
    let list_lines = strip_reading_list_indents(
        &mut data.text,
        &mut data.runs,
        &mut data.inline_anchors,
        |anchor| &mut anchor.local_char_pos,
        &mut data.link_spans,
        &mut data.source_anchors,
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

    // 对阅读态无序符号（•/◦/▪）与任务符号（☐/☑）施加透明占位标签，由覆盖层调用共享 Cairo 矢量绘制函数原位绘制
    let reading_bullet_masked = tag_table.lookup("reading_bullet_masked");
    let reading_task_masked = tag_table.lookup("reading_task_masked");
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
            ListMarkerKind::Task { .. } => {
                if let Some(ref tag) = reading_task_masked {
                    buffer.apply_tag(tag, &buffer.iter_at_offset(s), &buffer.iter_at_offset(e));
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

    let text_view = gtk4::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .left_margin(if embedded { 4 } else { 0 })
        .right_margin(if embedded { 4 } else { 0 })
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
        let motion = gtk4::EventControllerMotion::new();
        {
            let tv_weak = text_view.downgrade();
            let spans_m = spans.clone();
            motion.connect_motion(move |_, x, y| {
                let Some(tv_m) = tv_weak.upgrade() else {
                    return;
                };
                let (bx, by) =
                    tv_m.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
                let over_link = tv_m.iter_at_location(bx, by).is_some_and(|it| {
                    let off = it.offset();
                    spans_m
                        .iter()
                        .any(|s| off >= s.char_start && off < s.char_end)
                });
                tv_m.set_cursor_from_name(if over_link { Some("pointer") } else { None });
            });
        }
        text_view.add_controller(motion);

        let dispatcher = Rc::new(LinkDispatcher {
            spans: spans.clone(),
            callbacks: env.callbacks.clone(),
            handle: Arc::clone(&env.handle),
            src_note: Rc::clone(&env.shared_note_path),
            open_tag: env.on_open_tag.clone(),
        });

        let click = gtk4::GestureClick::new();
        click.set_button(1);
        {
            let tv_weak = text_view.downgrade();
            let disp = Rc::clone(&dispatcher);
            click.connect_released(move |_, _, x, y| {
                if let Some(tv) = tv_weak.upgrade() {
                    disp.activate_at_point(&tv, x, y);
                }
            });
        }
        text_view.add_controller(click);
        link_dispatcher = Some(dispatcher);
    }

    let root_widget: gtk4::Widget = if has_accent_bars || has_h1 || has_vector_markers {
        wrap_reading_block_bars(&text_view, list_lines_rc)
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

fn wrap_reading_block_bars(
    text_view: &gtk4::TextView,
    list_lines: Rc<Vec<ReadingListLineMeta>>,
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
        let table = buf.tag_table();
        let theme = ThemeContext::current();
        let accent = theme.accent;
        let fg = tv.color();

        if let Some(tag) = table.lookup("quote_block") {
            let quote_alpha = if theme.high_contrast {
                0.52
            } else if theme.is_dark {
                0.30
            } else {
                0.24
            };
            draw_tag_left_bars(
                cr,
                &tv,
                &buf,
                &tag,
                2.0,
                3.0,
                (
                    f64::from(fg.red()),
                    f64::from(fg.green()),
                    f64::from(fg.blue()),
                    quote_alpha,
                ),
            );
        }
        if let Some(tag) = table.lookup("callout_block") {
            let callout_alpha = if theme.high_contrast { 0.96 } else { 0.84 };
            draw_tag_left_bars(
                cr,
                &tv,
                &buf,
                &tag,
                0.0,
                3.0,
                (
                    f64::from(accent.red()),
                    f64::from(accent.green()),
                    f64::from(accent.blue()),
                    callout_alpha,
                ),
            );
        }
        if let Some(tag) = table.lookup("h1") {
            let h1_alpha = if theme.high_contrast {
                0.34
            } else if theme.is_dark {
                0.16
            } else {
                0.14
            };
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
            );
        }
        if !list_lines.is_empty() {
            let colors = ListMarkerColors::from_theme(theme, &fg);
            let total_chars = buf.char_count();
            for meta in list_lines.iter() {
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

fn draw_reading_h1_rules(
    cr: &cairo::Context,
    tv: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    tag: &gtk4::TextTag,
    rgba: (f64, f64, f64, f64),
) {
    let x0 = f64::from(tv.left_margin().max(0));
    let x1 = f64::from((tv.width() - tv.right_margin().max(0)).max(tv.left_margin() + 8));
    if x1 <= x0 + 8.0 {
        return;
    }
    let mut iter = buf.start_iter();
    cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
    cr.set_line_width(1.0);
    while !iter.is_end() {
        if !iter.has_tag(tag) {
            if !iter.forward_to_tag_toggle(Some(tag)) {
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
        let rule_y = (f64::from(wy1) - 1.5).floor() + 0.5;
        cr.move_to(x0, rule_y);
        cr.line_to(x1, rule_y);
        let _ = cr.stroke();
        iter = span_end;
    }
}

fn draw_tag_left_bars(
    cr: &cairo::Context,
    tv: &gtk4::TextView,
    buf: &gtk4::TextBuffer,
    tag: &gtk4::TextTag,
    x: f64,
    width: f64,
    rgba: (f64, f64, f64, f64),
) {
    let mut iter = buf.start_iter();
    cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
    while !iter.is_end() {
        if !iter.has_tag(tag) {
            if !iter.forward_to_tag_toggle(Some(tag)) {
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
        let y = f64::from(wy0) + 2.0;
        let h = f64::from(wy1 - wy0 - 4).max(4.0);
        let r = (width * 0.5).min(h * 0.5);
        cr.new_sub_path();
        cr.arc(
            x + r,
            y + r,
            r,
            std::f64::consts::PI,
            1.5 * std::f64::consts::PI,
        );
        cr.arc(x + width - r, y + r, r, 1.5 * std::f64::consts::PI, 0.0);
        cr.arc(x + width - r, y + h - r, r, 0.0, 0.5 * std::f64::consts::PI);
        cr.arc(
            x + r,
            y + h - r,
            r,
            0.5 * std::f64::consts::PI,
            std::f64::consts::PI,
        );
        cr.close_path();
        let _ = cr.fill();
        iter = span_end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::FindBar;
    use crate::platform::style::{DEFAULT_ACCENT_RGBA, ThemeContext};
    use crate::reading::prepare::{PrepareReadingRequest, prepare_reading_note_bg};
    use gtk4::glib;

    #[test]
    fn reading_surface_code_block_cards_support_find_plain_text_and_zero_cycles() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "reading_surface_code_block_cards_support_find_plain_text_and_zero_cycles",
            || {
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                let note = concat!(
                    "# Code Reading\n\n",
                    "Prose mentions FINDME_TOKEN before code.\n\n",
                    "```python\n",
                    "def FINDME_TOKEN(limit: int) -> int:\n",
                    "    return limit + 1\n",
                    "```\n\n",
                    "```\n",
                    "echo plain_block\n",
                    "```\n\n",
                    "```mermaid\n",
                    "flowchart LR\n",
                    "  A --> B\n",
                    "```\n"
                );
                std::fs::write(vault.join("CodeSurface.md"), note).unwrap();

                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let handle = core
                    .open_vault(vault.to_string_lossy().into_owned())
                    .unwrap();
                let session = core
                    .open_document(
                        vault.to_string_lossy().into_owned(),
                        "CodeSurface.md".into(),
                    )
                    .unwrap();
                let diagram_engine = DiagramEngine::new().unwrap();
                let math_service = Arc::new(MathRenderService::new());

                let prepared = prepare_reading_note_bg(&PrepareReadingRequest {
                    note_path: "CodeSurface.md".into(),
                    vault_root: vault.to_string_lossy().into_owned(),
                    session,
                    core: Arc::clone(&core),
                    handle: Some(Arc::clone(&handle)),
                    diagram_engine: Arc::clone(&diagram_engine),
                    math_service: Arc::clone(&math_service),
                    content_width: 720.0,
                    font_size: 15.0,
                    dark: true,
                    main_thread: std::thread::current().id(),
                })
                .unwrap();

                let env = ReadingEnv {
                    note_path: "CodeSurface.md".into(),
                    shared_note_path: Rc::new(RefCell::new("CodeSurface.md".into())),
                    vault_root: vault.to_string_lossy().into_owned(),
                    core,
                    handle,
                    diagram_engine,
                    math_service,
                    font_size: 15.0,
                    content_width: 720.0,
                    ancestors: vec!["CodeSurface.md".into()],
                    depth: 0,
                    parent_window: None,
                    scrolled: None,
                    callbacks: EmbedCallbacks {
                        on_open_note: Rc::new(|_, _| {}),
                        on_open_external: Rc::new(|_| {}),
                        on_open_tag: Rc::new(|_| {}),
                        on_export_diagram: Rc::new(|_, _| {}),
                        on_open_focus: Rc::new(|_, _| {}),
                    },
                    on_open_source: Rc::new(|_, _| {}),
                    on_open_tag: Rc::new(|_| {}),
                };

                let surface = build_reading_surface(
                    &prepared,
                    &env,
                    Rc::new(|_, _, _| {}),
                    Rc::new(|_, _| {}),
                );

                let code_cards: Vec<&CodeBlockCard> = surface
                    .segments
                    .iter()
                    .filter_map(|seg| match seg {
                        ReadingSegment::CodeBlock { card, .. } => Some(card),
                        _ => None,
                    })
                    .collect();
                assert_eq!(code_cards.len(), 2);
                assert_eq!(code_cards[0].language(), Some("python"));
                assert_eq!(code_cards[1].language(), None);

                let text_views = surface.text_views();
                assert!(
                    text_views.len() >= 3,
                    "text_views() must include prose and both code block views, got {}",
                    text_views.len()
                );
                let plain = surface.plain_text();
                assert!(plain.contains("def FINDME_TOKEN(limit: int) -> int:"));
                assert!(plain.contains("echo plain_block"));

                // FindBar 跨正文与代码块双向高亮
                let find = FindBar::new();
                find.bind_reading(&surface);
                find.open(false);
                find.set_query("FINDME_TOKEN");
                let code_buf = code_cards[0].buffer();
                let find_match = code_buf.tag_table().lookup("find_match").unwrap();
                let find_cur = code_buf.tag_table().lookup("find_current").unwrap();
                let mut it = code_buf.start_iter();
                let mut found_highlight = false;
                while !it.is_end() {
                    if it.has_tag(&find_match) || it.has_tag(&find_cur) {
                        found_highlight = true;
                        break;
                    }
                    if !it.forward_to_tag_toggle(None::<&gtk4::TextTag>) {
                        break;
                    }
                }
                assert!(
                    found_highlight,
                    "FindBar must highlight matches inside reading-mode code block cards"
                );

                // 实时切换亮色/暗色主题
                surface.apply_code_theme(ThemeContext {
                    is_dark: false,
                    high_contrast: false,
                    accent: DEFAULT_ACCENT_RGBA,
                });
                surface.apply_code_theme(ThemeContext {
                    is_dark: true,
                    high_contrast: true,
                    accent: DEFAULT_ACCENT_RGBA,
                });

                let weak_card0 = code_cards[0].widget().downgrade();
                let weak_card1 = code_cards[1].widget().downgrade();
                find.teardown();
                drop(find);
                drop(surface);
                let ctx = glib::MainContext::default();
                while ctx.pending() {
                    ctx.iteration(false);
                }
                assert!(
                    weak_card0.upgrade().is_none(),
                    "CodeBlockCard[0] leaked after ReadingSurfaceHandle drop"
                );
                assert!(
                    weak_card1.upgrade().is_none(),
                    "CodeBlockCard[1] leaked after ReadingSurfaceHandle drop"
                );
            },
        );
    }

    #[test]
    fn reading_surface_multilevel_lists_hanging_indent_h1_overlay_and_narrow_clamp() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "reading_surface_multilevel_lists_hanging_indent_h1_overlay_and_narrow_clamp",
            || {
                crate::platform::style::install_css();
                crate::platform::style::update_editor_font_size_css(15.0);

                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                let note = concat!(
                    "# 首行标题与底线测试\n\n",
                    "这是一段普通正文段落，用于核验阅读态行距与正文段后留白层次。\n\n",
                    "- 一级无序列表超长折行验证内容：用来测试当这一条中文与英文混合长文本超过阅读列宽自动换行到第二行时，折行起点应当像素级对齐首行正文首字。\n",
                    "  - 二级无序列表空心圆环符号验证与缩进台阶测试文本。\n",
                    "    - 三级无序列表小方点符号验证与更深一级缩进台阶测试文本。\n",
                    "      - 四级循环回实心圆点验证。\n",
                    "12. 有序列表超长折行对齐测试内容：确保两位数字前缀在阅读态发生自动折行之后，第二行文字左侧与首行正文首字精确左对齐。\n",
                    "- [ ] 任务列表超长折行对齐测试内容：确保复选框符号在阅读态发生自动折行之后，第二行文字左侧与首行正文首字精确左对齐。\n",
                    "- [x] 已完成任务条目。\n\n",
                    "> 引用块正文内容。\n\n",
                    "> [!note] 提示标题\n",
                    "> 提示块正文内容。\n"
                );
                std::fs::write(vault.join("TypoRead.md"), note).unwrap();

                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let handle = core
                    .open_vault(vault.to_string_lossy().into_owned())
                    .unwrap();
                let session = core
                    .open_document(vault.to_string_lossy().into_owned(), "TypoRead.md".into())
                    .unwrap();
                let diagram_engine = DiagramEngine::new().unwrap();
                let math_service = Arc::new(MathRenderService::new());

                let prepared = prepare_reading_note_bg(&PrepareReadingRequest {
                    note_path: "TypoRead.md".into(),
                    vault_root: vault.to_string_lossy().into_owned(),
                    session,
                    core: Arc::clone(&core),
                    handle: Some(Arc::clone(&handle)),
                    diagram_engine: Arc::clone(&diagram_engine),
                    math_service: Arc::clone(&math_service),
                    content_width: 480.0,
                    font_size: 15.0,
                    dark: false,
                    main_thread: std::thread::current().id(),
                })
                .unwrap();

                let env = ReadingEnv {
                    note_path: "TypoRead.md".into(),
                    shared_note_path: Rc::new(RefCell::new("TypoRead.md".into())),
                    vault_root: vault.to_string_lossy().into_owned(),
                    core,
                    handle,
                    diagram_engine,
                    math_service,
                    font_size: 15.0,
                    content_width: 480.0,
                    ancestors: vec!["TypoRead.md".into()],
                    depth: 0,
                    parent_window: None,
                    scrolled: None,
                    callbacks: EmbedCallbacks {
                        on_open_note: Rc::new(|_, _| {}),
                        on_open_external: Rc::new(|_| {}),
                        on_open_tag: Rc::new(|_| {}),
                        on_export_diagram: Rc::new(|_, _| {}),
                        on_open_focus: Rc::new(|_, _| {}),
                    },
                    on_open_source: Rc::new(|_, _| {}),
                    on_open_tag: Rc::new(|_| {}),
                };

                let surface = build_reading_surface(
                    &prepared,
                    &env,
                    Rc::new(|_, _, _| {}),
                    Rc::new(|_, _| {}),
                );

                // 1. 验证原地替换层级循环符号 • / ◦ / ▪ 与透明占位标签
                let plain = surface.plain_text();
                assert!(
                    plain.contains("• 一级无序列表"),
                    "missing L0 bullet in {plain}"
                );
                assert!(
                    plain.contains("◦ 二级无序列表"),
                    "missing L1 hollow bullet in {plain}"
                );
                assert!(
                    plain.contains("▪ 三级无序列表"),
                    "missing L2 square bullet in {plain}"
                );
                assert!(
                    plain.contains("• 四级循环"),
                    "missing L3 wrapped bullet in {plain}"
                );
                assert!(
                    plain.contains("☐  任务列表"),
                    "missing unchecked task in {plain}"
                );
                assert!(
                    plain.contains("☑  已完成任务"),
                    "missing checked task in {plain}"
                );

                // 2. 验证首段 H1 / 列表触发 Overlay 包裹（绘制底线 + 竖条 + 共享矢量符号）与首行段前距归零
                let first_child = surface.content_box.first_child().unwrap();
                assert!(
                    first_child.is::<gtk4::Overlay>(),
                    "reading text segment with H1/lists must be wrapped in gtk4::Overlay"
                );
                let (tv, buf) = surface.text_views().into_iter().next().unwrap();
                let first_tag = buf.tag_table().lookup("first_line_no_top_pad").unwrap();
                assert!(buf.start_iter().has_tag(&first_tag));
                let bullet_masked = buf.tag_table().lookup("reading_bullet_masked").unwrap();
                let task_masked = buf.tag_table().lookup("reading_task_masked").unwrap();
                let callout_block_tag = buf.tag_table().lookup("callout_block").unwrap();
                let quote_block_tag = buf.tag_table().lookup("quote_block").unwrap();

                let raw_check = buf
                    .text(&buf.start_iter(), &buf.end_iter(), true)
                    .to_string();
                let off_of = |needle: &str| -> i32 {
                    let b = raw_check
                        .find(needle)
                        .unwrap_or_else(|| panic!("missing {needle} in {raw_check}"));
                    raw_check[..b].chars().count() as i32
                };
                assert!(buf.iter_at_offset(off_of("• 一级")).has_tag(&bullet_masked));
                assert!(buf.iter_at_offset(off_of("◦ 二级")).has_tag(&bullet_masked));
                assert!(buf.iter_at_offset(off_of("▪ 三级")).has_tag(&bullet_masked));
                assert!(buf.iter_at_offset(off_of("☐  任务")).has_tag(&task_masked));
                assert!(
                    buf.iter_at_offset(off_of("☑  已完成"))
                        .has_tag(&task_masked)
                );

                // Callout 整块（标题行 + 正文行）均挂有 callout_block 且无 quote_block；普通引用仅挂 quote_block
                let quote_it = buf.iter_at_offset(off_of("引用块正文"));
                assert!(quote_it.has_tag(&quote_block_tag));
                assert!(!quote_it.has_tag(&callout_block_tag));
                let callout_title_it = buf.iter_at_offset(off_of("提示标题"));
                let callout_body_it = buf.iter_at_offset(off_of("提示块正文"));
                assert!(
                    callout_title_it.has_tag(&callout_block_tag)
                        && !callout_title_it.has_tag(&quote_block_tag),
                    "reading callout title must carry callout_block without quote_block"
                );
                assert!(
                    callout_body_it.has_tag(&callout_block_tag)
                        && !callout_body_it.has_tag(&quote_block_tag),
                    "reading callout body must carry callout_block without quote_block"
                );

                // 3. 真实 GTK4 布局测量：块级台阶缩进 + 折行第 2 行像素级悬挂对齐（误差 <= 2px）
                let win = gtk4::Window::builder()
                    .default_width(480)
                    .default_height(720)
                    .child(&surface.root)
                    .build();
                win.present();
                let ctx = glib::MainContext::default();
                for _ in 0..40 {
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                    if tv.is_mapped() && tv.width() >= 400 {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(12));
                }

                let full = buf
                    .text(&buf.start_iter(), &buf.end_iter(), true)
                    .to_string();
                let char_of = |needle: &str| -> i32 {
                    let b = full
                        .find(needle)
                        .unwrap_or_else(|| panic!("missing {needle}"));
                    full[..b].chars().count() as i32
                };

                let x_l0 = tv
                    .iter_location(&buf.iter_at_offset(char_of("一级无序")))
                    .x();
                let x_l1 = tv
                    .iter_location(&buf.iter_at_offset(char_of("二级无序")))
                    .x();
                let x_l2 = tv
                    .iter_location(&buf.iter_at_offset(char_of("三级无序")))
                    .x();
                assert!(
                    x_l0 < x_l1 && x_l1 < x_l2,
                    "expected stepped list indentation x0({x_l0}) < x1({x_l1}) < x2({x_l2})"
                );

                for needle in ["一级无序", "有序列表", "任务列表"] {
                    let content_off = char_of(needle);
                    let content_it = buf.iter_at_offset(content_off);
                    let content_rect = tv.iter_location(&content_it);
                    let mut scan = content_it;
                    let mut wrapped_x = None;
                    while !scan.ends_line() && scan.forward_char() {
                        let r = tv.iter_location(&scan);
                        if r.y() > content_rect.y() + 4 {
                            wrapped_x = Some(r.x());
                            break;
                        }
                    }
                    let line2_x = wrapped_x.unwrap_or_else(|| {
                        panic!("expected '{needle}' list line to wrap onto line 2")
                    });
                    assert!(
                        (line2_x - content_rect.x()).abs() <= 2,
                        "reading hanging indent mismatch for '{needle}': line1_x={}, line2_x={line2_x}",
                        content_rect.x()
                    );
                }

                // 4. 窄窗 45% 保护：缩窄至 260px 后深层列表 left_margin <= round(260 * 0.45)
                surface.relayout_to_width(260.0);
                let l3_it = buf.iter_at_offset(char_of("四级循环"));
                let mut l3_line_start = l3_it;
                l3_line_start.set_line_offset(0);
                let max_narrow = (260.0f64 * 0.45).round() as i32;
                let applied_left = l3_line_start
                    .tags()
                    .into_iter()
                    .find(|t| t.name().is_some_and(|n| n.starts_with("reading_list_")))
                    .map(|t| t.left_margin())
                    .expect("expected reading_list_* tag on L3 item");
                assert!(
                    applied_left <= max_narrow,
                    "narrow window guard failed: left_margin={applied_left} > {max_narrow}"
                );

                let weak_root = surface.root.downgrade();
                let weak_tv = tv.downgrade();
                win.set_child(None::<&gtk4::Widget>);
                win.close();
                drop(tv);
                drop(buf);
                drop(first_child);
                drop(surface);
                drop(win);
                for _ in 0..10 {
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                }
                assert!(
                    weak_root.upgrade().is_none() && weak_tv.upgrade().is_none(),
                    "reading surface with vector list marker overlay must drop with zero reference cycles (root_alive={}, tv_alive={})",
                    weak_root.upgrade().is_some(),
                    weak_tv.upgrade().is_some()
                );
            },
        );
    }

    #[test]
    fn strip_reading_list_indents_remaps_all_offsets_precisely() {
        let mut text = concat!(
            "标题中文😀\n",
            "\n",
            "• 一级中文项\n",
            "  • 二级嵌套中文含 \u{fffc} 与双链目标 和 #标签 以及 \u{fffc} 结尾\n",
            "    • 三级中文项含外链文字\n",
            "\t\t• 四级制表符缩进项\n",
            "  ☐  嵌套任务含 \u{fffc} 公式\n",
            ">   • 保留引用前缀后缩进项\n",
            "  • 代码块内受保护不剥离\n",
        )
        .to_string();

        let char_pos_of = |s: &str, needle: &str| -> usize {
            let b = s.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
            s[..b].chars().count()
        };
        let char_range_of = |s: &str, needle: &str| -> (i32, i32) {
            let start = char_pos_of(s, needle);
            let len = needle.chars().count();
            (start as i32, (start + len) as i32)
        };

        let l2_indent_start = char_pos_of(&text, "  • 二级");
        let l3_indent_start = char_pos_of(&text, "    • 三级");
        let protected_range = char_range_of(&text, "  • 代码块内受保护不剥离");
        let quote_line_range = char_range_of(&text, ">   • 保留引用前缀后缩进项");
        let wiki_range = char_range_of(&text, "双链目标");
        let tag_range = char_range_of(&text, "#标签");
        let ext_range = char_range_of(&text, "外链文字");

        // 覆盖：完全在缩进内（应丢弃）、起点在缩进内（左裁剪）、终点在缩进内（右裁剪）、跨多行嵌套缩进、受保护代码行
        let mut runs: Vec<(i32, i32, u32)> = vec![
            (l2_indent_start as i32, (l2_indent_start + 2) as i32, 1),
            (
                (l2_indent_start + 1) as i32,
                (l2_indent_start + 8) as i32,
                2,
            ),
            (0, (l3_indent_start + 2) as i32, 4),
            (quote_line_range.0, quote_line_range.1, 64),
            (protected_range.0, protected_range.1, 32),
        ];

        // 收集原始文本中全部 3 个行内公式占位符 '\u{fffc}' 的字符偏移
        let mut inline_positions: Vec<usize> = text
            .chars()
            .enumerate()
            .filter_map(|(i, c)| (c == '\u{fffc}').then_some(i))
            .collect();
        assert_eq!(inline_positions.len(), 3);

        let mut link_spans = vec![
            LinkSpan {
                char_start: wiki_range.0,
                char_end: wiki_range.1,
                action: LinkAction::Wiki {
                    target: "TargetNote".into(),
                    heading: None,
                    resolved_path: Some("TargetNote.md".into()),
                },
            },
            LinkSpan {
                char_start: tag_range.0,
                char_end: tag_range.1,
                action: LinkAction::Tag("标签".into()),
            },
            LinkSpan {
                char_start: ext_range.0,
                char_end: ext_range.1,
                action: LinkAction::ExternalUrl("https://example.invalid".into()),
            },
        ];

        let total_old_chars = text.chars().count() as i32;
        let mut source_anchors = vec![
            (0u64, 0i32),
            (10, l2_indent_start as i32),
            (25, (l2_indent_start + 1) as i32),
            (40, l3_indent_start as i32),
            (70, protected_range.0),
            (100, total_old_chars),
        ];

        let list_lines = strip_reading_list_indents(
            &mut text,
            &mut runs,
            &mut inline_positions,
            |p| p,
            &mut link_spans,
            &mut source_anchors,
        );

        let expected = concat!(
            "标题中文😀\n",
            "\n",
            "• 一级中文项\n",
            "◦ 二级嵌套中文含 \u{fffc} 与双链目标 和 #标签 以及 \u{fffc} 结尾\n",
            "▪ 三级中文项含外链文字\n",
            "• 四级制表符缩进项\n",
            "☐  嵌套任务含 \u{fffc} 公式\n",
            "> • 保留引用前缀后缩进项\n",
            "  • 代码块内受保护不剥离\n",
        );
        assert_eq!(text, expected);

        let chars: Vec<char> = text.chars().collect();
        let slice_chars =
            |s: i32, e: i32| -> String { chars[s as usize..e as usize].iter().collect() };

        // 1. runs：完全被剥离的 mask=1 已丢弃；跨缩进边界裁剪与跨行缩短全部精确
        assert!(runs.iter().all(|(_, _, m)| *m != 1));
        let run2 = runs.iter().find(|(_, _, m)| *m == 2).unwrap();
        assert_eq!(slice_chars(run2.0, run2.1), "◦ 二级嵌套");
        let run4 = runs.iter().find(|(_, _, m)| *m == 4).unwrap();
        assert_eq!(
            slice_chars(run4.0, run4.1),
            "标题中文😀\n\n• 一级中文项\n◦ 二级嵌套中文含 \u{fffc} 与双链目标 和 #标签 以及 \u{fffc} 结尾\n"
        );
        let run_quote = runs.iter().find(|(_, _, m)| *m == 64).unwrap();
        assert_eq!(
            slice_chars(run_quote.0, run_quote.1),
            "> • 保留引用前缀后缩进项"
        );
        let run_prot = runs.iter().find(|(_, _, m)| *m == 32).unwrap();
        assert_eq!(
            slice_chars(run_prot.0, run_prot.1),
            "  • 代码块内受保护不剥离"
        );

        // 2. inline_anchors：3 处公式占位符均精确指向 '\u{fffc}'
        assert_eq!(inline_positions.len(), 3);
        for &pos in &inline_positions {
            assert_eq!(chars[pos], '\u{fffc}', "inline anchor offset {pos} drifted");
        }
        assert_eq!(
            inline_positions,
            text.chars()
                .enumerate()
                .filter_map(|(i, c)| (c == '\u{fffc}').then_some(i))
                .collect::<Vec<_>>()
        );

        // 3. link_spans：精确覆盖目标文字且不含任何前导空白
        assert_eq!(link_spans.len(), 3);
        assert_eq!(
            slice_chars(link_spans[0].char_start, link_spans[0].char_end),
            "双链目标"
        );
        assert_eq!(
            slice_chars(link_spans[1].char_start, link_spans[1].char_end),
            "#标签"
        );
        assert_eq!(
            slice_chars(link_spans[2].char_start, link_spans[2].char_end),
            "外链文字"
        );

        // 4. source_anchors：严格单调不减且末锚点落于新 EOF
        let new_total = chars.len() as i32;
        assert_eq!(source_anchors.last().unwrap().1, new_total);
        for w in source_anchors.windows(2) {
            assert!(w[0].0 <= w[1].0 && w[0].1 <= w[1].1);
        }
        assert_eq!(chars[source_anchors[1].1 as usize], '◦');
        assert_eq!(chars[source_anchors[2].1 as usize], '◦');
        assert_eq!(chars[source_anchors[3].1 as usize], '▪');

        // 5. list_lines：6 条非受保护列表行 marker_char_offset 精确落位各自符号，受保护代码行未入列
        assert_eq!(list_lines.len(), 6);
        let expected_markers = ['•', '◦', '▪', '•', '☐', '•'];
        for (meta, expected_sym) in list_lines.iter().zip(expected_markers) {
            assert_eq!(
                chars[meta.marker_char_offset as usize], expected_sym,
                "marker_char_offset {} mismatch on line {}",
                meta.marker_char_offset, meta.line_idx
            );
        }
    }

    #[test]
    fn reading_surface_nested_lists_zero_invisible_and_hit_test_safety() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "reading_surface_nested_lists_zero_invisible_and_hit_test_safety",
            || {
                crate::platform::style::install_css();
                crate::platform::style::update_editor_font_size_css(15.0);

                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("TargetNote.md"), "# Target\n\n目标笔记正文。\n")
                    .unwrap();
                std::fs::write(
                    vault.join("EmbedNote.md"),
                    concat!(
                        "- 嵌入一级列表\n",
                        "  - 嵌入二级多字节中文列表含 [[TargetNote|嵌入双链]] 与公式 $a^2 + b^2 = c^2$\n",
                        "    - 嵌入三级短\n",
                    ),
                )
                .unwrap();

                let note = concat!(
                    "# 阅读态嵌套列表安全与重映射回归\n\n",
                    "- 一级无序列表超长折行验证内容：用于确认多字节中文与英文混合长文本超过阅读列宽自动换行到第二行时悬挂对齐仍然精确。\n",
                    "  - 二级嵌套列表含多字节中文、[[TargetNote|中文双链]]、[外部链接](https://example.invalid/doc)、#知识标签 与行内公式 $E = mc^2$ 用于测试底距命中与偏移重映射\n",
                    "    - 三级短\n",
                    "      - 四级循环实心点含多字节中文与公式 $\\frac{\\alpha + \\beta}{\\gamma}$ 与 [[TargetNote]]\n",
                    "  - [ ] 嵌套未完成任务列表含中文与外链 [示例链接](https://example.invalid/task) 及公式 $x_1 + x_2$\n",
                    "  - [x] 嵌套已完成短\n",
                    "1. 一级有序列表\n",
                    "   1. 二级有序嵌套含多字节中文与 [[TargetNote|有序双链]] 与公式 $\\sum_{i=1}^n i$\n",
                    "      1. 三级短\n\n",
                    "> 引用内列表：\n",
                    "> - 引用一级列表\n",
                    ">   - 引用二级长多字节中文列表含 [[TargetNote|引用双链]] 与公式 $\\pi r^2$\n",
                    ">     - 引用三级短\n\n",
                    "> [!note] 提示块内列表\n",
                    "> - 提示一级列表\n",
                    ">   - 提示二级长多字节中文列表含 [提示链接](https://example.invalid/callout) 与 #提示标签\n",
                    ">     - 提示三级短\n\n",
                    "![[EmbedNote]]\n",
                );
                std::fs::write(vault.join("NestedRead.md"), note).unwrap();

                let core = WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let handle = core
                    .open_vault(vault.to_string_lossy().into_owned())
                    .unwrap();
                handle.update_search_index(
                    vec![
                        "TargetNote.md".into(),
                        "EmbedNote.md".into(),
                        "NestedRead.md".into(),
                    ],
                    vec![],
                );
                let session = core
                    .open_document(vault.to_string_lossy().into_owned(), "NestedRead.md".into())
                    .unwrap();
                let diagram_engine = DiagramEngine::new().unwrap();
                let math_service = Arc::new(MathRenderService::new());

                let req = PrepareReadingRequest {
                    note_path: "NestedRead.md".into(),
                    vault_root: vault.to_string_lossy().into_owned(),
                    session,
                    core: Arc::clone(&core),
                    handle: Some(Arc::clone(&handle)),
                    diagram_engine: Arc::clone(&diagram_engine),
                    math_service: Arc::clone(&math_service),
                    content_width: 480.0,
                    font_size: 15.0,
                    dark: false,
                    main_thread: std::thread::current().id(),
                };
                let prepared = std::thread::spawn(move || prepare_reading_note_bg(&req))
                    .join()
                    .unwrap()
                    .unwrap();

                let env = ReadingEnv {
                    note_path: "NestedRead.md".into(),
                    shared_note_path: Rc::new(RefCell::new("NestedRead.md".into())),
                    vault_root: vault.to_string_lossy().into_owned(),
                    core,
                    handle,
                    diagram_engine,
                    math_service,
                    font_size: 15.0,
                    content_width: 480.0,
                    ancestors: vec!["NestedRead.md".into()],
                    depth: 0,
                    parent_window: None,
                    scrolled: None,
                    callbacks: EmbedCallbacks {
                        on_open_note: Rc::new(|_, _| {}),
                        on_open_external: Rc::new(|_| {}),
                        on_open_tag: Rc::new(|_| {}),
                        on_export_diagram: Rc::new(|_, _| {}),
                        on_open_focus: Rc::new(|_, _| {}),
                    },
                    on_open_source: Rc::new(|_, _| {}),
                    on_open_tag: Rc::new(|_| {}),
                };

                let surface = build_reading_surface(
                    &prepared,
                    &env,
                    Rc::new(|_, _, _| {}),
                    Rc::new(|_, _| {}),
                );

                // 收集全部阅读文本视图（含 EmbedCard 内嵌文本视图）
                let mut all_views: Vec<(gtk4::TextView, gtk4::TextBuffer)> = surface.text_views();
                let mut embed_view_count = 0usize;
                let mut weak_embeds = Vec::new();
                for seg in &surface.segments {
                    if let ReadingSegment::Embed { embed, .. } = seg {
                        weak_embeds.push(embed.widget().downgrade());
                        let evs = embed.embedded_text_views();
                        embed_view_count += evs.len();
                        all_views.extend(evs);
                    }
                }
                assert!(
                    embed_view_count >= 1,
                    "expected embedded note TextView inside EmbedCard, got {embed_view_count}"
                );

                // 1. 静态不变量断言：全部阅读分段（含 EmbedCard）TextTagTable 零 invisible(true) 且无 reading_list_indent_hidden
                let mut inspected_tags = 0usize;
                for (_, buf) in &all_views {
                    let table = buf.tag_table();
                    assert!(
                        table.lookup("reading_list_indent_hidden").is_none(),
                        "reading TextTagTable must not define reading_list_indent_hidden"
                    );
                    table.foreach(|tag| {
                        inspected_tags += 1;
                        let name = tag.name().map(|n| n.to_string()).unwrap_or_default();
                        assert!(
                            !tag.is_invisible(),
                            "reading tag '{name}' must never set invisible(true)"
                        );
                    });
                }
                assert!(
                    inspected_tags >= 20,
                    "expected >= 20 inspected reading tags"
                );

                // 挂载至真实 GTK4 窗口以完成 Pango 布局与映射
                let win = gtk4::Window::builder()
                    .default_width(500)
                    .default_height(820)
                    .child(&surface.root)
                    .build();
                win.present();
                let ctx = glib::MainContext::default();
                for _ in 0..40 {
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                    if all_views
                        .first()
                        .is_some_and(|(tv, _)| tv.is_mapped() && tv.width() >= 400)
                    {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(12));
                }

                // 2. 坐标命中网格扫描断言：对全部阅读文本分段逐行（含底距边沿 y_top + line_h - 1、行尾右侧及末行下方 120px 空白区）
                let mut scanned_points = 0usize;
                for (tv, buf) in &all_views {
                    let line_count = buf.line_count();
                    let char_count = buf.char_count();
                    let vw = tv.width().max(480);
                    for line in 0..line_count {
                        let line_it = buf.iter_at_line(line).unwrap();
                        let (y_top, line_h) = tv.line_yrange(&line_it);
                        let y_samples = [
                            y_top,
                            y_top + (line_h / 2).max(1),
                            y_top + line_h.saturating_sub(1),
                        ];
                        for by in y_samples {
                            let mut bx = 0i32;
                            while bx <= vw + 40 {
                                if let Some(loc_it) = tv.iter_at_location(bx, by) {
                                    assert!(loc_it.offset() >= 0 && loc_it.offset() <= char_count);
                                }
                                if let Some((pos_it, trailing)) = tv.iter_at_position(bx, by) {
                                    assert!(pos_it.offset() >= 0 && pos_it.offset() <= char_count);
                                    assert!(trailing >= 0);
                                }
                                scanned_points += 1;
                                bx += 16;
                            }
                        }
                    }
                    if line_count > 0 {
                        let last_it = buf.iter_at_line(line_count - 1).unwrap();
                        let (last_y, last_h) = tv.line_yrange(&last_it);
                        for extra_y in [0, 20, 120] {
                            let by = last_y + last_h + extra_y;
                            for bx in [0, 80, vw / 2, vw + 20] {
                                if let Some(loc_it) = tv.iter_at_location(bx, by) {
                                    assert!(loc_it.offset() >= 0 && loc_it.offset() <= char_count);
                                }
                                if let Some((pos_it, trailing)) = tv.iter_at_position(bx, by) {
                                    assert!(pos_it.offset() >= 0 && pos_it.offset() <= char_count);
                                    assert!(trailing >= 0);
                                }
                                scanned_points += 1;
                            }
                        }
                    }
                }
                assert!(
                    scanned_points > 1000,
                    "expected > 1000 hit-test grid points, got {scanned_points}"
                );
                eprintln!(
                    "reading_surface_nested_lists_zero_invisible_and_hit_test_safety: inspected_tags={inspected_tags}, views={}, scanned_points={scanned_points}: 0 crash",
                    all_views.len()
                );

                // 3. 偏移重映射精确性断言（主文本分段）
                let main_seg = surface
                    .segments
                    .iter()
                    .find_map(|s| match s {
                        ReadingSegment::Text(t) => Some(t),
                        _ => None,
                    })
                    .expect("expected main reading TextSegment");
                let buf = &main_seg.buffer;
                let tv = &main_seg.view;
                // 注意：GtkTextBuffer::text 会跳过 ChildAnchor，只有 slice 与 iter_at_offset 保持精确 1:1 字符偏移对齐
                let full_slice = buf
                    .slice(&buf.start_iter(), &buf.end_iter(), true)
                    .to_string();

                // 3a. LinkSpan 精确覆盖链接文字本身（不含前导空白、无错位）
                let mut matched_link_texts: Vec<String> = Vec::new();
                for span in main_seg.link_spans.iter() {
                    assert!(
                        span.char_start >= 0
                            && span.char_start < span.char_end
                            && span.char_end <= buf.char_count(),
                        "invalid LinkSpan range {}..{} (char_count={})",
                        span.char_start,
                        span.char_end,
                        buf.char_count()
                    );
                    let covered = buf
                        .text(
                            &buf.iter_at_offset(span.char_start),
                            &buf.iter_at_offset(span.char_end),
                            true,
                        )
                        .to_string();
                    assert!(
                        !covered.starts_with(char::is_whitespace)
                            && !covered.ends_with(char::is_whitespace),
                        "LinkSpan must cover exact link text without leading/trailing whitespace: '{covered}'"
                    );
                    matched_link_texts.push(covered);
                }
                for expected_link in [
                    "中文双链",
                    "外部链接",
                    "知识标签",
                    "TargetNote",
                    "示例链接",
                    "有序双链",
                    "引用双链",
                    "提示链接",
                    "提示标签",
                ] {
                    assert!(
                        matched_link_texts.iter().any(|s| s == expected_link),
                        "expected exact LinkSpan for '{expected_link}', got {matched_link_texts:?}"
                    );
                }

                // 3b. 行内公式 InlineAnchor 位于正确字符位且 Widget 已挂载
                let mut anchor_offsets: Vec<i32> = Vec::new();
                let mut scan_it = buf.start_iter();
                loop {
                    if let Some(anchor) = scan_it.child_anchor() {
                        assert_eq!(
                            anchor.widgets().len(),
                            1,
                            "inline math anchor at offset {} must have 1 mounted widget",
                            scan_it.offset()
                        );
                        anchor_offsets.push(scan_it.offset());
                    }
                    if !scan_it.forward_char() {
                        break;
                    }
                }
                assert!(
                    anchor_offsets.len() >= 5,
                    "expected >= 5 mounted inline math anchors inside nested lists, got {}",
                    anchor_offsets.len()
                );
                // 核验二级嵌套列表内公式锚点紧邻预期上下文：“与行内公式 \u{fffc} 用于测试”
                let ctx_prefix = "与行内公式 ";
                let ctx_b = full_slice
                    .find(ctx_prefix)
                    .expect("missing nested list inline math context");
                let expected_anchor_off =
                    full_slice[..ctx_b + ctx_prefix.len()].chars().count() as i32;
                assert!(
                    anchor_offsets.contains(&expected_anchor_off),
                    "nested list inline math anchor drifted: expected offset {expected_anchor_off}, got {anchor_offsets:?}"
                );

                // 3c. source_anchors 单调合法
                assert!(!main_seg.source_anchors.is_empty());
                for &(src, ch) in &main_seg.source_anchors {
                    assert!(
                        ch >= 0 && ch <= buf.char_count(),
                        "source_anchor ({src}, {ch}) out of bounds (char_count={})",
                        buf.char_count()
                    );
                }
                for w in main_seg.source_anchors.windows(2) {
                    assert!(
                        w[0].0 <= w[1].0 && w[0].1 <= w[1].1,
                        "source_anchors not monotonic: {:?} -> {:?}",
                        w[0],
                        w[1]
                    );
                }

                // 3d. 多级台阶缩进（x_l0 < x_l1 < x_l2）与折行悬挂对齐（<= 2px）无回归
                let char_of = |needle: &str| -> i32 {
                    let b = full_slice
                        .find(needle)
                        .unwrap_or_else(|| panic!("missing {needle} in {full_slice}"));
                    full_slice[..b].chars().count() as i32
                };
                let x_l0 = tv
                    .iter_location(&buf.iter_at_offset(char_of("一级无序")))
                    .x();
                let x_l1 = tv
                    .iter_location(&buf.iter_at_offset(char_of("二级嵌套")))
                    .x();
                let x_l2 = tv.iter_location(&buf.iter_at_offset(char_of("三级短"))).x();
                assert!(
                    x_l0 < x_l1 && x_l1 < x_l2,
                    "expected stepped list indentation x0({x_l0}) < x1({x_l1}) < x2({x_l2})"
                );
                let l0_it = buf.iter_at_offset(char_of("一级无序"));
                let l0_rect = tv.iter_location(&l0_it);
                let mut wrap_scan = l0_it;
                let mut wrapped_x = None;
                while !wrap_scan.ends_line() && wrap_scan.forward_char() {
                    let r = tv.iter_location(&wrap_scan);
                    if r.y() > l0_rect.y() + 4 {
                        wrapped_x = Some(r.x());
                        break;
                    }
                }
                let line2_x = wrapped_x.expect("expected L0 long item to wrap onto line 2");
                assert!(
                    (line2_x - l0_rect.x()).abs() <= 2,
                    "reading hanging indent regression: line1_x={}, line2_x={line2_x}",
                    l0_rect.x()
                );

                // 4. 销毁后零循环引用
                let weak_root = surface.root.downgrade();
                let weak_tv = tv.downgrade();
                win.set_child(None::<&gtk4::Widget>);
                win.close();
                drop(all_views);
                drop(surface);
                drop(win);
                for _ in 0..10 {
                    while ctx.pending() {
                        ctx.iteration(false);
                    }
                }
                assert!(
                    weak_root.upgrade().is_none()
                        && weak_tv.upgrade().is_none()
                        && weak_embeds.iter().all(|w| w.upgrade().is_none()),
                    "reading surface leaked after drop"
                );
            },
        );
    }

    #[test]
    fn l17b_f27_strip_reading_list_indents_no_mask_bleed_after_short_run() {
        // 模拟 Callout 跨多行父 run（0..36）后紧跟仅覆盖第 0 行的短 MASK_CODEBLOCK(32) run，
        // 第 1–2 行的嵌套列表绝不得被第 0 行已结束的短 run 污染为 in_protected。
        let mut text = String::from("code header\n- parent item\n  - child item\n");
        let total_chars = text.chars().count() as i32;
        let line0_end = "code header\n".chars().count() as i32;
        let mut runs = vec![
            (0, total_chars, MASK_CALLOUT_BLOCK),
            (0, line0_end, 32u32), // 已在第 0 行结束的保护块短 run
        ];
        let mut anchors: Vec<usize> = Vec::new();
        let mut links: Vec<LinkSpan> = Vec::new();
        let mut src_anchors: Vec<(u64, i32)> = vec![(0, 0), (12, line0_end)];

        let metas = strip_reading_list_indents(
            &mut text,
            &mut runs,
            &mut anchors,
            |p| p,
            &mut links,
            &mut src_anchors,
        );
        assert_eq!(
            metas.len(),
            2,
            "后续列表行不应受前一行已结束的短 MASK_CODEBLOCK run 污染"
        );
        assert_eq!(metas[0].depth, 0);
        assert_eq!(metas[1].depth, 1);
        assert!(
            !text.contains("\n  - child item"),
            "子列表行前导两空格缩进应已被正常剥离: {text:?}"
        );
        eprintln!(
            "PASS [non-skipped]: l17b_f27_strip_reading_list_indents_no_mask_bleed_after_short_run"
        );
    }
}
