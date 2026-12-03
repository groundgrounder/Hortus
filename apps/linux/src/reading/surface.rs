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
    ListMarkerKind, MonotonicListStack, measure_prefix_width_px_with_spacing,
    reading_bullet_letter_spacing_pango, reading_list_below_px, reading_list_layout_metrics,
    reading_prose_below_px, reading_task_letter_spacing_pango, sync_first_line_no_top_pad,
    unordered_bullet_for_depth,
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

#[derive(Clone)]
pub struct ReadingSurfaceHandle {
    pub root: gtk4::Widget,
    pub content_box: gtk4::Box,
    pub scrolled: gtk4::ScrolledWindow,
    pub segments: Vec<ReadingSegment>,
    scroll_token: Rc<std::cell::Cell<u64>>,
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

    pub fn scroll_token(&self) -> u64 {
        self.scroll_token.get()
    }

    fn bump_scroll_token(&self) {
        self.scroll_token
            .set(self.scroll_token.get().wrapping_add(1));
    }

    pub fn scroll_to_source_utf16(&self, target_utf16: u64) {
        self.bump_scroll_token();
        if target_utf16 == 0 {
            self.scrolled.vadjustment().set_value(0.0);
            return;
        }
        if self.segments.is_empty() {
            return;
        }
        let seg = self
            .segments
            .iter()
            .find(|s| target_utf16 <= s.source_end())
            .or_else(|| self.segments.last())
            .unwrap();

        let target_y = match seg {
            ReadingSegment::Text(t) => {
                let char_off = map_source_utf16_to_reading_char(&t.source_anchors, target_utf16);
                let iter = t
                    .buffer
                    .iter_at_offset(char_off.clamp(0, t.buffer.char_count()));
                let rect = t.view.iter_location(&iter);
                let (wx, wy) = t.view.buffer_to_window_coords(
                    gtk4::TextWindowType::Widget,
                    rect.x(),
                    rect.y(),
                );
                t.view
                    .compute_point(
                        &self.content_box,
                        &graphene::Point::new(wx as f32, wy as f32),
                    )
                    .map(|pt| f64::from(pt.y()))
                    .unwrap_or(0.0)
            }
            other => other
                .widget()
                .compute_point(&self.content_box, &graphene::Point::new(0.0, 0.0))
                .map(|pt| f64::from(pt.y()))
                .unwrap_or(0.0),
        };

        let adj = self.scrolled.vadjustment();
        let max_y = (adj.upper() - adj.page_size()).max(0.0);
        adj.set_value((target_y - 12.0).max(0.0).min(max_y));
    }

    pub fn current_source_utf16(&self) -> u64 {
        let scroll_val = self.scrolled.vadjustment().value();
        if scroll_val <= 1.0 {
            return 0;
        }
        let top_y = (scroll_val - f64::from(self.content_box.margin_top()) + 4.0).max(0.0);
        for seg in &self.segments {
            let w = seg.widget();
            if let Some(bounds) = w.compute_bounds(&self.content_box) {
                let bottom = f64::from(bounds.y() + bounds.height());
                if bottom >= top_y {
                    return match seg {
                        ReadingSegment::Text(t) => {
                            let local_y = (top_y - f64::from(bounds.y())).max(0.0);
                            let (_, by) = t.view.window_to_buffer_coords(
                                gtk4::TextWindowType::Widget,
                                0,
                                local_y as i32,
                            );
                            let (iter, _) = t.view.line_at_y(by.max(0));
                            map_reading_char_to_source_utf16(&t.source_anchors, iter.offset())
                        }
                        _ => seg.source_start(),
                    };
                }
            }
        }
        0
    }

    pub fn scroll_fraction(&self, fraction: f64) {
        self.bump_scroll_token();
        let adj = self.scrolled.vadjustment();
        let max_y = (adj.upper() - adj.page_size()).max(0.0);
        adj.set_value((max_y * fraction.clamp(0.0, 1.0)).max(0.0));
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
        anchors[idx].1
    } else {
        anchors.last().map(|(_, c)| *c).unwrap_or(0)
    }
}

fn map_reading_char_to_source_utf16(anchors: &[(u64, i32)], char_off: i32) -> u64 {
    if anchors.is_empty() {
        return 0;
    }
    let idx = anchors.partition_point(|(_, c)| *c < char_off);
    if idx < anchors.len() {
        anchors[idx].0
    } else {
        anchors.last().map(|(s, _)| *s).unwrap_or(0)
    }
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

    let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    content_box.add_css_class("hortus-reading-box");
    content_box.set_margin_top(26);
    content_box.set_margin_bottom(52);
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
            scroll_token: Rc::new(std::cell::Cell::new(0)),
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
        scroll_token: Rc::new(std::cell::Cell::new(0)),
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

fn prepare_reading_list_metadata(
    text: &mut str,
    runs: &[(i32, i32, u32)],
) -> (Vec<(i32, i32)>, Vec<ReadingListLineMeta>) {
    let mut hidden_indent_ranges: Vec<(i32, i32)> = Vec::new();
    let mut list_lines: Vec<ReadingListLineMeta> = Vec::new();
    let mut bullet_replacements: Vec<(usize, char)> = Vec::new();

    let mut stack = MonotonicListStack::new();
    let mut run_cursor = 0usize;
    let mut line_char_start = 0i32;
    let mut line_byte_start = 0usize;

    for (line_idx, raw_line) in text.split_inclusive('\n').enumerate() {
        let line_no_nl = raw_line.trim_end_matches(['\r', '\n']);
        let line_chars = raw_line.chars().count() as i32;
        let line_char_end = line_char_start + line_chars;

        while run_cursor < runs.len() && runs[run_cursor].1 <= line_char_start {
            run_cursor += 1;
        }
        let mut combined_mask = 0u32;
        let mut scan = run_cursor;
        while scan < runs.len() && runs[scan].0 < line_char_end {
            combined_mask |= runs[scan].2;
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
                hidden_indent_ranges.push((
                    line_char_start + parsed.indent_char_start as i32,
                    line_char_start + parsed.indent_char_end as i32,
                ));
            }
            let mut marker_text =
                line_no_nl[parsed.marker_byte_start..parsed.content_byte_start].to_string();
            if parsed.kind == ListMarkerKind::Unordered && parsed.is_reading_symbol {
                let sym = unordered_bullet_for_depth(depth);
                if depth > 0 {
                    bullet_replacements.push((line_byte_start + parsed.marker_byte_start, sym));
                    if let Some(first_ch) = marker_text.chars().next() {
                        let mut updated = String::with_capacity(marker_text.len());
                        updated.push(sym);
                        updated.push_str(&marker_text[first_ch.len_utf8()..]);
                        marker_text = updated;
                    }
                }
            }
            list_lines.push(ReadingListLineMeta {
                line_idx: line_idx as i32,
                depth,
                quote_extra,
                marker_text,
                marker_char_offset: line_char_start + parsed.marker_char_start as i32,
                kind: parsed.kind,
                is_reading_symbol: parsed.is_reading_symbol,
            });
        }

        line_char_start = line_char_end;
        line_byte_start += raw_line.len();
    }

    if !bullet_replacements.is_empty() {
        // 安全原地替换：'•'/'◦'/'▪' 均为精确 3 字节 UTF-8、单标量、单 UTF-16，不改变任何偏移。
        let bytes = unsafe { text.as_bytes_mut() };
        for (byte_pos, sym) in bullet_replacements {
            let mut encoded = [0u8; 4];
            let s = sym.encode_utf8(&mut encoded);
            if s.len() == 3 && byte_pos + 3 <= bytes.len() {
                bytes[byte_pos..byte_pos + 3].copy_from_slice(s.as_bytes());
            }
        }
    }

    (hidden_indent_ranges, list_lines)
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
    let below_px = reading_list_below_px(layout.font_size, layout.embedded);
    let bullet_spacing = reading_bullet_letter_spacing_pango(layout.font_size, layout.embedded);
    let task_spacing = reading_task_letter_spacing_pango(layout.font_size, layout.embedded);
    let mut width_cache: HashMap<(String, u8), i32> = HashMap::new();
    let mut used_tags: HashMap<(i32, i32), gtk4::TextTag> = HashMap::new();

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
                let semibold = matches!(meta.kind, ListMarkerKind::Task { .. })
                    .then_some((0, first_len));
                let spacing = match style_key {
                    1 if first_len > 0 && bullet_spacing != 0 => Some((0, first_len, bullet_spacing)),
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

        let tag = used_tags
            .entry((left_margin, neg_indent))
            .or_insert_with(|| {
                let name = format!(
                    "reading_list_m{left_margin}_i{}_b{below_px}",
                    (-neg_indent).max(0)
                );
                if let Some(existing) = tag_table.lookup(&name) {
                    existing
                } else {
                    let created = gtk4::TextTag::builder()
                        .name(&name)
                        .left_margin(left_margin)
                        .indent(neg_indent)
                        .pixels_below_lines(below_px)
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
    let (hidden_indent_ranges, list_lines) =
        prepare_reading_list_metadata(&mut data.text, &data.runs);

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

    if let Some(indent_hidden) = tag_table.lookup("reading_list_indent_hidden") {
        let total = buffer.char_count();
        for (cs, ce) in hidden_indent_ranges {
            let s = cs.clamp(0, total);
            let e = ce.clamp(0, total);
            if e > s {
                buffer.apply_tag(
                    &indent_hidden,
                    &buffer.iter_at_offset(s),
                    &buffer.iter_at_offset(e),
                );
            }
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
        .pixels_above_lines(0)
        .pixels_below_lines(reading_prose_below_px(env.font_size, embedded))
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
            for meta in list_lines.iter() {
                if !meta.is_reading_symbol {
                    continue;
                }
                let Some(line_iter) = buf.iter_at_line(meta.line_idx) else {
                    continue;
                };
                let rect = tv.iter_location(&line_iter);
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
        let rule_y = (f64::from(wy1) - 5.5).floor() + 0.5;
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
        if !crate::platform::style::ensure_gtk_test_thread() {
            return;
        }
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

        let surface =
            build_reading_surface(&prepared, &env, Rc::new(|_, _, _| {}), Rc::new(|_, _| {}));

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
                assert!(plain.contains("• 一级无序列表"), "missing L0 bullet in {plain}");
                assert!(plain.contains("◦ 二级无序列表"), "missing L1 hollow bullet in {plain}");
                assert!(plain.contains("▪ 三级无序列表"), "missing L2 square bullet in {plain}");
                assert!(plain.contains("• 四级循环"), "missing L3 wrapped bullet in {plain}");
                assert!(plain.contains("☐  任务列表"), "missing unchecked task in {plain}");
                assert!(plain.contains("☑  已完成任务"), "missing checked task in {plain}");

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

                let raw_check = buf.text(&buf.start_iter(), &buf.end_iter(), true).to_string();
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
                assert!(buf.iter_at_offset(off_of("☑  已完成")).has_tag(&task_masked));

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

                let full = buf.text(&buf.start_iter(), &buf.end_iter(), true).to_string();
                let char_of = |needle: &str| -> i32 {
                    let b = full.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
                    full[..b].chars().count() as i32
                };

                let x_l0 = tv.iter_location(&buf.iter_at_offset(char_of("一级无序"))).x();
                let x_l1 = tv.iter_location(&buf.iter_at_offset(char_of("二级无序"))).x();
                let x_l2 = tv.iter_location(&buf.iter_at_offset(char_of("三级无序"))).x();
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
                    let line2_x = wrapped_x
                        .unwrap_or_else(|| panic!("expected '{needle}' list line to wrap onto line 2"));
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
}
