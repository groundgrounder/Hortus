// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑模式第 2 阶段块级原地实时预览（Mermaid / 块级 LaTeX 公式 / 独立行本地图片 / GFM 表格）：
//! - 严格遵循零改 `edit_buffer` 文本、零插 `TextChildAnchor`、零污染原生撤销栈与零 `TextTag` 左右边距（F03）；
//! - 采用 GTK4 原生 `TextView::add_overlay` / `move_overlay` / `remove` + 量化 `live_block_pad_<px>` 垂直占位；
//! - 所有内核解析与渲染准备全部在后台工作线程执行，主线程仅轻量挂载、复用与同步坐标；
//! - 全程仅持弱引用，`teardown()` 彻底卸载全部覆盖控件、清理占位标签与定时器，保证零引用循环。

use crate::core::Utf16Mapper;
use crate::editor::code_block_editor::{
    CodeBlockKeyAction, CodeCardCallbacks, FencedCodeModel, InlineCodeBlockEditor,
};
use crate::editor::live_preview::{LivePreviewBlockEvent, LivePreviewController};
use crate::editor::live_preview_math::{
    EditInlineMathItem, collect_edit_inline_math, extract_edit_inline_math_from_reading,
};
use crate::editor::table_editor::{
    EditableTableCard, TableCardCallbacks, TableCellKeyAction, TableFloatingActionBar,
    compute_floating_bar_rect, show_table_context_menu,
};
use crate::editor::table_editor_model::{TableAction, TableEditorModel};
use crate::platform::style::ThemeContext;
use crate::reading::prepare::{DecodedReadingModel, PreparedReadingNote};
use crate::reading::surface::make_embed_body_builder;
use crate::render::code_block::{
    CodeBlockCard, build_editable_code_block_card, extract_fence_language,
};
use crate::render::diagram::{
    DiagramExportKind, DiagramExportMeta, RenderedDiagram, format_diagram_failure,
    render_block_with_engine,
};
use crate::render::diagram_card::{
    DiagramCallbacks, DiagramCard, build_diagram_card, diagram_render_width,
};
use crate::render::embed::{
    EmbedCallbacks, EmbedCard, EmbedRequest, PreparedEmbed, build_embed_card, prepare_embed_bg,
};
use crate::render::math::{MathRenderService, PreparedMathBlock};
use crate::render::math_widgets::build_display_math_widget;
use crate::render::media::{
    LinkOpenCallback, LinkOpenUriCallback, PreparedMedia, build_image_widget,
    prepare_media_blocks_bg,
};
use crate::window::reading_layout::is_mmd_path;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use hortus_ffi::{
    DiagramEngine, DiagramIdentity, DocumentSession, ResolvedLinkInfo, VaultHandle, WorkspaceCore,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

const PAD_STEP_PX: i32 = 2;
const MAX_PAD_TAG_POOL: usize = 64;
const MAX_BLOCK_PAD_PX: i32 = 16_384;
const WIDTH_BUCKET_PX: i32 = 16;
const MIN_COLUMN_WIDTH_PX: i32 = 160;
const RESIZE_REFRESH_DEBOUNCE_MS: u64 = 180;
const CODE_IDLE_SYNC_DEBOUNCE_MS: u64 = 1200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditBlockKind {
    Frontmatter,
    Mermaid,
    DisplayMath,
    Image,
    Table,
    CodeBlock,
    Embed,
}

#[derive(Clone)]
pub enum PreparedEditBlockData {
    Frontmatter {
        summary: String,
    },
    Mermaid {
        diagram: RenderedDiagram,
        source_text: Arc<str>,
        note_path: String,
        diagram_engine: Arc<DiagramEngine>,
    },
    DisplayMath {
        math: PreparedMathBlock,
    },
    Image {
        media: PreparedMedia,
    },
    Table {
        media: PreparedMedia,
    },
    CodeBlock {
        code: String,
        language: Option<String>,
    },
    Embed {
        target: String,
        heading: Option<String>,
        alias: Option<String>,
        note_path: String,
        vault_root: String,
        font_size: f64,
        dark: bool,
        handle: Arc<VaultHandle>,
        core: Arc<WorkspaceCore>,
        diagram_engine: Arc<DiagramEngine>,
        math_service: Arc<MathRenderService>,
        prepared: PreparedEmbed,
    },
}

type DiagramCollapseCallback = Rc<dyn Fn(u32, Vec<String>, hortus_ffi::SceneData)>;
type DiagramSceneCallback = Rc<dyn Fn(u32, hortus_ffi::SceneData)>;
type OwnedRangesCallback = Rc<dyn Fn(Vec<(usize, usize)>)>;
type PreparedEmbedEntry = (String, Option<String>, Option<String>, PreparedEmbed);

#[derive(Clone)]
pub struct PreparedEditBlock {
    pub kind: EditBlockKind,
    pub first_line: usize,
    pub last_line: usize,
    pub source_start_char: usize,
    pub source_end_char: usize,
    pub fingerprint: u64,
    pub data: PreparedEditBlockData,
}

pub struct PreparedEditBlocksPayload {
    pub revision: u64,
    pub dark: bool,
    pub high_contrast: bool,
    pub font_size: f64,
    pub width_bucket: i32,
    pub content_width: f64,
    pub blocks: Vec<PreparedEditBlock>,
    pub inline_math: Vec<EditInlineMathItem>,
}

pub struct PrepareEditBlocksRequest {
    pub note_path: String,
    pub vault_root: String,
    pub session: Arc<DocumentSession>,
    pub core: Arc<WorkspaceCore>,
    pub handle: Option<Arc<VaultHandle>>,
    pub diagram_engine: Arc<DiagramEngine>,
    pub math_service: Arc<MathRenderService>,
    pub content_width: f64,
    pub font_size: f64,
    pub dark: bool,
    pub high_contrast: bool,
    pub accent_rgba_bits: [u32; 4],
}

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

/// 精确锁定覆盖控件宽度的轻量容器：
/// 避免 `GtkTextView::add_overlay` 按子控件自然宽分配导致窄块不居中或宽表越出右边界。
mod slot_imp {
    use super::*;

    pub struct LiveBlockSlot {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub target_width: Cell<i32>,
        pub max_viewport_width: Cell<i32>,
        pub max_viewport_height: Cell<i32>,
        pub full_height: Cell<i32>,
        pub child_y_offset: Cell<i32>,
        pub on_height_changed: RefCell<Option<Rc<dyn Fn()>>>,
    }

    impl Default for LiveBlockSlot {
        fn default() -> Self {
            Self {
                child: RefCell::new(None),
                target_width: Cell::new(640),
                max_viewport_width: Cell::new(0),
                max_viewport_height: Cell::new(0),
                full_height: Cell::new(24),
                child_y_offset: Cell::new(0),
                on_height_changed: RefCell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LiveBlockSlot {
        const NAME: &'static str = "HortusLiveBlockSlot";
        type Type = super::LiveBlockSlot;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for LiveBlockSlot {
        fn dispose(&self) {
            *self.on_height_changed.borrow_mut() = None;
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for LiveBlockSlot {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.child.borrow().clone() else {
                return (0, 0, -1, -1);
            };
            let max_vw = self.max_viewport_width.get();
            let raw_w = self.target_width.get().max(MIN_COLUMN_WIDTH_PX);
            let w = if max_vw > 0 {
                raw_w.min(max_vw).max(1)
            } else {
                raw_w
            };
            match orientation {
                gtk4::Orientation::Horizontal => (w, w, -1, -1),
                _ => {
                    let (min_h, nat_h, _, _) = child.measure(gtk4::Orientation::Vertical, w);
                    let full_h = nat_h.max(min_h).max(20);
                    self.full_height.set(full_h);
                    let max_vh = self.max_viewport_height.get();
                    let clamped_nat = if max_vh > 0 {
                        full_h.min(max_vh).max(1)
                    } else {
                        full_h
                    };
                    let clamped_min = if max_vh > 0 {
                        min_h.max(20).min(max_vh).max(1)
                    } else {
                        min_h.max(20)
                    };
                    (clamped_min.min(clamped_nat), clamped_nat, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().clone() {
                let _ = child.measure(gtk4::Orientation::Horizontal, -1);
                let (min_h, nat_h, _, _) = child.measure(gtk4::Orientation::Vertical, width);
                let full_h = nat_h.max(min_h).max(height);
                let prev_h = self.full_height.replace(full_h);
                if prev_h != full_h
                    && let Some(cb) = self.on_height_changed.borrow().as_ref()
                {
                    cb();
                }
                let y_off = if full_h > height {
                    self.child_y_offset.get().clamp(-(full_h - height), 0)
                } else {
                    0
                };
                let transform = (y_off != 0).then(|| {
                    gtk4::gsk::Transform::new()
                        .translate(&gtk4::graphene::Point::new(0.0, y_off as f32))
                });
                child.allocate(width, full_h, baseline, transform);
            }
        }
    }
}

glib::wrapper! {
    pub struct LiveBlockSlot(ObjectSubclass<slot_imp::LiveBlockSlot>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl LiveBlockSlot {
    pub fn new(target_width: i32, child: &impl IsA<gtk4::Widget>) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_overflow(gtk4::Overflow::Hidden);
        obj.imp()
            .target_width
            .set(target_width.max(MIN_COLUMN_WIDTH_PX));
        let w: gtk4::Widget = child.clone().upcast();
        w.set_parent(&obj);
        *obj.imp().child.borrow_mut() = Some(w);
        install_slot_scroll_passthrough(&obj);
        obj
    }

    /// 卸下当前子控件并隐藏壳体（用于复用 `GtkTextViewChild` 内已挂载槽位，严禁销毁共享覆盖祖先）。
    pub fn clear_child(&self) {
        let imp = self.imp();
        *imp.on_height_changed.borrow_mut() = None;
        if let Some(old) = imp.child.borrow_mut().take() {
            old.unparent();
        }
        imp.child_y_offset.set(0);
        imp.full_height.set(0);
        self.set_visible(false);
    }

    /// 复用已挂载的空槽位承载新块子控件。
    pub fn replace_child(&self, target_width: i32, child: &impl IsA<gtk4::Widget>) {
        let imp = self.imp();
        if let Some(old) = imp.child.borrow_mut().take() {
            old.unparent();
        }
        imp.target_width.set(target_width.max(MIN_COLUMN_WIDTH_PX));
        imp.child_y_offset.set(0);
        let w: gtk4::Widget = child.clone().upcast();
        w.set_parent(self);
        *imp.child.borrow_mut() = Some(w);
        self.queue_resize();
    }

    pub fn set_target_width(&self, width: i32) -> bool {
        let clamped = width.max(MIN_COLUMN_WIDTH_PX);
        if self.imp().target_width.get() != clamped {
            self.imp().target_width.set(clamped);
            self.queue_resize();
            true
        } else {
            false
        }
    }

    /// 同步视口上限与目标列宽；任意值变化时主动失效 GTK 尺寸缓存，确保 `GtkTextViewChild` 立即重测不告警。
    pub fn set_viewport_bounds(&self, col_w: i32, max_vw: i32, max_vh: i32) -> bool {
        let imp = self.imp();
        let next_w = col_w.max(1);
        let next_vw = max_vw.max(0);
        let next_vh = max_vh.max(0);
        if imp.target_width.get() != next_w
            || imp.max_viewport_width.get() != next_vw
            || imp.max_viewport_height.get() != next_vh
        {
            imp.target_width.set(next_w);
            imp.max_viewport_width.set(next_vw);
            imp.max_viewport_height.set(next_vh);
            self.queue_resize();
            true
        } else {
            false
        }
    }

    pub fn set_child_y_offset(&self, offset: i32) {
        let clamped = offset.min(0);
        if self.imp().child_y_offset.get() != clamped {
            self.imp().child_y_offset.set(clamped);
            self.queue_allocate();
        }
    }

    pub fn set_on_height_changed(&self, cb: Option<Rc<dyn Fn()>>) {
        *self.imp().on_height_changed.borrow_mut() = cb;
    }

    pub fn measure_full_height(&self, col_w: i32) -> i32 {
        let w = col_w.max(MIN_COLUMN_WIDTH_PX);
        let Some(child) = self.imp().child.borrow().clone() else {
            return 20;
        };
        let (min_h, nat_h, _, _) = child.measure(gtk4::Orientation::Vertical, w);
        let full_h = nat_h.max(min_h).max(20);
        self.imp().full_height.set(full_h);
        full_h
    }
}

/// 兜底将无内层滚动容器的块卡片（图片、错误降级卡片等）上的垂直滚轮平滑透传给外层 `edit_scrolled`。
fn install_slot_scroll_passthrough(slot: &LiveBlockSlot) {
    let ctrl = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
    ctrl.set_propagation_phase(gtk4::PropagationPhase::Bubble);
    let weak_slot = slot.downgrade();
    ctrl.connect_scroll(move |controller, dx, dy| {
        let Some(slot) = weak_slot.upgrade() else {
            return glib::Propagation::Proceed;
        };
        if !crate::platform::viewport::should_forward_vertical_scroll(
            dx,
            dy,
            controller.current_event_state(),
        ) {
            return glib::Propagation::Proceed;
        }
        let mut cursor = slot.parent();
        while let Some(ancestor) = cursor {
            if let Some(outer) = ancestor.downcast_ref::<gtk4::ScrolledWindow>()
                && outer.vscrollbar_policy() != gtk4::PolicyType::Never
            {
                let adj = outer.vadjustment();
                let upper_bound = (adj.upper() - adj.page_size()).max(adj.lower());
                let delta_px = match controller.unit() {
                    gtk4::gdk::ScrollUnit::Wheel => {
                        dy * (f64::from(outer.height().max(240)) * 0.15).max(40.0)
                    }
                    _ => dy,
                };
                let next = (adj.value() + delta_px).clamp(adj.lower(), upper_bound);
                if (next - adj.value()).abs() > 0.01 {
                    adj.set_value(next);
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }
            cursor = ancestor.parent();
        }
        glib::Propagation::Proceed
    });
    slot.add_controller(ctrl);
}

pub fn quantize_width_bucket(width: f64) -> i32 {
    let w = width.round().max(f64::from(MIN_COLUMN_WIDTH_PX)) as i32;
    (w / WIDTH_BUCKET_PX) * WIDTH_BUCKET_PX
}

pub fn quantize_pad_px(extra_below: i32) -> i32 {
    let clamped = extra_below.clamp(0, MAX_BLOCK_PAD_PX);
    if clamped == 0 {
        0
    } else {
        ((clamped + PAD_STEP_PX - 1) / PAD_STEP_PX) * PAD_STEP_PX
    }
}

pub fn accent_rgba_bits(accent: gdk::RGBA) -> [u32; 4] {
    [
        accent.red().to_bits(),
        accent.green().to_bits(),
        accent.blue().to_bits(),
        accent.alpha().to_bits(),
    ]
}

fn hash_bytes(tag: u8, parts: &[&[u8]]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    tag.hash(&mut hasher);
    for p in parts {
        p.len().hash(&mut hasher);
        p.hash(&mut hasher);
    }
    hasher.finish()
}

struct BlockSpanInfo {
    first_line: usize,
    last_line: usize,
    source_start_char: usize,
    source_end_char: usize,
    source_start_byte: usize,
    source_end_byte: usize,
    standalone_line: bool,
}

fn utf16_span_to_block_info(
    source_text: &str,
    mapper: &Utf16Mapper,
    start_u16: u64,
    len_u16: u64,
) -> Option<BlockSpanInfo> {
    if source_text.is_empty() || len_u16 == 0 {
        return None;
    }
    let b0 = mapper
        .utf16_to_byte(start_u16 as usize)
        .min(source_text.len());
    let b1_raw = mapper
        .utf16_to_byte(start_u16.saturating_add(len_u16) as usize)
        .min(source_text.len());
    if b1_raw <= b0 {
        return None;
    }
    let mut b1 = b1_raw;
    while b1 > b0 && matches!(source_text.as_bytes()[b1 - 1], b'\n' | b'\r') {
        b1 -= 1;
    }
    if b1 <= b0 {
        return None;
    }
    let first_line = source_text[..b0].bytes().filter(|&b| b == b'\n').count();
    let last_line = source_text[..b1].bytes().filter(|&b| b == b'\n').count();
    let line_start_b = source_text[..b0].rfind('\n').map_or(0, |idx| idx + 1);
    let line_end_b = source_text[b1..]
        .find('\n')
        .map_or(source_text.len(), |idx| b1 + idx);
    let prefix_empty = source_text[line_start_b..b0].trim().is_empty();
    let suffix_empty = source_text[b1..line_end_b].trim().is_empty();
    Some(BlockSpanInfo {
        first_line,
        last_line: last_line.max(first_line),
        source_start_char: mapper.byte_to_char(b0),
        source_end_char: mapper.byte_to_char(b1),
        source_start_byte: b0,
        source_end_byte: b1,
        standalone_line: prefix_empty && suffix_empty,
    })
}

/// 后台工作线程执行：采集当前修订号下的可渲染块（Mermaid / 块级公式 / 图片 / 表格 / 围栏代码 / 独立行嵌入）与行内公式并完成渲染准备（零主线程阻塞）。
pub fn prepare_edit_blocks_bg(
    req: &PrepareEditBlocksRequest,
) -> Result<PreparedEditBlocksPayload, String> {
    let width_bucket = quantize_width_bucket(req.content_width);
    let font_size_bits = req.font_size.to_bits();
    if is_mmd_path(&req.note_path) {
        let rev = req.session.snapshot().map(|s| s.revision).unwrap_or(0);
        return Ok(PreparedEditBlocksPayload {
            revision: rev,
            dark: req.dark,
            high_contrast: req.high_contrast,
            font_size: req.font_size,
            width_bucket,
            content_width: req.content_width,
            blocks: Vec::new(),
            inline_math: Vec::new(),
        });
    }

    let mut consistent = None;
    for _ in 0..3 {
        let wire = req.session.reading_model().map_err(|e| e.to_string())?;
        let snapshot = req.session.snapshot().map_err(|e| e.to_string())?;
        if wire.revision != snapshot.revision {
            continue;
        }
        let math_blocks = req.session.math_blocks().unwrap_or_default();
        let raw_media_blocks = req
            .session
            .media_blocks(
                req.content_width.max(f64::from(MIN_COLUMN_WIDTH_PX)),
                req.font_size,
            )
            .unwrap_or_default();
        let after = req.session.snapshot().map_err(|e| e.to_string())?;
        if after.revision == wire.revision {
            consistent = Some((wire, snapshot, math_blocks, raw_media_blocks));
            break;
        }
    }
    let (wire, snapshot, math_blocks, raw_media_blocks) =
        consistent.ok_or_else(|| "edit_blocks.revision_changed".to_string())?;

    let model = DecodedReadingModel::decode(&wire)?;
    let source_text = snapshot.text;
    let src_mapper = Utf16Mapper::new(&source_text);
    let shared_source: Arc<str> = Arc::from(source_text.as_str());
    let diagram_width = diagram_render_width(req.content_width);

    let mut diagrams = Vec::new();
    let mut ordinal = 0u32;
    for blk in &model.blocks {
        if !blk.diagram {
            continue;
        }
        ordinal += 1;
        let (u16_start, u16_end) = snapshot
            .blocks
            .iter()
            .find(|sb| sb.ordinal == ordinal)
            .or_else(|| snapshot.blocks.get((ordinal - 1) as usize))
            .map(|sb| (sb.start, sb.start + sb.length))
            .unwrap_or((blk.source_start, blk.source_start + blk.source_length));
        let s_start = src_mapper.utf16_to_byte(u16_start as usize) as u64;
        let s_end = src_mapper.utf16_to_byte(u16_end as usize) as u64;
        let collapsed = req
            .core
            .collapsed_nodes(req.vault_root.clone(), req.note_path.clone(), ordinal)
            .unwrap_or_default();
        match render_block_with_engine(
            &req.diagram_engine,
            &source_text,
            false,
            diagram_width,
            &collapsed,
            DiagramIdentity {
                document: req.note_path.clone(),
                block: ordinal,
                revision: wire.revision,
                dark: req.dark,
                font_generation: font_size_bits,
                request_generation: 1,
            },
            None,
        ) {
            Ok(scene) => diagrams.push((
                u16_start,
                u16_end.saturating_sub(u16_start),
                RenderedDiagram {
                    ordinal,
                    source_start: s_start,
                    source_end: s_end,
                    previous: scene.previous.clone(),
                    scene: Some(scene),
                    failure: None,
                    collapsed,
                },
            )),
            Err(err) => diagrams.push((
                u16_start,
                u16_end.saturating_sub(u16_start),
                RenderedDiagram {
                    ordinal,
                    source_start: s_start,
                    source_end: s_end,
                    previous: None,
                    scene: None,
                    failure: Some(format_diagram_failure(&err)),
                    collapsed,
                },
            )),
        }
    }

    let prepared_math = if source_text.contains('$') {
        let non_empty_math: Vec<_> = math_blocks
            .into_iter()
            .filter(|m| !m.latex.trim().is_empty())
            .collect();
        if !non_empty_math.is_empty() {
            req.math_service
                .prepare_blocks(&non_empty_math, req.font_size, false)
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let inline_math = collect_edit_inline_math(&source_text, &prepared_math);

    let adapted_media = crate::adapt_media_blocks!(&raw_media_blocks);
    let prepared_media = if !adapted_media.is_empty() {
        prepare_media_blocks_bg(
            &adapted_media,
            &req.vault_root,
            req.font_size,
            &req.math_service,
        )
    } else {
        Vec::new()
    };

    let mut prepared_embeds: HashMap<usize, PreparedEmbedEntry> = HashMap::new();
    let has_standalone_embed = prepared_media.iter().any(|item| {
        item.block.columns.is_empty()
            && item.block.image_wiki
            && item.reason.starts_with("embed.")
            && utf16_span_to_block_info(
                &source_text,
                &src_mapper,
                item.block.source_start,
                item.block.source_length,
            )
            .is_some_and(|s| s.standalone_line)
    });
    if has_standalone_embed
        && let Some(ref handle) = req.handle
    {
        let know = handle.knowledge_markup(req.note_path.clone(), source_text.clone());
        let embed_links: Vec<&ResolvedLinkInfo> = know
            .links
            .iter()
            .filter(|l| l.embed && !l.attachment && !l.in_diagram)
            .collect();
        for (idx, item) in prepared_media.iter().enumerate() {
            if !(item.block.columns.is_empty()
                && item.block.image_wiki
                && item.reason.starts_with("embed."))
            {
                continue;
            }
            let Some(span) = utf16_span_to_block_info(
                &source_text,
                &src_mapper,
                item.block.source_start,
                item.block.source_length,
            ) else {
                continue;
            };
            if !span.standalone_line {
                continue;
            }
            let src_u16 = item.block.source_start;
            if let Some(link) = embed_links
                .iter()
                .find(|l| src_u16 >= l.start_utf16 && src_u16 < l.start_utf16 + l.length_utf16)
            {
                let embed_req = EmbedRequest {
                    source_path: req.note_path.clone(),
                    target: link.target.clone(),
                    heading: link.heading.clone(),
                    alias: link.alias.clone(),
                    ancestors: vec![req.note_path.clone()],
                    depth: 0,
                    width: req.content_width.max(240.0),
                    font_size: req.font_size,
                    dark: req.dark,
                    vault_root: req.vault_root.clone(),
                    handle: Arc::clone(handle),
                    core: Arc::clone(&req.core),
                    diagram_engine: Arc::clone(&req.diagram_engine),
                    math_service: Arc::clone(&req.math_service),
                };
                if let Ok(pre) = prepare_embed_bg(&embed_req) {
                    prepared_embeds.insert(
                        idx,
                        (
                            link.target.clone(),
                            link.heading.clone(),
                            link.alias.clone(),
                            pre,
                        ),
                    );
                }
            }
        }
    }

    let fenced_code = extract_fenced_code_blocks_for_edit(&model, &source_text, &src_mapper);

    let blocks = collect_prepared_edit_blocks(
        &source_text,
        &shared_source,
        &req.note_path,
        &req.vault_root,
        &req.core,
        req.handle.as_ref(),
        &req.diagram_engine,
        &req.math_service,
        diagrams,
        &prepared_math,
        &prepared_media,
        &prepared_embeds,
        fenced_code,
        req.dark,
        req.high_contrast,
        req.accent_rgba_bits,
        req.font_size,
        width_bucket,
    );

    Ok(PreparedEditBlocksPayload {
        revision: wire.revision,
        dark: req.dark,
        high_contrast: req.high_contrast,
        font_size: req.font_size,
        width_bucket,
        content_width: req.content_width,
        blocks,
        inline_math,
    })
}

/// 复用初次打开或刷新阅读态已后台准备好的 `PreparedReadingNote`（含嵌入卡片与行内公式），零重复解析与排版。
#[allow(clippy::too_many_arguments)]
pub fn extract_edit_blocks_from_reading(
    prepared: &PreparedReadingNote,
    vault_root: &str,
    core: &Arc<WorkspaceCore>,
    handle: Option<&Arc<VaultHandle>>,
    diagram_engine: &Arc<DiagramEngine>,
    math_service: &Arc<MathRenderService>,
    content_width: f64,
    font_size: f64,
    theme: ThemeContext,
) -> PreparedEditBlocksPayload {
    let width_bucket = quantize_width_bucket(content_width);
    let accent_bits = accent_rgba_bits(theme.accent);
    if prepared.is_mmd || is_mmd_path(&prepared.path) {
        return PreparedEditBlocksPayload {
            revision: prepared.revision,
            dark: theme.is_dark,
            high_contrast: theme.high_contrast,
            font_size,
            width_bucket,
            content_width,
            blocks: Vec::new(),
            inline_math: Vec::new(),
        };
    }

    let source_text = &prepared.source_text;
    let mapper = Utf16Mapper::new(source_text);
    let shared_source: Arc<str> = Arc::from(source_text.as_str());

    let mut diagram_entries = Vec::new();
    let mut ordinal = 0u32;
    for blk in &prepared.model.blocks {
        if !blk.diagram {
            continue;
        }
        ordinal += 1;
        if let Some(diag) = prepared.diagrams.iter().find(|d| d.ordinal == ordinal) {
            let u16_start = if diag.source_end > diag.source_start {
                mapper.byte_to_utf16(diag.source_start as usize) as u64
            } else {
                blk.source_start
            };
            let u16_end = if diag.source_end > diag.source_start {
                mapper.byte_to_utf16(diag.source_end as usize) as u64
            } else {
                blk.source_start + blk.source_length
            };
            diagram_entries.push((u16_start, u16_end.saturating_sub(u16_start), diag.clone()));
        }
    }

    let mut prepared_embeds: HashMap<usize, PreparedEmbedEntry> = HashMap::new();
    if let Some(know) = &prepared.knowledge
        && !prepared.embeds.is_empty()
    {
        let embed_links: Vec<&ResolvedLinkInfo> = know
            .links
            .iter()
            .filter(|l| l.embed && !l.attachment && !l.in_diagram)
            .collect();
        for (&idx, pre) in &prepared.embeds {
            let Some(item) = prepared.media.get(idx) else {
                continue;
            };
            let src_u16 = item.block.source_start;
            if let Some(link) = embed_links
                .iter()
                .find(|l| src_u16 >= l.start_utf16 && src_u16 < l.start_utf16 + l.length_utf16)
            {
                prepared_embeds.insert(
                    idx,
                    (
                        link.target.clone(),
                        link.heading.clone(),
                        link.alias.clone(),
                        pre.clone(),
                    ),
                );
            }
        }
    }

    let inline_math = extract_edit_inline_math_from_reading(prepared);
    let fenced_code = extract_fenced_code_blocks_for_edit(&prepared.model, source_text, &mapper);

    let blocks = collect_prepared_edit_blocks(
        source_text,
        &shared_source,
        &prepared.path,
        vault_root,
        core,
        handle,
        diagram_engine,
        math_service,
        diagram_entries,
        &prepared.math,
        &prepared.media,
        &prepared_embeds,
        fenced_code,
        theme.is_dark,
        theme.high_contrast,
        accent_bits,
        font_size,
        width_bucket,
    );

    PreparedEditBlocksPayload {
        revision: prepared.revision,
        dark: theme.is_dark,
        high_contrast: theme.high_contrast,
        font_size,
        width_bucket,
        content_width,
        blocks,
        inline_math,
    }
}

fn find_opening_fence_line_edit(
    source_text: &str,
    blk_b0: usize,
    body_b0: usize,
) -> Option<(usize, &str)> {
    let prefix = source_text.get(blk_b0..body_b0)?;
    let mut end = prefix.len();
    for _ in 0..4 {
        let trimmed = prefix[..end].trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return None;
        }
        let line_start = trimmed.rfind('\n').map_or(0, |i| i + 1);
        let line = &trimmed[line_start..];
        let stripped = line.trim_start_matches([' ', '\t', '>']).trim_end();
        if stripped.is_empty() {
            end = line_start;
            continue;
        }
        return Some((blk_b0 + line_start, line));
    }
    None
}

/// 从已解码的阅读模型提取全部非 Mermaid 顶级围栏代码块（支持 ```` ``` ```` / `~~~` 及无语言围栏），
/// 保持与阅读态 `CodeBlockCard` 100% 同源解析。
fn extract_fenced_code_blocks_for_edit(
    model: &DecodedReadingModel,
    source_text: &str,
    src_mapper: &Utf16Mapper,
) -> Vec<(u64, u64, String, Option<String>)> {
    const FENCED_CODE_MASK: u32 = 65536;
    let disp_mapper = Utf16Mapper::new(&model.text);
    let mut out = Vec::new();
    for blk in &model.blocks {
        if blk.diagram {
            continue;
        }
        let before_len = out.len();
        let blk_disp_u16 = blk.display_start as usize;
        let blk_src_u16 = blk.source_start;
        let blk_src_end_u16 = blk.source_start + blk.source_length;
        let blk_src_b0 = src_mapper.utf16_to_byte(blk_src_u16 as usize);
        let blk_src_b1 = src_mapper
            .utf16_to_byte(blk_src_end_u16 as usize)
            .min(source_text.len());

        let slice = &model.runs[blk.run_start..blk.run_start + blk.run_len];
        let mut active: Option<(usize, usize, u64, u64)> = None;
        let mut flush = |span: (usize, usize, u64, u64)| {
            let (disp_s_u16, disp_e_u16, src_s_rel, src_e_rel) = span;
            let cs = disp_mapper.utf16_to_char(disp_s_u16);
            let ce = disp_mapper.utf16_to_char(disp_e_u16);
            if ce <= cs {
                return;
            }
            let b0 = disp_mapper.char_to_byte(cs);
            let b1 = disp_mapper.char_to_byte(ce);
            let Some(raw_code) = model.text.get(b0..b1) else {
                return;
            };
            let display_code = raw_code
                .strip_suffix("\r\n")
                .or_else(|| raw_code.strip_suffix('\n'))
                .unwrap_or(raw_code);
            let body_src_u16 = blk_src_u16 + src_s_rel;
            let body_src_b0 = src_mapper.utf16_to_byte(body_src_u16 as usize);
            let body_end_u16 = (blk_src_u16 + src_e_rel).min(blk_src_end_u16);
            let Some((fence_b0, fence_line)) =
                find_opening_fence_line_edit(source_text, blk_src_b0, body_src_b0)
            else {
                return;
            };
            // 仅接管顶级围栏块，避免误吞引用/列表外层容器前缀
            if fence_b0 != blk_src_b0 {
                return;
            }
            let lang = extract_fence_language(fence_line);
            if lang
                .as_deref()
                .is_some_and(|l| l.eq_ignore_ascii_case("mermaid"))
            {
                return;
            }
            let start_u16 = src_mapper.byte_to_utf16(fence_b0) as u64;
            let end_u16 = blk_src_end_u16.max(body_end_u16);
            if end_u16 > start_u16 {
                out.push((
                    start_u16,
                    end_u16 - start_u16,
                    display_code.to_string(),
                    lang,
                ));
            }
        };
        for run in slice {
            if (run.mask & FENCED_CODE_MASK) == 0 || run.length == 0 {
                if let Some(span) = active.take() {
                    flush(span);
                }
                continue;
            }
            let r_s = blk_disp_u16 + run.start as usize;
            let r_e = r_s + run.length as usize;
            let r_src_s = run.source_start;
            let r_src_e = run.source_start + run.source_length;
            match active.as_mut() {
                Some((_, e, _, se)) if *e == r_s => {
                    *e = r_e;
                    *se = (*se).max(r_src_e);
                }
                Some(_) => {
                    if let Some(prev) = active.take() {
                        flush(prev);
                    }
                    active = Some((r_s, r_e, r_src_s, r_src_e));
                }
                None => {
                    active = Some((r_s, r_e, r_src_s, r_src_e));
                }
            }
        }
        if let Some(span) = active.take() {
            flush(span);
        }
        // F14：用户清空代码正文后（如 ```` ```rust\n``` ````）阅读模型无非零代码 run；
        // 直接按源码核验仍闭合的顶层围栏代码块并产出空正文卡片，避免 1.2s 空闲写回后强退原位编辑。
        if out.len() == before_len
            && blk_src_end_u16 > blk_src_u16
            && let Some(blk_raw) = source_text.get(blk_src_b0..blk_src_b1)
            && let Some(parsed) = FencedCodeModel::parse(blk_raw.trim_end_matches(['\r', '\n']))
            && parsed.has_closing_fence()
            && parsed.body().is_empty()
        {
            let lang = parsed.language();
            if !lang
                .as_deref()
                .is_some_and(|l| l.eq_ignore_ascii_case("mermaid"))
            {
                out.push((
                    blk_src_u16,
                    blk_src_end_u16 - blk_src_u16,
                    String::new(),
                    lang,
                ));
            }
        }
    }
    out
}

/// 提取文档第 0 行起合法闭合的 YAML Frontmatter（`---\n...\n---` / `...`），
/// 生成与阅读态 `reading.rs` + `assemble.rs` 完全一致的单行紧凑属性摘要。
fn extract_frontmatter_for_edit(
    source_text: &str,
    mapper: &Utf16Mapper,
) -> Option<(usize, usize, usize, usize, usize, String)> {
    if !(source_text.starts_with("---\n") || source_text.starts_with("---\r\n")) {
        return None;
    }
    let first_nl = source_text.find('\n')?;
    let mut byte_pos = first_nl + 1;
    let mut fields: Vec<&str> = Vec::new();
    let mut closing: Option<(usize, usize)> = None;

    for (line_idx, raw_line) in (1usize..).zip(source_text[byte_pos..].split_inclusive('\n')) {
        let trimmed_end = raw_line.trim_end_matches(['\r', '\n']);
        if matches!(trimmed_end.trim(), "---" | "...") {
            closing = Some((line_idx, byte_pos + trimmed_end.len()));
            break;
        }
        let field = trimmed_end.trim();
        if !field.is_empty() {
            fields.push(field);
        }
        byte_pos += raw_line.len();
    }

    let (last_line, end_byte) = closing?;
    let prop_label = crate::i18n::tr(crate::i18n::Key::ReadingPropertiesLabel);
    let summary = if fields.is_empty() {
        prop_label.to_string()
    } else {
        format!("{prop_label}  {}", fields.join("  ·  "))
    };
    Some((0, last_line, 0, mapper.byte_to_char(end_byte), end_byte, summary))
}

#[allow(clippy::too_many_arguments)]
fn collect_prepared_edit_blocks(
    source_text: &str,
    shared_source: &Arc<str>,
    note_path: &str,
    vault_root: &str,
    core: &Arc<WorkspaceCore>,
    handle: Option<&Arc<VaultHandle>>,
    diagram_engine: &Arc<DiagramEngine>,
    math_service: &Arc<MathRenderService>,
    diagrams: Vec<(u64, u64, RenderedDiagram)>,
    prepared_math: &[PreparedMathBlock],
    prepared_media: &[PreparedMedia],
    prepared_embeds: &HashMap<usize, PreparedEmbedEntry>,
    fenced_code: Vec<(u64, u64, String, Option<String>)>,
    dark: bool,
    high_contrast: bool,
    accent_bits: [u32; 4],
    font_size: f64,
    width_bucket: i32,
) -> Vec<PreparedEditBlock> {
    let mapper = Utf16Mapper::new(source_text);
    let theme_bytes = [
        u8::from(dark),
        u8::from(high_contrast),
        (width_bucket & 0xff) as u8,
        ((width_bucket >> 8) & 0xff) as u8,
    ];
    let font_bytes = font_size.to_bits().to_le_bytes();
    let accent_bytes: Vec<u8> = accent_bits.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut blocks = Vec::new();

    if let Some((first_line, last_line, source_start_char, source_end_char, end_byte, summary)) =
        extract_frontmatter_for_edit(source_text, &mapper)
    {
        let snippet = source_text.get(0..end_byte).unwrap_or("");
        let fp = hash_bytes(
            7,
            &[
                snippet.as_bytes(),
                summary.as_bytes(),
                &[u8::from(dark), u8::from(high_contrast)],
                &font_bytes,
            ],
        );
        blocks.push(PreparedEditBlock {
            kind: EditBlockKind::Frontmatter,
            first_line,
            last_line,
            source_start_char,
            source_end_char,
            fingerprint: fp,
            data: PreparedEditBlockData::Frontmatter { summary },
        });
    }

    for (u16_start, u16_len, diag) in diagrams {
        let Some(span) = utf16_span_to_block_info(source_text, &mapper, u16_start, u16_len) else {
            continue;
        };
        let snippet = source_text
            .get(span.source_start_byte..span.source_end_byte)
            .unwrap_or("");
        let collapsed_key = diag.collapsed.join(",");
        let fp = hash_bytes(
            1,
            &[
                snippet.as_bytes(),
                collapsed_key.as_bytes(),
                &diag.ordinal.to_le_bytes(),
                &theme_bytes,
                &font_bytes,
                &accent_bytes,
            ],
        );
        blocks.push(PreparedEditBlock {
            kind: EditBlockKind::Mermaid,
            first_line: span.first_line,
            last_line: span.last_line,
            source_start_char: span.source_start_char,
            source_end_char: span.source_end_char,
            fingerprint: fp,
            data: PreparedEditBlockData::Mermaid {
                diagram: diag,
                source_text: Arc::clone(shared_source),
                note_path: note_path.to_string(),
                diagram_engine: Arc::clone(diagram_engine),
            },
        });
    }

    for m in prepared_math {
        if !m.block.block || m.block.latex.trim().is_empty() {
            continue;
        }
        let Some(span) = utf16_span_to_block_info(
            source_text,
            &mapper,
            m.block.source_start,
            m.block.source_length,
        ) else {
            continue;
        };
        if !span.standalone_line {
            continue;
        }
        let snippet = source_text
            .get(span.source_start_byte..span.source_end_byte)
            .unwrap_or("");
        let fp = hash_bytes(
            2,
            &[
                snippet.as_bytes(),
                m.block.latex.as_bytes(),
                &[u8::from(dark), u8::from(high_contrast)],
                &font_bytes,
            ],
        );
        blocks.push(PreparedEditBlock {
            kind: EditBlockKind::DisplayMath,
            first_line: span.first_line,
            last_line: span.last_line,
            source_start_char: span.source_start_char,
            source_end_char: span.source_end_char,
            fingerprint: fp,
            data: PreparedEditBlockData::DisplayMath { math: m.clone() },
        });
    }

    for (media_idx, item) in prepared_media.iter().enumerate() {
        let is_table = !item.block.columns.is_empty();
        let is_embed = !is_table && item.block.image_wiki && item.reason.starts_with("embed.");
        let Some(span) = utf16_span_to_block_info(
            source_text,
            &mapper,
            item.block.source_start,
            item.block.source_length,
        ) else {
            continue;
        };
        if !is_table && !span.standalone_line {
            // 同行混排正文的图片与笔记嵌入（如 `前文 ![[OtherNote]] 后文`）必须保留源码，避免吞字
            continue;
        }
        let snippet = source_text
            .get(span.source_start_byte..span.source_end_byte)
            .unwrap_or("");
        if is_embed {
            let (Some(vault_handle), Some((target, heading, alias, pre))) =
                (handle, prepared_embeds.get(&media_idx))
            else {
                continue;
            };
            let resolved = pre.info.resolved_path.as_deref().unwrap_or("");
            let heading_str = pre.info.heading.as_deref().unwrap_or("");
            let fp = hash_bytes(
                6,
                &[
                    snippet.as_bytes(),
                    pre.info.kind.as_bytes(),
                    resolved.as_bytes(),
                    pre.info.display_title.as_bytes(),
                    heading_str.as_bytes(),
                    pre.info.content.as_bytes(),
                    &theme_bytes,
                    &font_bytes,
                    &accent_bytes,
                ],
            );
            blocks.push(PreparedEditBlock {
                kind: EditBlockKind::Embed,
                first_line: span.first_line,
                last_line: span.last_line,
                source_start_char: span.source_start_char,
                source_end_char: span.source_end_char,
                fingerprint: fp,
                data: PreparedEditBlockData::Embed {
                    target: target.clone(),
                    heading: heading.clone(),
                    alias: alias.clone(),
                    note_path: note_path.to_string(),
                    vault_root: vault_root.to_string(),
                    font_size,
                    dark,
                    handle: Arc::clone(vault_handle),
                    core: Arc::clone(core),
                    diagram_engine: Arc::clone(diagram_engine),
                    math_service: Arc::clone(math_service),
                    prepared: pre.clone(),
                },
            });
            continue;
        }
        if is_table {
            let fp = hash_bytes(
                4,
                &[snippet.as_bytes(), &theme_bytes, &font_bytes, &accent_bytes],
            );
            blocks.push(PreparedEditBlock {
                kind: EditBlockKind::Table,
                first_line: span.first_line,
                last_line: span.last_line,
                source_start_char: span.source_start_char,
                source_end_char: span.source_end_char,
                fingerprint: fp,
                data: PreparedEditBlockData::Table {
                    media: item.clone(),
                },
            });
        } else {
            let img_w_bytes = item.image_width.to_bits().to_le_bytes();
            let opt_w_bytes = item.block.image_width.unwrap_or(0).to_le_bytes();
            let fp = hash_bytes(
                3,
                &[
                    snippet.as_bytes(),
                    item.block.image_path.as_bytes(),
                    item.reason.as_bytes(),
                    &img_w_bytes,
                    &opt_w_bytes,
                    &[u8::from(dark), u8::from(high_contrast)],
                ],
            );
            blocks.push(PreparedEditBlock {
                kind: EditBlockKind::Image,
                first_line: span.first_line,
                last_line: span.last_line,
                source_start_char: span.source_start_char,
                source_end_char: span.source_end_char,
                fingerprint: fp,
                data: PreparedEditBlockData::Image {
                    media: item.clone(),
                },
            });
        }
    }

    for (u16_start, u16_len, code, language) in fenced_code {
        let Some(span) = utf16_span_to_block_info(source_text, &mapper, u16_start, u16_len) else {
            continue;
        };
        let snippet = source_text
            .get(span.source_start_byte..span.source_end_byte)
            .unwrap_or("");
        let lang_str = language.as_deref().unwrap_or("");
        let fp = hash_bytes(
            5,
            &[
                snippet.as_bytes(),
                code.as_bytes(),
                lang_str.as_bytes(),
                &[u8::from(dark), u8::from(high_contrast)],
                &font_bytes,
                &accent_bytes,
            ],
        );
        blocks.push(PreparedEditBlock {
            kind: EditBlockKind::CodeBlock,
            first_line: span.first_line,
            last_line: span.last_line,
            source_start_char: span.source_start_char,
            source_end_char: span.source_end_char,
            fingerprint: fp,
            data: PreparedEditBlockData::CodeBlock { code, language },
        });
    }

    blocks.sort_by_key(|b| (b.first_line, b.last_line));
    let mut disjoint: Vec<PreparedEditBlock> = Vec::with_capacity(blocks.len());
    for blk in blocks {
        if disjoint
            .last()
            .is_some_and(|prev| blk.first_line <= prev.last_line)
        {
            continue;
        }
        disjoint.push(blk);
    }
    disjoint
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
    last_pos: Option<(i32, i32)>,
    last_size: (i32, i32),
    slot: LiveBlockSlot,
    diagram_card: Option<DiagramCard>,
    code_card: Option<CodeBlockCard>,
    code_editor: Option<InlineCodeBlockEditor>,
    embed_card: Option<EmbedCard>,
    table_card: Option<EditableTableCard>,
    #[cfg(test)]
    edit_button: gtk4::Button,
}

struct ActiveTableSession {
    block_id: u64,
    first_line: usize,
    last_line: usize,
    model: TableEditorModel,
    synced_model: TableEditorModel,
    active_row: usize,
    active_col: usize,
    context_menu_open: bool,
    model_dirty: bool,
    pending_idle_sync: bool,
    outer_sync_stack: Vec<TableEditorModel>,
    last_sync_outer_gen: u64,
}

struct ActiveCodeSession {
    block_id: u64,
    first_line: usize,
    last_line: usize,
    model: FencedCodeModel,
    synced_body: String,
    pending_idle_sync: bool,
    outer_sync_stack: Vec<String>,
    last_sync_outer_gen: u64,
}

struct BlocksState {
    enabled: bool,
    preedit_active: bool,
    active_lines: Option<(usize, usize)>,
    find_exposed: Option<(usize, usize)>,
    applied_revision: Option<u64>,
    font_size: f64,
    last_width_bucket: i32,
    last_col_w: i32,
    viewport_w: i32,
    viewport_h: i32,
    next_block_id: u64,
    blocks: Vec<ManagedBlock>,
    free_slots: Vec<LiveBlockSlot>,
    collapsed_line_tag: Option<gtk4::TextTag>,
    pad_tags: HashMap<i32, gtk4::TextTag>,
    host_callbacks: LiveBlockHostCallbacks,
    reposition_source: Option<glib::SourceId>,
    width_refresh_source: Option<glib::SourceId>,
    table_session: Option<ActiveTableSession>,
    writing_table_block_id: Option<u64>,
    table_action_bar: Option<TableFloatingActionBar>,
    active_context_menu: Option<glib::WeakRef<gtk4::Popover>>,
    context_menu_gen: u64,
    table_focus_out_source: Option<glib::SourceId>,
    table_idle_sync_source: Option<glib::SourceId>,
    table_scroll_pin_source: Option<glib::SourceId>,
    code_session: Option<ActiveCodeSession>,
    writing_code_block_id: Option<u64>,
    code_focus_out_source: Option<glib::SourceId>,
    code_idle_sync_source: Option<glib::SourceId>,
    non_self_edit_gen: u64,
}

impl Default for BlocksState {
    fn default() -> Self {
        Self {
            enabled: false,
            preedit_active: false,
            active_lines: None,
            find_exposed: None,
            applied_revision: None,
            font_size: crate::platform::typography::BASE_FONT_SIZE,
            last_width_bucket: 0,
            last_col_w: 0,
            viewport_w: 0,
            viewport_h: 0,
            next_block_id: 0,
            blocks: Vec::new(),
            free_slots: Vec::new(),
            collapsed_line_tag: None,
            pad_tags: HashMap::new(),
            host_callbacks: LiveBlockHostCallbacks::default(),
            reposition_source: None,
            width_refresh_source: None,
            table_session: None,
            writing_table_block_id: None,
            table_action_bar: None,
            active_context_menu: None,
            context_menu_gen: 0,
            table_focus_out_source: None,
            table_idle_sync_source: None,
            table_scroll_pin_source: None,
            code_session: None,
            writing_code_block_id: None,
            code_focus_out_source: None,
            code_idle_sync_source: None,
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
    }
}

struct LivePreviewBlocksInner {
    view: glib::WeakRef<gtk4::TextView>,
    buffer: glib::WeakRef<gtk4::TextBuffer>,
    scrolled: glib::WeakRef<gtk4::ScrolledWindow>,
    edit_overlay: glib::WeakRef<gtk4::Overlay>,
    live_hidden: glib::WeakRef<gtk4::TextTag>,
    live_masked: glib::WeakRef<gtk4::TextTag>,
    set_owned_ranges_cb: RefCell<Option<OwnedRangesCallback>>,
    queue_overlay_draw_cb: RefCell<Option<Rc<dyn Fn()>>>,
    on_repositioned_cb: RefCell<Option<Rc<dyn Fn()>>>,
    state: RefCell<BlocksState>,
    handlers: RefCell<BlocksHandlers>,
    repositioning: Cell<bool>,
    applying_scroll_pin: Cell<bool>,
}

impl Drop for LivePreviewBlocksInner {
    fn drop(&mut self) {
        self.handlers.borrow_mut().disconnect_all();
        *self.on_repositioned_cb.borrow_mut() = None;
        let pop_to_close = self
            .state
            .borrow_mut()
            .active_context_menu
            .take()
            .and_then(|w| w.upgrade());
        if let Some(pop) = pop_to_close {
            close_and_unparent_popover(&pop);
        }
        let mut st = self.state.borrow_mut();
        if let Some(src) = st.reposition_source.take() {
            src.remove();
        }
        if let Some(src) = st.width_refresh_source.take() {
            src.remove();
        }
        if let Some(src) = st.table_focus_out_source.take() {
            src.remove();
        }
        if let Some(src) = st.table_idle_sync_source.take() {
            src.remove();
        }
        if let Some(src) = st.table_scroll_pin_source.take() {
            src.remove();
        }
        if let Some(src) = st.code_focus_out_source.take() {
            src.remove();
        }
        if let Some(src) = st.code_idle_sync_source.take() {
            src.remove();
        }
        if let Some(bar) = st.table_action_bar.take()
            && let Some(ov) = self.edit_overlay.upgrade()
            && bar.widget().parent().is_some()
        {
            ov.remove_overlay(bar.widget());
        }
        st.table_session = None;
        st.code_session = None;
        st.writing_code_block_id = None;
        for blk in &mut st.blocks {
            if let Some(ref card) = blk.table_card {
                card.teardown();
            }
            if let Some(ref ed) = blk.code_editor {
                ed.teardown();
            }
        }
        let BlocksState {
            blocks, free_slots, ..
        } = &mut *st;
        if let Some(view) = self.view.upgrade() {
            detach_overlay_container(&view, blocks, free_slots);
        }
        blocks.clear();
        free_slots.clear();
        st.collapsed_line_tag = None;
        st.pad_tags.clear();
        st.host_callbacks = LiveBlockHostCallbacks::default();
    }
}

#[derive(Clone)]
pub struct LivePreviewBlocksController {
    inner: Rc<LivePreviewBlocksInner>,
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
    gtk4::Button,
);

impl LivePreviewBlocksController {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(LivePreviewBlocksInner {
                view: glib::WeakRef::new(),
                buffer: glib::WeakRef::new(),
                scrolled: glib::WeakRef::new(),
                edit_overlay: glib::WeakRef::new(),
                live_hidden: glib::WeakRef::new(),
                live_masked: glib::WeakRef::new(),
                set_owned_ranges_cb: RefCell::new(None),
                queue_overlay_draw_cb: RefCell::new(None),
                on_repositioned_cb: RefCell::new(None),
                state: RefCell::new(BlocksState::default()),
                handlers: RefCell::new(BlocksHandlers::default()),
                repositioning: Cell::new(false),
                applying_scroll_pin: Cell::new(false),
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
            click.connect_pressed(move |_, _, x, y| {
                let (Some(inner), Some(view)) = (weak.upgrade(), weak_view.upgrade()) else {
                    return;
                };
                let (active_table_card, active_code_editor) = {
                    let st = inner.state.borrow();
                    let table_card = st.table_session.as_ref().and_then(|sess| {
                        st.blocks
                            .iter()
                            .find(|b| b.id == sess.block_id)
                            .and_then(|b| b.table_card.clone())
                    });
                    let code_editor = st.code_session.as_ref().and_then(|sess| {
                        st.blocks
                            .iter()
                            .find(|b| b.id == sess.block_id)
                            .and_then(|b| b.code_editor.clone())
                    });
                    (table_card, code_editor)
                };
                if active_table_card.is_none() && active_code_editor.is_none() {
                    return;
                }
                let picked = view.pick(x, y, gtk4::PickFlags::DEFAULT);
                if let Some(ref card) = active_table_card {
                    let inside = picked.as_ref().is_some_and(|w| card.contains_widget(w));
                    if !inside {
                        Self::close_table_editor_inner(&inner, true, false);
                    }
                }
                if let Some(ref ed) = active_code_editor {
                    let inside = picked.as_ref().is_some_and(|w| ed.contains_widget(w));
                    if !inside {
                        Self::close_code_editor_inner(&inner, true, false);
                    }
                }
            });
            view.add_controller(click.clone());
            handlers.outside_click = Some((view.downgrade(), click));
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
                    if !inner.applying_scroll_pin.get()
                        && let Ok(mut st) = inner.state.try_borrow_mut()
                        && let Some(src) = st.table_scroll_pin_source.take()
                    {
                        src.remove();
                    }
                    Self::sync_tall_blocks_for_scroll(&inner);
                    Self::queue_floating_bar_reposition(&inner);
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
                let sess = st.table_session.as_ref()?;
                st.blocks
                    .iter()
                    .find(|b| b.id == sess.block_id && b.mounted && b.slot.is_visible())
                    .map(|b| b.slot.clone())?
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

    #[cfg(any(test, feature = "automation"))]
    pub fn is_table_editing(&self) -> bool {
        self.inner.state.borrow().table_session.is_some()
    }

    /// 提交并退出当前活动的代码块原位编辑（供测试与自动化路径调用）。
    #[cfg(any(test, feature = "automation"))]
    pub fn commit_and_close_code_editor(&self, return_focus_to_edit_view: bool) {
        Self::close_code_editor_inner(&self.inner, true, return_focus_to_edit_view);
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn is_code_editing(&self) -> bool {
        self.inner.state.borrow().code_session.is_some()
    }

    /// 是否存在任意活动块级原位编辑器（表格或代码块）。
    pub fn is_inline_editing(&self) -> bool {
        let st = self.inner.state.borrow();
        st.table_session.is_some() || st.code_session.is_some()
    }

    /// 统一提交并退出所有活动块级原位编辑器（用于切标签、切阅读态、外部对齐等生命周期节点）。
    pub fn commit_and_close_inline_editors(&self, return_focus_to_edit_view: bool) {
        Self::close_table_editor_inner(&self.inner, true, return_focus_to_edit_view);
        Self::close_code_editor_inner(&self.inner, true, return_focus_to_edit_view);
    }

    /// 静默将当前活动原位编辑器的未写回修改同步至 `edit_buffer`，严禁踢走卡内焦点或丢失光标位置
    /// （用于 `Ctrl+S` 保存、自动保存或关闭标签前刷盘）。
    pub fn flush_active_inline_editors(&self) -> bool {
        let mut flushed = false;
        if self.inner.state.borrow().table_session.is_some() {
            let _ = Self::sync_draft_into_model(&self.inner, false);
            if Self::writeback_active_table_if_changed(&self.inner) {
                flushed = true;
            }
        }
        if self.inner.state.borrow().code_session.is_some()
            && Self::writeback_active_code_if_changed(&self.inner)
        {
            flushed = true;
        }
        flushed
    }

    /// 绑定编辑宿主前置分配钩子，确保窗口缩窄/变矮时覆盖层尺寸在布局阶段同步受限于视口，杜绝 GTK 分配告警。
    pub fn bind_host(&self, host: &crate::platform::HortusEditHost) {
        let weak = Rc::downgrade(&self.inner);
        host.connect_pre_allocate(move |w, h| {
            weak.upgrade()
                .is_some_and(|inner| Self::on_host_pre_allocate(&inner, w, h))
        });
    }

    pub fn set_host_callbacks(&self, callbacks: LiveBlockHostCallbacks) {
        self.inner.state.borrow_mut().host_callbacks = callbacks;
    }

    pub fn apply_prepared_blocks(&self, payload: PreparedEditBlocksPayload) {
        let (Some(view), Some(buffer)) = (self.inner.view.upgrade(), self.inner.buffer.upgrade())
        else {
            return;
        };
        let total_lines = buffer.line_count().max(1) as usize;
        let col_w = compute_effective_column_width(&view, payload.content_width);
        let host_cbs = self.inner.state.borrow().host_callbacks.clone();
        let saved_vscroll = self
            .inner
            .scrolled
            .upgrade()
            .map(|s| s.vadjustment().value());

        // 记录活动表格与活动代码块编辑会话信息：后台刷新期间严禁销毁活动控件或抢走焦点
        let (active_table_info, active_code_info) = {
            let st = self.inner.state.borrow();
            let tbl = st.table_session.as_ref().map(|s| {
                (
                    s.block_id,
                    s.first_line,
                    s.last_line,
                    s.active_row,
                    s.active_col,
                )
            });
            let code = st
                .code_session
                .as_ref()
                .map(|s| (s.block_id, s.first_line, s.last_line));
            (tbl, code)
        };

        // 取出旧块池，按 (kind, fingerprint) 或活动编辑会话原地复用控件，避免闪烁与焦点丢失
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

        let mut next_blocks: Vec<ManagedBlock> = Vec::with_capacity(payload.blocks.len());
        let mut to_create: Vec<PreparedEditBlock> = Vec::new();
        let mut used_old = vec![false; old_blocks.len()];
        let active_old_idx = active_table_info.and_then(|(bid, _, _, _, _)| {
            old_blocks.iter().position(|b| b.id == bid)
        });
        let active_code_old_idx =
            active_code_info.and_then(|(bid, _, _)| old_blocks.iter().position(|b| b.id == bid));
        let mut active_table_matched = false;
        let mut active_code_matched = false;

        for item in payload.blocks {
            if item.first_line >= total_lines || item.last_line >= total_lines {
                continue;
            }

            // 1. 若命中正在格内编辑的活动表格：原地复用控件并仅同步非活动格的富文本/公式/链接
            if let (
                Some(a_idx),
                Some((active_bid, sess_first, sess_last, active_r, active_c)),
                PreparedEditBlockData::Table { media },
            ) = (active_old_idx, active_table_info, &item.data)
                && !used_old[a_idx]
                && item.kind == EditBlockKind::Table
                && (item.first_line == sess_first
                    || (item.first_line <= sess_last && item.last_line >= sess_first))
            {
                used_old[a_idx] = true;
                active_table_matched = true;
                let blk = &mut old_blocks[a_idx];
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
                blk.fingerprint = item.fingerprint;
                blk.dirty = false;
                blk.slot.set_target_width(col_w);
                if let Some(ref card) = blk.table_card {
                    card.set_target_width(col_w);
                    card.sync_prepared_media(media, Some((active_r, active_c)));
                }
                if let Some(ref mut sess) = self.inner.state.borrow_mut().table_session
                    && sess.block_id == active_bid
                {
                    sess.first_line = item.first_line;
                    sess.last_line = item.last_line;
                }
                continue;
            }

            // 1b. 若命中正在原位编辑的活动代码块：严格原地复用 CodeBlockCard 与内部 TextView，
            //     严禁销毁控件、严禁覆盖未提交草稿或抢走焦点/中断 IME！
            if let (Some(c_idx), Some((active_bid, sess_first, sess_last))) =
                (active_code_old_idx, active_code_info)
                && !used_old[c_idx]
                && item.kind == EditBlockKind::CodeBlock
                && (item.first_line == sess_first
                    || (item.first_line <= sess_last && item.last_line >= sess_first))
            {
                used_old[c_idx] = true;
                active_code_matched = true;
                let blk = &mut old_blocks[c_idx];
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
                blk.fingerprint = item.fingerprint;
                blk.dirty = false;
                blk.slot.set_target_width(col_w);
                if let Some(ref mut sess) = self.inner.state.borrow_mut().code_session
                    && sess.block_id == active_bid
                {
                    sess.first_line = item.first_line;
                    sess.last_line = item.last_line;
                }
                continue;
            }

            // 2. 其他未变化块：按 (kind, fingerprint) 原地复用；若行号未变，保留既有折叠/占位标签避免无谓布局失效与滚动抖动
            let reused_idx = old_blocks
                .iter()
                .enumerate()
                .find(|(idx, old)| {
                    !used_old[*idx] && old.kind == item.kind && old.fingerprint == item.fingerprint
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
                blk.slot.set_target_width(col_w);
                if let Some(ref card) = blk.table_card {
                    card.set_target_width(col_w);
                }
                continue;
            }

            to_create.push(item);
        }

        // 若活动表格或代码块因外部改动不再存在，先释放借用外卸载右键菜单再优雅收起其编辑会话
        let stale_popover = if active_table_info.is_some() && !active_table_matched {
            let mut st = self.inner.state.borrow_mut();
            if let Some(src) = st.table_focus_out_source.take() {
                src.remove();
            }
            if let Some(src) = st.table_idle_sync_source.take() {
                src.remove();
            }
            st.table_session = None;
            if let Some(ref bar) = st.table_action_bar {
                bar.set_visible(false);
            }
            st.active_context_menu.take().and_then(|w| w.upgrade())
        } else {
            None
        };
        if let Some(pop) = stale_popover {
            close_and_unparent_popover(&pop);
        }
        if active_code_info.is_some() && !active_code_matched {
            let mut st = self.inner.state.borrow_mut();
            if let Some(src) = st.code_focus_out_source.take() {
                src.remove();
            }
            if let Some(src) = st.code_idle_sync_source.take() {
                src.remove();
            }
            st.code_session = None;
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
                old.slot.clear_child();
                if old.mounted && is_child_of_view(&view, &old.slot) {
                    free_slots.push(old.slot.clone());
                }
                discarded_blocks.push(old);
            }
        }
        drop(discarded_blocks);

        // 创建新增/重建的块：优先复用已挂载的空 slot，避免无谓增殖或拆毁 GtkTextViewChild
        for item in to_create {
            let block_id = {
                let mut st = self.inner.state.borrow_mut();
                st.next_block_id = st.next_block_id.wrapping_add(1);
                st.next_block_id
            };
            let recycled = free_slots.pop();
            let (slot, diagram_card, code_card, code_editor, embed_card, table_card, _edit_button) =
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
                last_pos: None,
                last_size: (col_w, 0),
                slot,
                diagram_card,
                code_card,
                code_editor,
                embed_card,
                table_card,
                #[cfg(test)]
                edit_button: _edit_button,
            });
        }

        // 仅当整篇文档已无块，或无活动原位编辑且闲置槽位累积过多时才整体回收 GtkTextViewChild
        let can_compact = next_blocks.is_empty()
            || (free_slots.len() > 16 && !active_table_matched && !active_code_matched);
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

        if (active_table_matched || active_code_matched)
            && let Some(scroll_y) = saved_vscroll
        {
            Self::pin_outer_scroll(&self.inner, scroll_y);
            if active_table_matched {
                Self::queue_floating_bar_reposition(&self.inner);
            }
        }
    }

    pub fn clear_blocks(&self) {
        Self::close_table_editor_inner(&self.inner, false, false);
        Self::close_code_editor_inner(&self.inner, false, false);
        let Some(buffer) = self.inner.buffer.upgrade() else {
            return;
        };
        let view = self.inner.view.upgrade();
        {
            let mut st = self.inner.state.borrow_mut();
            let BlocksState {
                blocks,
                free_slots,
                collapsed_line_tag,
                pad_tags,
                ..
            } = &mut *st;
            for blk in blocks.iter_mut() {
                if let Some(ref card) = blk.table_card {
                    card.teardown();
                }
                if let Some(ref ed) = blk.code_editor {
                    ed.teardown();
                }
                if blk.folded {
                    Self::clear_block_tags_on_range_with_tags(
                        &buffer,
                        self.inner.live_hidden.upgrade().as_ref(),
                        self.inner.live_masked.upgrade().as_ref(),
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
                detach_overlay_container(v, blocks, free_slots);
            }
            st.blocks.clear();
            st.free_slots.clear();
        }
        Self::notify_owned_ranges(&self.inner, Vec::new());
    }

    pub fn schedule_reposition(&self) {
        Self::schedule_reposition_inner(&self.inner);
    }

    pub fn set_on_repositioned(&self, cb: Option<Rc<dyn Fn()>>) {
        *self.inner.on_repositioned_cb.borrow_mut() = cb;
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
            .find(|b| {
                (!folded_only || b.folded) && line >= b.first_line && line <= b.last_line
            })
            .map(|b| (b.first_line, b.last_line))
    }

    /// 主题 / 强调色 / 高对比度变化时，原地刷新已挂载编辑态代码块卡片与嵌入卡片配色。
    pub fn apply_theme(&self, ctx: ThemeContext) {
        let (code_cards, embed_cards): (Vec<CodeBlockCard>, Vec<EmbedCard>) = {
            let st = self.inner.state.borrow();
            (
                st.blocks.iter().filter_map(|b| b.code_card.clone()).collect(),
                st.blocks.iter().filter_map(|b| b.embed_card.clone()).collect(),
            )
        };
        for card in code_cards {
            card.apply_theme(ctx);
        }
        for embed in embed_cards {
            embed.apply_theme(ctx);
        }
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

    #[cfg(any(test, feature = "automation"))]
    pub fn reposition_now(&self) {
        Self::reposition_all_inner(&self.inner);
    }

    pub fn effective_column_width(&self, fallback: f64) -> f64 {
        self.inner
            .view
            .upgrade()
            .map(|v| f64::from(compute_effective_column_width(&v, fallback)))
            .unwrap_or_else(|| fallback.max(f64::from(MIN_COLUMN_WIDTH_PX)))
    }

    /// 供自动化场景直接将光标移入指定块并展开源码（按块索引）。
    #[cfg(feature = "automation")]
    pub fn enter_block_source_by_index(&self, index: usize) -> bool {
        let block_id = self.inner.state.borrow().blocks.get(index).map(|b| b.id);
        let Some(id) = block_id else {
            return false;
        };
        Self::enter_block_source_inner(&self.inner, id, None);
        true
    }

    #[cfg(test)]
    pub fn click_block_edit_button(&self, index: usize) -> bool {
        let btn = self
            .inner
            .state
            .borrow()
            .blocks
            .get(index)
            .map(|b| b.edit_button.clone());
        let Some(btn) = btn else {
            return false;
        };
        btn.emit_clicked();
        true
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
                mounted: b.mounted && b.slot.is_visible(),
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
        {
            let mut st = self.inner.state.borrow_mut();
            if let Some(src) = st.reposition_source.take() {
                src.remove();
            }
            if let Some(src) = st.width_refresh_source.take() {
                src.remove();
            }
            if let Some(src) = st.table_focus_out_source.take() {
                src.remove();
            }
            if let Some(src) = st.table_idle_sync_source.take() {
                src.remove();
            }
            if let Some(src) = st.table_scroll_pin_source.take() {
                src.remove();
            }
            if let Some(src) = st.code_focus_out_source.take() {
                src.remove();
            }
            if let Some(src) = st.code_idle_sync_source.take() {
                src.remove();
            }
            if let Some(bar) = st.table_action_bar.take() {
                bar.set_visible(false);
                if let Some(ref ov) = edit_overlay
                    && bar.widget().parent().is_some()
                {
                    ov.remove_overlay(bar.widget());
                }
            }
            st.table_session = None;
            st.writing_table_block_id = None;
            st.code_session = None;
            st.writing_code_block_id = None;
            if let Some(ref buf) = buffer {
                let start = buf.start_iter();
                let end = buf.end_iter();
                let table = buf.tag_table();
                for tag in st.pad_tags.values() {
                    buf.remove_tag(tag, &start, &end);
                    if let Some(name) = tag.name()
                        && table.lookup(name.as_str()).is_some()
                    {
                        table.remove(tag);
                    }
                }
                if let Some(tag) = st.collapsed_line_tag.take() {
                    buf.remove_tag(&tag, &start, &end);
                    if let Some(name) = tag.name()
                        && table.lookup(name.as_str()).is_some()
                    {
                        table.remove(&tag);
                    }
                }
                for blk in &st.blocks {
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
            for blk in &mut st.blocks {
                if let Some(ref card) = blk.table_card {
                    card.teardown();
                }
                if let Some(ref ed) = blk.code_editor {
                    ed.teardown();
                }
            }
            let BlocksState {
                blocks, free_slots, ..
            } = &mut *st;
            if let Some(ref v) = view {
                detach_overlay_container(v, blocks, free_slots);
            }
            for blk in blocks.iter_mut() {
                blk.slot.set_on_height_changed(None);
                blk.mounted = false;
                blk.folded = false;
            }
            blocks.clear();
            free_slots.clear();
            st.pad_tags.clear();
            st.host_callbacks = LiveBlockHostCallbacks::default();
            st.active_lines = None;
            st.find_exposed = None;
            st.enabled = false;
        }
        Self::notify_owned_ranges(&self.inner, Vec::new());
        *self.inner.set_owned_ranges_cb.borrow_mut() = None;
        *self.inner.queue_overlay_draw_cb.borrow_mut() = None;
        *self.inner.on_repositioned_cb.borrow_mut() = None;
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
                {
                    let mut st = inner.state.borrow_mut();
                    st.enabled = enabled;
                    st.preedit_active = preedit_active;
                    st.active_lines = active_lines;
                    st.find_exposed = find_exposed;
                }
                Self::reconcile_visibility_inner(inner, false);
            }
            LivePreviewBlockEvent::Refolded {
                enabled,
                preedit_active,
                active_lines,
                find_exposed,
            } => {
                {
                    let mut st = inner.state.borrow_mut();
                    st.enabled = enabled;
                    st.preedit_active = preedit_active;
                    st.active_lines = active_lines;
                    st.find_exposed = find_exposed;
                }
                Self::reconcile_visibility_inner(inner, true);
            }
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
        let view = inner.view.upgrade();
        let hidden = inner.live_hidden.upgrade();
        let masked = inner.live_masked.upgrade();
        let max_line = buffer.line_count().max(1) as usize - 1;
        let mut changed_any = false;
        let mut owned = Vec::new();
        let mut inline_self_write = false;
        let mut external_touched_active_table = false;
        let mut external_touched_active_code = false;
        let mut cards_to_deactivate: Vec<EditableTableCard> = Vec::new();
        let mut code_editors_to_deactivate: Vec<InlineCodeBlockEditor> = Vec::new();
        let mut popover_to_close: Option<gtk4::Popover> = None;
        {
            let mut st = inner.state.borrow_mut();
            let writing_table_id = st.writing_table_block_id;
            let writing_code_id = st.writing_code_block_id;
            let active_table_id = st.table_session.as_ref().map(|s| s.block_id);
            let active_code_id = st.code_session.as_ref().map(|s| s.block_id);
            let collapsed_tag = st.collapsed_line_tag.clone();
            let pad_tags = st.pad_tags.clone();
            for blk in &mut st.blocks {
                if writing_table_id == Some(blk.id) || writing_code_id == Some(blk.id) {
                    // 当前原位编辑器（表格/代码块）的原子写回：严禁标脏、严禁隐藏 slot 或闪回原始源码！
                    let new_last = ((blk.last_line as isize) + line_delta)
                        .max(blk.first_line as isize)
                        .min(max_line as isize) as usize;
                    blk.last_line = new_last;
                    inline_self_write = true;
                    changed_any = true;
                } else if edit_last < blk.first_line {
                    // 严格位于块之前：仅平移行号，保留已渲染控件不闪烁
                    let new_first = ((blk.first_line as isize) + line_delta).max(0) as usize;
                    let new_last = ((blk.last_line as isize) + line_delta).max(0) as usize;
                    blk.first_line = new_first.min(max_line);
                    blk.last_line = new_last.min(max_line).max(blk.first_line);
                    blk.last_pos = None;
                    changed_any = true;
                } else if edit_first <= blk.last_line {
                    if active_table_id == Some(blk.id) {
                        external_touched_active_table = true;
                        if let Some(ref card) = blk.table_card {
                            cards_to_deactivate.push(card.clone());
                        }
                    }
                    if active_code_id == Some(blk.id) {
                        external_touched_active_code = true;
                        if let Some(ref ed) = blk.code_editor {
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
                    if blk.mounted {
                        blk.slot.set_visible(false);
                        blk.last_pos = None;
                    }
                    changed_any = true;
                }
                if blk.folded {
                    owned.push((blk.first_line, blk.last_line));
                }
            }
            if !inline_self_write {
                st.non_self_edit_gen = st.non_self_edit_gen.wrapping_add(1);
                if let Some(ref mut sess) = st.table_session {
                    sess.outer_sync_stack.clear();
                }
                if let Some(ref mut sess) = st.code_session {
                    sess.outer_sync_stack.clear();
                }
            }
            if external_touched_active_table {
                if let Some(src) = st.table_focus_out_source.take() {
                    src.remove();
                }
                if let Some(src) = st.table_idle_sync_source.take() {
                    src.remove();
                }
                popover_to_close = st.active_context_menu.take().and_then(|w| w.upgrade());
                st.table_session = None;
                if let Some(ref bar) = st.table_action_bar {
                    bar.set_visible(false);
                }
            } else if let Some(sess_bid) = st.table_session.as_ref().map(|s| s.block_id)
                && let Some((f, l)) = st
                    .blocks
                    .iter()
                    .find(|b| b.id == sess_bid)
                    .map(|b| (b.first_line, b.last_line))
                && let Some(ref mut sess) = st.table_session
            {
                sess.first_line = f;
                sess.last_line = l;
            }
            if external_touched_active_code {
                if let Some(src) = st.code_focus_out_source.take() {
                    src.remove();
                }
                if let Some(src) = st.code_idle_sync_source.take() {
                    src.remove();
                }
                st.code_session = None;
            } else if let Some(sess_bid) = st.code_session.as_ref().map(|s| s.block_id)
                && let Some((f, l)) = st
                    .blocks
                    .iter()
                    .find(|b| b.id == sess_bid)
                    .map(|b| (b.first_line, b.last_line))
                && let Some(ref mut sess) = st.code_session
            {
                sess.first_line = f;
                sess.last_line = l;
            }
            if owned.is_empty()
                && let Some(ref v) = view
            {
                let BlocksState {
                    blocks, free_slots, ..
                } = &mut *st;
                detach_overlay_container(v, blocks, free_slots);
            }
        }
        // F01 & F02：在释放 `inner.state` 借用后再关闭右键菜单与停用子编辑器，避免同步 GTK 信号重入 panic
        if let Some(pop) = popover_to_close {
            close_and_unparent_popover(&pop);
        }
        for card in cards_to_deactivate {
            card.deactivate_cell(None);
            card.set_floating_pencil_visible(true);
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

        // 若 FindBar 命中、外层选区覆盖或停用实时预览触及当前活动原位编辑器，先提交并优雅退出再展开源码
        let (must_close_active_table, must_close_active_code) = {
            let st = inner.state.borrow();
            let total_lines = buffer.line_count().max(1) as usize;
            let has_outer_sel = buffer.has_selection();
            let tbl = st.table_session.as_ref().is_some_and(|sess| {
                let in_bounds = sess.first_line < total_lines && sess.last_line < total_lines;
                let overlaps_exposed = st
                    .find_exposed
                    .is_some_and(|(f0, f1)| f0 <= sess.last_line && f1 >= sess.first_line);
                !st.enabled || !in_bounds || overlaps_exposed
            });
            let code = st.code_session.as_ref().is_some_and(|sess| {
                let in_bounds = sess.first_line < total_lines && sess.last_line < total_lines;
                let overlaps_exposed = st
                    .find_exposed
                    .is_some_and(|(f0, f1)| f0 <= sess.last_line && f1 >= sess.first_line);
                let outer_sel_overlaps = has_outer_sel
                    && st
                        .active_lines
                        .is_some_and(|(a0, a1)| a0 <= sess.last_line && a1 >= sess.first_line);
                !st.enabled || !in_bounds || overlaps_exposed || outer_sel_overlaps
            });
            (tbl, code)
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
        let col_w = compute_effective_column_width(&view, 640.0);

        let mut owned_ranges: Vec<(usize, usize)> = Vec::new();
        let mut need_reposition = false;
        let mut any_changed = false;

        {
            let mut st = inner.state.borrow_mut();
            let enabled = st.enabled;
            let preedit = st.preedit_active;
            let active = st.active_lines;
            let exposed = st.find_exposed;
            let active_table_id = st.table_session.as_ref().map(|s| s.block_id);
            let active_code_id = st.code_session.as_ref().map(|s| s.block_id);
            let collapsed_tag = get_or_create_collapsed_line_tag(&buffer, &mut st.collapsed_line_tag);
            let pad_tags_snapshot = st.pad_tags.clone();

            for blk in &mut st.blocks {
                let in_bounds = blk.first_line < total_lines && blk.last_line < total_lines;
                let overlaps_active =
                    active.is_some_and(|(a0, a1)| a0 <= blk.last_line && a1 >= blk.first_line);
                let overlaps_exposed =
                    exposed.is_some_and(|(f0, f1)| f0 <= blk.last_line && f1 >= blk.first_line);

                let should_be_folded =
                    if active_table_id == Some(blk.id) || active_code_id == Some(blk.id) {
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
                            Self::clear_block_tags_on_range_with_tags(
                                &buffer,
                                hidden.as_ref(),
                                masked.as_ref(),
                                Some(&collapsed_tag),
                                blk.applied_pad_px.and_then(|px| pad_tags_snapshot.get(&px)),
                                blk.first_line,
                                blk.last_line,
                            );
                        }
                        if blk.folded {
                            any_changed = true;
                            need_reposition = true;
                        }
                        blk.folded = false;
                        blk.applied_pad_px = None;
                    }
                    if blk.mounted && blk.slot.is_visible() {
                        blk.slot.set_visible(false);
                        blk.last_pos = None;
                        any_changed = true;
                        need_reposition = true;
                    }
                } else {
                    let newly_folded = !blk.folded;
                    if newly_folded || force_reapply_tags {
                        Self::apply_fold_tags_on_range(
                            &buffer,
                            hidden.as_ref(),
                            masked.as_ref(),
                            &collapsed_tag,
                            blk.first_line,
                            blk.last_line,
                        );
                        blk.folded = true;
                        if newly_folded {
                            blk.applied_pad_px = None;
                        } else if let Some(px) = blk.applied_pad_px
                            && let Some(pad_tag) = pad_tags_snapshot.get(&px)
                        {
                            // 重放标签时保留已有 pad，避免出现 1 帧高度塌缩导致滚动条闪烁
                            apply_or_remove_tag_on_lines(
                                &buffer,
                                pad_tag,
                                blk.last_line,
                                blk.last_line,
                                true,
                            );
                        }
                        blk.slot.set_target_width(col_w);
                        blk.slot.set_visible(true);
                        any_changed = true;
                        need_reposition = true;
                    }
                    owned_ranges.push((blk.first_line, blk.last_line));
                }
            }
            if owned_ranges.is_empty() {
                let BlocksState {
                    blocks, free_slots, ..
                } = &mut *st;
                detach_overlay_container(&view, blocks, free_slots);
            }
        }

        owned_ranges.sort_by_key(|&(a, _)| a);
        Self::notify_owned_ranges(inner, owned_ranges);

        if need_reposition || force_reapply_tags {
            Self::reposition_all_inner(inner);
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
        let col_w = compute_effective_column_width(&view, 640.0);
        let col_x = view.left_margin().max(0);
        let vis = view.visible_rect();
        let mut active_pad_values: HashSet<i32> = HashSet::new();

        // 第 1 阶段：按列宽测量每个折叠块的真实完整自然高度，并按相邻空行实测高度精确标定上下留白与 live_block_pad_<px>
        let blank_tag = buffer.tag_table().lookup("blank_line");
        let mut measured_heights: Vec<(usize, i32, i32)> = Vec::new();
        let (max_vw, max_vh) = {
            let mut st = inner.state.borrow_mut();
            let font_size = st.font_size;
            let vw = if st.viewport_w > 0 {
                st.viewport_w
            } else {
                view.width()
            };
            let vh = if st.viewport_h > 0 {
                st.viewport_h
            } else {
                view.height().max(vis.height())
            };
            let max_vw = if vw > 0 { (vw - 2).max(1) } else { 0 };
            let max_vh = if vh > 0 { (vh - 4).max(1) } else { 0 };
            let effective_w = if max_vw > 0 { col_w.min(max_vw) } else { col_w };
            st.last_col_w = effective_w;

            let mut prev_block_end_and_bot: Option<(usize, i32)> = None;
            let desired_card_gap = crate::platform::typography::BLOCK_CARD_SPACING_PX;
            let desired_fm_below =
                crate::platform::typography::frontmatter_below_px(font_size, false);

            for idx in 0..st.blocks.len() {
                if !st.blocks[idx].folded {
                    continue;
                }
                let kind = st.blocks[idx].kind;
                let first_line = st.blocks[idx].first_line;
                let last_line = st.blocks[idx].last_line;
                if first_line >= total_lines || last_line >= total_lines {
                    continue;
                }
                st.blocks[idx]
                    .slot
                    .set_viewport_bounds(effective_w, max_vw, max_vh);
                let block_h = st.blocks[idx].slot.measure_full_height(effective_w);
                let old_pad = st.blocks[idx].applied_pad_px.unwrap_or(0);
                // 实测 first_line..=last_line 在折叠行高压缩标签下的真实垂直占用高度（扣除当前已挂的 old_pad 避免反馈震荡）
                let occupied_h = match (
                    buffer.iter_at_line(first_line as i32),
                    buffer.iter_at_line(last_line as i32),
                ) {
                    (Some(first_it), Some(last_it)) => {
                        let (y0, h0) = view.line_yrange(&first_it);
                        let (y1, h1) = view.line_yrange(&last_it);
                        let total_with_pad = (y1 + h1 - y0).max(h0).max(0);
                        (total_with_pad - old_pad).max(0)
                    }
                    _ => 20,
                };

                let (top_gap, bottom_gap) = if kind == EditBlockKind::Frontmatter {
                    let bot = if last_line + 1 >= total_lines {
                        0
                    } else if let Some(h_blank) = measure_blank_line_height(
                        &view,
                        &buffer,
                        blank_tag.as_ref(),
                        last_line + 1,
                    ) {
                        (desired_fm_below - h_blank).max(0)
                    } else {
                        desired_fm_below
                    };
                    (0, bot)
                } else {
                    let top = if first_line == 0 {
                        0
                    } else if let Some(h_blank) = measure_blank_line_height(
                        &view,
                        &buffer,
                        blank_tag.as_ref(),
                        first_line - 1,
                    ) {
                        if let Some((prev_last, prev_bot)) = prev_block_end_and_bot
                            && prev_last + 2 == first_line
                        {
                            (desired_card_gap - prev_bot - h_blank).max(0)
                        } else {
                            (desired_card_gap - h_blank).max(0)
                        }
                    } else if let Some((prev_last, prev_bot)) = prev_block_end_and_bot
                        && prev_last + 1 == first_line
                    {
                        (desired_card_gap - prev_bot).max(0)
                    } else {
                        desired_card_gap
                    };
                    let bot = if last_line + 1 >= total_lines {
                        0
                    } else if let Some(h_blank) = measure_blank_line_height(
                        &view,
                        &buffer,
                        blank_tag.as_ref(),
                        last_line + 1,
                    ) {
                        (desired_card_gap - h_blank).max(0)
                    } else {
                        desired_card_gap
                    };
                    (top, bot)
                };

                let extra_below = (block_h + top_gap + bottom_gap - occupied_h).max(0);
                let pad_px = quantize_pad_px(extra_below);
                active_pad_values.insert(pad_px);

                if st.blocks[idx].applied_pad_px != Some(pad_px) {
                    if let Some(old_px) = st.blocks[idx].applied_pad_px
                        && let Some(old_tag) = st.pad_tags.get(&old_px).cloned()
                    {
                        apply_or_remove_tag_on_lines(
                            &buffer, &old_tag, last_line, last_line, false,
                        );
                    }
                    let new_tag = get_or_create_pad_tag(&buffer, &mut st.pad_tags, pad_px);
                    apply_or_remove_tag_on_lines(&buffer, &new_tag, last_line, last_line, true);
                    st.blocks[idx].applied_pad_px = Some(pad_px);
                }
                let actual_bot = (occupied_h + pad_px - top_gap - block_h).max(bottom_gap);
                prev_block_end_and_bot = Some((last_line, actual_bot));
                st.blocks[idx].last_size = (effective_w, block_h);
                measured_heights.push((idx, block_h, top_gap));
            }
            prune_unused_pad_tags(&buffer, &mut st.pad_tags, &active_pad_values);
            (max_vw, max_vh)
        };
        let _ = max_vw;

        // 第 2 阶段：所有前置块的垂直占位已写入，再统一查询最新缓冲坐标并 add_overlay / move_overlay
        {
            let mut st = inner.state.borrow_mut();
            for (idx, block_h, top_gap) in measured_heights {
                let Some(blk) = st.blocks.get_mut(idx) else {
                    continue;
                };
                if !blk.folded || blk.first_line >= total_lines {
                    continue;
                }
                let Some(anchor_iter) = buffer.iter_at_line(blk.first_line as i32) else {
                    continue;
                };
                let (anchor_y, _) = view.line_yrange(&anchor_iter);
                let xpos = col_x;
                let block_top = (anchor_y + top_gap).max(0);
                blk.block_top = block_top;

                // 超高块（如高度超过视口的巨型树图）按当前可视窗口切片定位，确保 GtkTextViewChild 高度不超视口
                let (slot_y, child_y_off) = if max_vh > 0 && block_h > max_vh {
                    let max_y = (block_top + block_h - max_vh).max(block_top);
                    let clamped_y = vis.y().clamp(block_top, max_y);
                    (clamped_y, block_top - clamped_y)
                } else {
                    (block_top, 0)
                };
                blk.slot.set_child_y_offset(child_y_off);
                blk.slot.set_visible(true);
                if !blk.mounted || !is_child_of_view(&view, &blk.slot) {
                    view.add_overlay(&blk.slot, xpos, slot_y);
                    blk.mounted = true;
                    blk.last_pos = Some((xpos, slot_y));
                } else if blk.last_pos != Some((xpos, slot_y)) {
                    view.move_overlay(&blk.slot, xpos, slot_y);
                    blk.last_pos = Some((xpos, slot_y));
                }
            }
        }

        inner.repositioning.set(false);
        Self::queue_overlay_draw(inner);
        Self::queue_floating_bar_reposition(inner);
        let on_repositioned = inner.on_repositioned_cb.borrow().clone();
        if let Some(cb) = on_repositioned {
            cb();
        }
    }

    fn on_host_pre_allocate(inner: &Rc<LivePreviewBlocksInner>, width: i32, height: i32) -> bool {
        let side_offset = crate::platform::viewport::expected_edit_side_offset(width);
        let max_vw = (width - 2).max(1);
        let max_vh = (height - 4).max(1);
        let col_w = (width - side_offset * 2).clamp(1, max_vw);
        let (changed, any_slot_changed) = {
            let Ok(mut st) = inner.state.try_borrow_mut() else {
                return false;
            };
            let dims_changed = st.viewport_w != width || st.viewport_h != height;
            st.viewport_w = width;
            st.viewport_h = height;
            let mut slot_changed = false;
            for blk in &st.blocks {
                if blk.slot.set_viewport_bounds(col_w, max_vw, max_vh) {
                    slot_changed = true;
                }
                if let Some(ref card) = blk.table_card {
                    card.set_target_width(col_w);
                }
            }
            (
                (dims_changed || slot_changed) && !st.blocks.is_empty(),
                slot_changed,
            )
        };
        if changed {
            Self::schedule_reposition_inner(inner);
        }
        any_slot_changed
    }

    fn sync_tall_blocks_for_scroll(inner: &Rc<LivePreviewBlocksInner>) {
        if inner.repositioning.get() {
            return;
        }
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        let vis = view.visible_rect();
        let Ok(mut st) = inner.state.try_borrow_mut() else {
            return;
        };
        let vh = if st.viewport_h > 0 {
            st.viewport_h
        } else {
            view.height().max(vis.height())
        };
        let max_vh = if vh > 0 { (vh - 4).max(1) } else { 0 };
        if max_vh <= 0 {
            return;
        }
        let col_x = view.left_margin().max(0);
        for blk in &mut st.blocks {
            if !blk.folded || !blk.mounted || !is_child_of_view(&view, &blk.slot) {
                continue;
            }
            let block_h = blk.last_size.1;
            if block_h <= max_vh {
                continue;
            }
            let block_top = blk.block_top;
            let max_y = (block_top + block_h - max_vh).max(block_top);
            let slot_y = vis.y().clamp(block_top, max_y);
            blk.slot.set_child_y_offset(block_top - slot_y);
            if blk.last_pos != Some((col_x, slot_y)) {
                view.move_overlay(&blk.slot, col_x, slot_y);
                blk.last_pos = Some((col_x, slot_y));
            }
        }
    }

    fn schedule_reposition_inner(inner: &Rc<LivePreviewBlocksInner>) {
        if inner.state.borrow().reposition_source.is_some() {
            return;
        }
        let weak = Rc::downgrade(inner);
        let src = glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            inner.state.borrow_mut().reposition_source = None;
            Self::reposition_all_inner(&inner);
        });
        inner.state.borrow_mut().reposition_source = Some(src);
    }

    fn on_view_geometry_changed(inner: &Rc<LivePreviewBlocksInner>) {
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        let col_w = compute_effective_column_width(&view, 640.0);
        let new_bucket = quantize_width_bucket(f64::from(col_w));

        let (bucket_changed, needs_table_refresh, diagrams_to_relayout, embeds_to_relayout) = {
            let mut st = inner.state.borrow_mut();
            let mut diagrams = Vec::new();
            let mut embeds = Vec::new();
            let mut has_table = false;
            for blk in &st.blocks {
                blk.slot.set_target_width(col_w);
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
        if inner.state.borrow().table_session.is_some() {
            Self::close_table_editor_inner(inner, true, false);
        }
        if inner.state.borrow().code_session.is_some() {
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
        let edit_btn = gtk4::Button::builder()
            .icon_name("document-edit-symbolic")
            .tooltip_text(crate::i18n::tr(
                crate::i18n::Key::LiveBlockEditSourceTooltip,
            ))
            .build();
        edit_btn.add_css_class("flat");
        edit_btn.add_css_class("circular");
        {
            let weak = Rc::downgrade(inner);
            edit_btn.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    Self::enter_block_source_inner(&inner, block_id, None);
                }
            });
        }

        match &item.data {
            PreparedEditBlockData::Frontmatter { summary } => {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                row.add_css_class("hortus-frontmatter-bar");
                row.add_css_class("hortus-reading-view");
                row.set_hexpand(true);
                row.set_halign(gtk4::Align::Fill);
                row.set_valign(gtk4::Align::Center);

                let label = gtk4::Label::new(Some(summary));
                label.add_css_class("hortus-frontmatter-label");
                label.set_xalign(0.0);
                label.set_hexpand(true);
                label.set_single_line_mode(true);
                label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                label.set_tooltip_text(Some(summary));

                edit_btn.remove_css_class("circular");
                edit_btn.add_css_class("hortus-frontmatter-edit-btn");
                edit_btn.set_valign(gtk4::Align::Center);

                row.append(&label);
                row.append(&edit_btn);
                attach_single_click_to_edit(&row, Rc::downgrade(inner), block_id);
                let slot = wrap_slot(row.upcast_ref());
                (slot, None, None, None, None, None, edit_btn)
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
                let weak_src = Rc::downgrade(inner);
                let src_for_click = Arc::clone(source_text);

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
                    on_open_source: Rc::new(move |byte_start, _| {
                        if let Some(inner) = weak_src.upgrade() {
                            let b = (byte_start as usize).min(src_for_click.len());
                            let char_off = Utf16Mapper::new(&src_for_click).byte_to_char(b);
                            Self::enter_block_source_inner(&inner, block_id, Some(char_off));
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
                let root_widget: gtk4::Widget = if card.prepend_tool_button(&edit_btn) {
                    card.widget().clone()
                } else {
                    wrap_with_floating_edit_button(card.widget(), &edit_btn)
                };
                // 双击图表空白区进入源码编辑（保留单击折叠节点/专注/导出不冲突）
                attach_double_click_to_edit(
                    &root_widget,
                    Rc::downgrade(inner),
                    block_id,
                    &edit_btn,
                );
                root_widget.add_css_class("hortus-live-block-frame");
                let slot = wrap_slot(&root_widget);
                (slot, Some(card), None, None, None, None, edit_btn)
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
                let overlay = wrap_with_floating_edit_button(&frame, &edit_btn);
                let slot = wrap_slot(&overlay);
                (slot, None, None, None, None, None, edit_btn)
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
                let overlay = wrap_with_floating_edit_button(&frame, &edit_btn);
                let slot = wrap_slot(&overlay);
                (slot, None, None, None, None, None, edit_btn)
            }
            PreparedEditBlockData::Table { media } => {
                let weak_can = Rc::downgrade(inner);
                let weak_click = Rc::downgrade(inner);
                let weak_rclick = Rc::downgrade(inner);
                let weak_key = Rc::downgrade(inner);
                let weak_focus = Rc::downgrade(inner);
                let weak_chg = Rc::downgrade(inner);
                let weak_pre = Rc::downgrade(inner);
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
                    on_cell_preedit_ended: Rc::new(move |bid, row, col| {
                        if let Some(i) = weak_pre.upgrade() {
                            Self::handle_table_cell_preedit_ended(&i, bid, row, col);
                        }
                    }),
                    on_open_link: host_cbs.on_open_link.clone(),
                    on_open_uri: host_cbs.on_open_uri.clone(),
                };
                let card = EditableTableCard::new(block_id, media, col_w, &edit_btn, callbacks);
                let slot = wrap_slot(card.widget());
                (slot, None, None, None, None, Some(card), edit_btn)
            }
            PreparedEditBlockData::CodeBlock { code, language } => {
                let weak_src = Rc::downgrade(inner);
                let card = build_editable_code_block_card(
                    code,
                    language.clone(),
                    Rc::new(move || {
                        if let Some(inner) = weak_src.upgrade() {
                            Self::enter_block_source_inner(&inner, block_id, None);
                        }
                    }),
                );
                edit_btn.remove_css_class("circular");
                card.prepend_action_button(&edit_btn);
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
                (slot, None, Some(card), Some(editor), None, None, edit_btn)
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
                    depth: 0,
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
                edit_btn.remove_css_class("circular");
                card.append_header_action_button(&edit_btn);
                // 双击嵌入卡片空白/正文区展开 `![[...]]` 源码（保留单击标题跳转、卡片内双链与滚动透传）
                attach_double_click_to_edit(card.widget(), Rc::downgrade(inner), block_id, &edit_btn);
                card.widget().add_css_class("hortus-live-block-frame");
                let slot = wrap_slot(card.widget());
                (slot, None, None, None, Some(card), None, edit_btn)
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

    fn pin_outer_scroll(inner: &Rc<LivePreviewBlocksInner>, target_scroll: f64) {
        let Some(scrolled) = inner.scrolled.upgrade() else {
            return;
        };
        let vadj = scrolled.vadjustment();
        let max_y = (vadj.upper() - vadj.page_size()).max(0.0);
        let clamped = target_scroll.clamp(0.0, max_y);
        if (vadj.value() - clamped).abs() > 0.5 {
            inner.applying_scroll_pin.set(true);
            vadj.set_value(clamped);
            inner.applying_scroll_pin.set(false);
        }
        let mut st = inner.state.borrow_mut();
        if let Some(old) = st.table_scroll_pin_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            inner.state.borrow_mut().table_scroll_pin_source = None;
            let Some(scrolled) = inner.scrolled.upgrade() else {
                return;
            };
            let vadj = scrolled.vadjustment();
            let max_y = (vadj.upper() - vadj.page_size()).max(0.0);
            let clamped = target_scroll.clamp(0.0, max_y);
            if (vadj.value() - clamped).abs() > 0.5 {
                inner.applying_scroll_pin.set(true);
                vadj.set_value(clamped);
                inner.applying_scroll_pin.set(false);
            }
            Self::queue_floating_bar_reposition(&inner);
        });
        st.table_scroll_pin_source = Some(src);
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

    fn sync_action_bar_state(inner: &Rc<LivePreviewBlocksInner>) {
        let st = inner.state.borrow();
        let Some(ref bar) = st.table_action_bar else {
            return;
        };
        if let Some(ref sess) = st.table_session {
            bar.update_state(&sess.model, sess.active_row, sess.active_col);
            bar.set_visible(true);
        } else {
            bar.set_visible(false);
        }
        drop(st);
        Self::queue_floating_bar_reposition(inner);
    }

    fn enter_table_cell(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        if inner.state.borrow().code_session.is_some() {
            Self::close_code_editor_inner(inner, true, false);
        }
        let saved_vscroll = inner
            .scrolled
            .upgrade()
            .map(|s| s.vadjustment().value());

        let existing_bid = inner
            .state
            .borrow()
            .table_session
            .as_ref()
            .map(|s| s.block_id);
        if let Some(prev_bid) = existing_bid {
            if prev_bid == block_id {
                // 同表切格：先提交当前格改动，再乐观 0ms 切换至目标格
                Self::commit_active_cell_draft_inner(inner, true);
                let switch_info = {
                    let mut st = inner.state.borrow_mut();
                    let card = st
                        .blocks
                        .iter()
                        .find(|b| b.id == block_id)
                        .and_then(|b| b.table_card.clone());
                    let sess = st.table_session.as_mut();
                    match (card, sess) {
                        (Some(card), Some(sess)) if sess.block_id == block_id => {
                            let r = row.min(sess.model.row_count().saturating_sub(1));
                            let c = col.min(sess.model.col_count().saturating_sub(1));
                            sess.active_row = r;
                            sess.active_col = c;
                            Some((
                                card,
                                r,
                                c,
                                sess.model.cell(r, c).to_string(),
                                sess.model.alignment(c),
                            ))
                        }
                        _ => None,
                    }
                };
                if let Some((card, r, c, src, align)) = switch_info {
                    card.activate_cell(r, c, &src, align);
                    Self::sync_action_bar_state(inner);
                    if let Some(y) = saved_vscroll {
                        Self::pin_outer_scroll(inner, y);
                    }
                }
                return;
            }
            Self::close_table_editor_inner(inner, true, false);
        }

        let target = {
            let st = inner.state.borrow();
            st.blocks
                .iter()
                .find(|b| b.id == block_id && b.kind == EditBlockKind::Table)
                .and_then(|b| {
                    b.table_card
                        .clone()
                        .map(|card| (b.first_line, b.last_line, card))
                })
        };
        let Some((first_line, last_line, card)) = target else {
            return;
        };
        let Some((_, _, raw_slice)) = Self::read_buffer_line_slice(&buffer, first_line, last_line)
        else {
            return;
        };
        let Some(model) = TableEditorModel::parse(&raw_slice) else {
            return;
        };
        let r = row.min(model.row_count().saturating_sub(1));
        let c = col.min(model.col_count().saturating_sub(1));
        let src = model.cell(r, c).to_string();
        let align = model.alignment(c);
        let expand_irregular = card.row_col_counts().1 < model.col_count();
        let model_for_expand = expand_irregular.then(|| model.clone());

        {
            let mut st = inner.state.borrow_mut();
            if let Some(src_id) = st.table_idle_sync_source.take() {
                src_id.remove();
            }
            let outer_gen = st.non_self_edit_gen;
            st.table_session = Some(ActiveTableSession {
                block_id,
                first_line,
                last_line,
                synced_model: model.clone(),
                model,
                active_row: r,
                active_col: c,
                context_menu_open: false,
                model_dirty: false,
                pending_idle_sync: false,
                outer_sync_stack: Vec::new(),
                last_sync_outer_gen: outer_gen,
            });
        }
        if let Some(expanded_model) = model_for_expand {
            // F09：不规则超列 GFM 表格进入编辑时按最大列数展开网格，确保超额列可见且可导航编辑、零数据截断
            card.apply_optimistic_model(&expanded_model, Some((r, c)));
        } else {
            card.activate_cell(r, c, &src, align);
        }
        Self::sync_action_bar_state(inner);
        if let Some(y) = saved_vscroll {
            Self::pin_outer_scroll(inner, y);
        }
    }

    fn sync_draft_into_model(
        inner: &Rc<LivePreviewBlocksInner>,
        update_display_optimistic: bool,
    ) -> Option<(u64, usize, usize)> {
        let active_info = {
            let st = inner.state.borrow();
            let sess = st.table_session.as_ref()?;
            let card = st
                .blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.table_card.clone())?;
            let draft = card.current_draft();
            Some((sess.block_id, card, draft))
        }?;
        let (block_id, card, draft) = active_info;
        let (r, c, text) = draft?;
        let (changed, updated_src, align) = {
            let mut st = inner.state.borrow_mut();
            let sess = st.table_session.as_mut()?;
            if sess.block_id != block_id {
                return None;
            }
            let changed = sess.model.set_cell(r, c, &text);
            if changed {
                sess.model_dirty = true;
            }
            (
                changed,
                sess.model.cell(r, c).to_string(),
                sess.model.alignment(c),
            )
        };
        if update_display_optimistic {
            card.deactivate_cell(changed.then_some(updated_src.as_str()));
            if changed {
                card.update_cell_display_optimistic(r, c, &updated_src, align);
            }
        }
        Some((block_id, r, c))
    }

    fn commit_active_cell_draft_inner(
        inner: &Rc<LivePreviewBlocksInner>,
        update_display_optimistic: bool,
    ) -> bool {
        let _ = Self::sync_draft_into_model(inner, update_display_optimistic);
        Self::writeback_active_table_if_changed(inner)
    }

    fn writeback_active_table_if_changed(inner: &Rc<LivePreviewBlocksInner>) -> bool {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return false;
        };
        if !view.is_editable() {
            return false;
        }
        let (block_id, first_line, last_line, serialized, new_model, undo_steps) = {
            let mut st = inner.state.borrow_mut();
            let outer_gen = st.non_self_edit_gen;
            let Some(sess) = st.table_session.as_mut() else {
                return false;
            };
            if !sess.model_dirty {
                return false;
            }
            sess.model_dirty = false;
            sess.pending_idle_sync = false;
            let undo_steps = if sess.last_sync_outer_gen == outer_gen && buffer.can_undo() {
                sess.outer_sync_stack
                    .iter()
                    .rposition(|prev| prev == &sess.model)
                    .map(|idx| (idx, sess.outer_sync_stack.len() - idx))
            } else {
                None
            };
            (
                sess.block_id,
                sess.first_line,
                sess.last_line,
                sess.model.serialize(),
                sess.model.clone(),
                undo_steps,
            )
        };
        if serialized.is_empty() {
            return false;
        }
        let Some((_, _, old_slice)) =
            Self::read_buffer_line_slice(&buffer, first_line, last_line)
        else {
            return false;
        };
        if serialized == old_slice {
            if let Some(ref mut sess) = inner.state.borrow_mut().table_session
                && sess.block_id == block_id
            {
                sess.synced_model = new_model;
            }
            return false;
        }

        let saved_vscroll = inner
            .scrolled
            .upgrade()
            .map(|s| s.vadjustment().value());
        let old_line_count = last_line - first_line + 1;
        let new_line_count = serialized.bytes().filter(|&b| b == b'\n').count() + 1;
        let line_count_changed = new_line_count != old_line_count;

        let old_pad_px = {
            let mut st = inner.state.borrow_mut();
            st.writing_table_block_id = Some(block_id);
            let old_pad = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.applied_pad_px);
            if (line_count_changed || undo_steps.is_some())
                && let Some(px) = old_pad
                && let Some(tag) = st.pad_tags.get(&px).cloned()
            {
                apply_or_remove_tag_on_lines(&buffer, &tag, first_line, last_line, false);
                if let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id) {
                    blk.applied_pad_px = None;
                }
            }
            old_pad
        };

        let mut reconciled_via_undo = false;
        if let Some((truncate_idx, steps)) = undo_steps {
            for _ in 0..steps {
                if buffer.can_undo() {
                    buffer.undo();
                }
            }
            reconciled_via_undo = true;
            let new_last_line = inner
                .state
                .borrow()
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .map_or(first_line + new_line_count - 1, |b| b.last_line);
            let hidden = inner.live_hidden.upgrade();
            let masked = inner.live_masked.upgrade();
            {
                let mut st = inner.state.borrow_mut();
                st.writing_table_block_id = None;
                let outer_gen = st.non_self_edit_gen;
                if let Some(ref mut sess) = st.table_session
                    && sess.block_id == block_id
                {
                    sess.last_line = new_last_line;
                    sess.synced_model = new_model.clone();
                    sess.outer_sync_stack.truncate(truncate_idx);
                    sess.last_sync_outer_gen = outer_gen;
                }
                let collapsed_tag =
                    get_or_create_collapsed_line_tag(&buffer, &mut st.collapsed_line_tag);
                Self::apply_fold_tags_on_range(
                    &buffer,
                    hidden.as_ref(),
                    masked.as_ref(),
                    &collapsed_tag,
                    first_line,
                    new_last_line,
                );
                if let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id) {
                    blk.last_line = new_last_line;
                    blk.folded = true;
                }
            }
            Self::reposition_all_inner(inner);
            if let Some(y) = saved_vscroll {
                Self::pin_outer_scroll(inner, y);
            }
        }
        if reconciled_via_undo {
            return true;
        }

        // 原子单步原生用户动作写回：支持单步 Ctrl+Z 完整撤销与 Ctrl+Shift+Z 重做；
        // 在写入前封口 GTK4 `GtkTextHistory`（避免紧接 `redo()` 后的程序化表格改动被合并进上一撤销组）。
        seal_gtk_undo_group(&buffer);
        let Some((mut range_start, mut range_end, _)) =
            Self::read_buffer_line_slice(&buffer, first_line, last_line)
        else {
            inner.state.borrow_mut().writing_table_block_id = None;
            return false;
        };
        buffer.begin_user_action();
        buffer.delete(&mut range_start, &mut range_end);
        buffer.insert(&mut range_start, &serialized);
        buffer.end_user_action();

        let new_last_line = first_line + new_line_count - 1;
        let hidden = inner.live_hidden.upgrade();
        let masked = inner.live_masked.upgrade();
        let mut need_reposition = line_count_changed;
        {
            let mut st = inner.state.borrow_mut();
            st.writing_table_block_id = None;
            let outer_gen = st.non_self_edit_gen;
            if let Some(ref mut sess) = st.table_session
                && sess.block_id == block_id
            {
                let prev = std::mem::replace(&mut sess.synced_model, new_model);
                sess.outer_sync_stack.push(prev);
                sess.last_sync_outer_gen = outer_gen;
                sess.last_line = new_last_line;
            }
            let collapsed_tag =
                get_or_create_collapsed_line_tag(&buffer, &mut st.collapsed_line_tag);
            Self::apply_fold_tags_on_range(
                &buffer,
                hidden.as_ref(),
                masked.as_ref(),
                &collapsed_tag,
                first_line,
                new_last_line,
            );
            if !line_count_changed
                && let Some(px) = old_pad_px
                && let Some(pad_tag) = st.pad_tags.get(&px).cloned()
            {
                apply_or_remove_tag_on_lines(
                    &buffer,
                    &pad_tag,
                    new_last_line,
                    new_last_line,
                    true,
                );
            }
            let col_w = st.last_col_w.max(MIN_COLUMN_WIDTH_PX);
            if let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id) {
                blk.last_line = new_last_line;
                blk.folded = true;
                let measured_h = blk.slot.measure_full_height(col_w);
                if (measured_h - blk.last_size.1).abs() > 1 {
                    need_reposition = true;
                }
            }
        }

        if need_reposition {
            Self::reposition_all_inner(inner);
        }
        if let Some(y) = saved_vscroll {
            Self::pin_outer_scroll(inner, y);
        }
        true
    }

    fn table_has_uncommitted_draft(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) -> bool {
        let info = {
            let st = inner.state.borrow();
            let Some(sess) = st.table_session.as_ref() else {
                return false;
            };
            if sess.block_id != block_id {
                return false;
            }
            if sess.model_dirty {
                return true;
            }
            let card = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.table_card.clone());
            let expected = sess.model.cell(sess.active_row, sess.active_col).to_string();
            (card, sess.active_row, sess.active_col, expected)
        };
        let (Some(card), r, c, expected) = info else {
            return false;
        };
        let Some((dr, dc, draft)) = card.current_draft() else {
            return false;
        };
        dr == r
            && dc == c
            && crate::editor::table_editor_model::escape_cell_for_gfm(&draft) != expected
    }

    fn close_table_editor_inner(
        inner: &Rc<LivePreviewBlocksInner>,
        commit_draft: bool,
        return_focus_to_edit_view: bool,
    ) {
        if inner.state.borrow().table_session.is_none() {
            return;
        }
        let saved_vscroll = inner
            .scrolled
            .upgrade()
            .map(|s| s.vadjustment().value());

        if commit_draft {
            Self::commit_active_cell_draft_inner(inner, true);
        }

        let (card, popover_to_close) = {
            let mut st = inner.state.borrow_mut();
            if let Some(src) = st.table_focus_out_source.take() {
                src.remove();
            }
            if let Some(src) = st.table_idle_sync_source.take() {
                src.remove();
            }
            let sess = st.table_session.take();
            if let Some(ref bar) = st.table_action_bar {
                bar.set_visible(false);
            }
            let card = sess.and_then(|s| {
                st.blocks
                    .iter()
                    .find(|b| b.id == s.block_id)
                    .and_then(|b| b.table_card.clone())
            });
            let pop = st
                .active_context_menu
                .take()
                .and_then(|w| w.upgrade());
            (card, pop)
        };

        if let Some(pop) = popover_to_close {
            close_and_unparent_popover(&pop);
        }
        if let Some(card) = card {
            card.deactivate_cell(None);
            card.set_floating_pencil_visible(true);
        }

        if return_focus_to_edit_view
            && let Some(view) = inner.view.upgrade()
        {
            view.grab_focus();
            if let Some(y) = saved_vscroll {
                Self::pin_outer_scroll(inner, y);
            }
        }
    }

    fn place_cursor_outside_table(
        inner: &Rc<LivePreviewBlocksInner>,
        above: bool,
        first_line: usize,
        last_line: usize,
    ) {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        let total_lines = buffer.line_count().max(1) as usize;
        if above {
            if first_line > 0
                && let Some(mut it) = buffer.iter_at_line((first_line - 1) as i32)
            {
                if !it.ends_line() {
                    let _ = it.forward_to_line_end();
                }
                buffer.place_cursor(&it);
            }
        } else if last_line + 1 < total_lines
            && let Some(it) = buffer.iter_at_line((last_line + 1) as i32)
        {
            buffer.place_cursor(&it);
        }
        view.grab_focus();
    }

    fn handle_table_cell_key(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
        action: TableCellKeyAction,
    ) -> bool {
        let saved_vscroll = inner
            .scrolled
            .upgrade()
            .map(|s| s.vadjustment().value());

        match action {
            TableCellKeyAction::Escape => {
                Self::close_table_editor_inner(inner, true, true);
                true
            }
            TableCellKeyAction::UndoExternal => {
                if Self::table_has_uncommitted_draft(inner, block_id) {
                    let _ = Self::sync_draft_into_model(inner, false);
                    let _ = Self::writeback_active_table_if_changed(inner);
                }
                Self::close_table_editor_inner(inner, false, true);
                if let Some(buffer) = inner.buffer.upgrade()
                    && buffer.can_undo()
                {
                    buffer.undo();
                }
                true
            }
            TableCellKeyAction::RedoExternal => {
                // F06：存在未提交本地草稿或外层不可重做时直接吞掉快捷键，保留编辑态与草稿
                let has_draft = Self::table_has_uncommitted_draft(inner, block_id);
                let can_redo = inner.buffer.upgrade().is_some_and(|b| b.can_redo());
                if has_draft || !can_redo {
                    return true;
                }
                Self::close_table_editor_inner(inner, false, true);
                if let Some(buffer) = inner.buffer.upgrade()
                    && buffer.can_redo()
                {
                    buffer.redo();
                }
                true
            }
            TableCellKeyAction::TabForward => {
                let _ = Self::sync_draft_into_model(inner, false);
                let (is_last_cell, rows, cols) = {
                    let st = inner.state.borrow();
                    let Some(sess) = st.table_session.as_ref() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    let rows = sess.model.row_count();
                    let cols = sess.model.col_count();
                    (row + 1 >= rows && col + 1 >= cols, rows, cols)
                };
                if is_last_cell {
                    // 末行末格按 Tab：自动在底部新增空数据行并聚焦新行第 0 列
                    let rebuilt = {
                        let mut st = inner.state.borrow_mut();
                        let card = st
                            .blocks
                            .iter()
                            .find(|b| b.id == block_id)
                            .and_then(|b| b.table_card.clone());
                        let sess = st.table_session.as_mut();
                        match (card, sess) {
                            (Some(card), Some(sess)) if sess.block_id == block_id => {
                                if let Some((nr, _)) = sess.model.insert_row_below(row, col) {
                                    sess.active_row = nr;
                                    sess.active_col = 0;
                                    sess.model_dirty = true;
                                    Some((card, sess.model.clone(), nr))
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        }
                    };
                    if let Some((card, model, nr)) = rebuilt {
                        card.apply_optimistic_model(&model, Some((nr, 0)));
                        Self::writeback_active_table_if_changed(inner);
                        Self::sync_action_bar_state(inner);
                        if let Some(y) = saved_vscroll {
                            Self::pin_outer_scroll(inner, y);
                        }
                    }
                    return true;
                }
                let (nr, nc) = if col + 1 < cols {
                    (row, col + 1)
                } else {
                    ((row + 1).min(rows.saturating_sub(1)), 0)
                };
                Self::switch_active_table_cell_after_sync(inner, block_id, nr, nc, saved_vscroll);
                true
            }
            TableCellKeyAction::TabBackward => {
                let _ = Self::sync_draft_into_model(inner, false);
                let cols = {
                    let st = inner.state.borrow();
                    let Some(sess) = st.table_session.as_ref() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    sess.model.col_count()
                };
                let (pr, pc) = if col > 0 {
                    (row, col - 1)
                } else if row > 0 {
                    (row - 1, cols.saturating_sub(1))
                } else {
                    (0, 0)
                };
                if (pr, pc) == (row, col) {
                    Self::writeback_active_table_if_changed(inner);
                    return true;
                }
                Self::switch_active_table_cell_after_sync(inner, block_id, pr, pc, saved_vscroll);
                true
            }
            TableCellKeyAction::ReturnNextRow | TableCellKeyAction::DownEdge => {
                let _ = Self::sync_draft_into_model(inner, false);
                let (rows, first_line, last_line) = {
                    let st = inner.state.borrow();
                    let Some(sess) = st.table_session.as_ref() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    (sess.model.row_count(), sess.first_line, sess.last_line)
                };
                if row + 1 < rows {
                    Self::switch_active_table_cell_after_sync(
                        inner,
                        block_id,
                        row + 1,
                        col,
                        saved_vscroll,
                    );
                } else {
                    Self::writeback_active_table_if_changed(inner);
                    let final_last = inner
                        .state
                        .borrow()
                        .table_session
                        .as_ref()
                        .map_or(last_line, |s| s.last_line);
                    Self::close_table_editor_inner(inner, false, false);
                    Self::place_cursor_outside_table(inner, false, first_line, final_last);
                }
                true
            }
            TableCellKeyAction::UpEdge => {
                let _ = Self::sync_draft_into_model(inner, false);
                let (first_line, last_line) = {
                    let st = inner.state.borrow();
                    let Some(sess) = st.table_session.as_ref() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    (sess.first_line, sess.last_line)
                };
                if row > 0 {
                    Self::switch_active_table_cell_after_sync(
                        inner,
                        block_id,
                        row - 1,
                        col,
                        saved_vscroll,
                    );
                } else {
                    Self::writeback_active_table_if_changed(inner);
                    Self::close_table_editor_inner(inner, false, false);
                    Self::place_cursor_outside_table(inner, true, first_line, last_line);
                }
                true
            }
        }
    }

    fn switch_active_table_cell_after_sync(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        next_row: usize,
        next_col: usize,
        saved_vscroll: Option<f64>,
    ) {
        let prev_and_next = {
            let mut st = inner.state.borrow_mut();
            if let Some(src) = st.table_idle_sync_source.take() {
                src.remove();
            }
            let card = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.table_card.clone());
            let sess = st.table_session.as_mut();
            match (card, sess) {
                (Some(card), Some(sess)) if sess.block_id == block_id => {
                    let pr = sess.active_row;
                    let pc = sess.active_col;
                    let prev_src = sess.model.cell(pr, pc).to_string();
                    let prev_align = sess.model.alignment(pc);
                    let nr = next_row.min(sess.model.row_count().saturating_sub(1));
                    let nc = next_col.min(sess.model.col_count().saturating_sub(1));
                    sess.active_row = nr;
                    sess.active_col = nc;
                    sess.pending_idle_sync = false;
                    let next_src = sess.model.cell(nr, nc).to_string();
                    let next_align = sess.model.alignment(nc);
                    Some((card, pr, pc, prev_src, prev_align, nr, nc, next_src, next_align))
                }
                _ => None,
            }
        };
        let Some((card, pr, pc, prev_src, prev_align, nr, nc, next_src, next_align)) =
            prev_and_next
        else {
            return;
        };
        // 先 0ms 乐观切格与刷新旧格显示，再执行原子写回，避免切格等待后台
        card.deactivate_cell(Some(&prev_src));
        card.update_cell_display_optimistic(pr, pc, &prev_src, prev_align);
        card.activate_cell(nr, nc, &next_src, next_align);
        Self::writeback_active_table_if_changed(inner);
        Self::sync_action_bar_state(inner);
        if let Some(y) = saved_vscroll {
            Self::pin_outer_scroll(inner, y);
        }
    }

    fn handle_table_action(inner: &Rc<LivePreviewBlocksInner>, action: TableAction) {
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        if inner.state.borrow().code_session.is_some() {
            Self::close_code_editor_inner(inner, true, false);
        }
        let saved_vscroll = inner
            .scrolled
            .upgrade()
            .map(|s| s.vadjustment().value());

        let Some(block_id) = inner
            .state
            .borrow()
            .table_session
            .as_ref()
            .map(|s| s.block_id)
        else {
            return;
        };

        if action == TableAction::EditSource {
            Self::close_table_editor_inner(inner, true, false);
            Self::enter_block_source_inner(inner, block_id, None);
            return;
        }

        // 先把活动格草稿合入内存模型，使“草稿 + 结构操作”合并为单步原子撤销动作
        let _ = Self::sync_draft_into_model(inner, false);

        let applied = {
            let mut st = inner.state.borrow_mut();
            let card = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.table_card.clone());
            let sess = st.table_session.as_mut();
            match (card, sess) {
                (Some(card), Some(sess)) if sess.block_id == block_id => {
                    let (r, c) = (sess.active_row, sess.active_col);
                    let next_pos = match action {
                        TableAction::InsertRowAbove => sess.model.insert_row_above(r, c),
                        TableAction::InsertRowBelow => sess.model.insert_row_below(r, c),
                        TableAction::DeleteRow => sess.model.delete_row(r, c),
                        TableAction::InsertColLeft => sess.model.insert_col_left(r, c),
                        TableAction::InsertColRight => sess.model.insert_col_right(r, c),
                        TableAction::DeleteCol => sess.model.delete_col(r, c),
                        TableAction::Align(align) => {
                            sess.model.set_col_alignment(c, align).then_some((r, c))
                        }
                        TableAction::EditSource => None,
                    };
                    if let Some((nr, nc)) = next_pos {
                        sess.active_row = nr;
                        sess.active_col = nc;
                        sess.model_dirty = true;
                        Some((card, sess.model.clone(), nr, nc))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };

        if let Some((card, model, nr, nc)) = applied {
            card.apply_optimistic_model(&model, Some((nr, nc)));
            Self::writeback_active_table_if_changed(inner);
            Self::sync_action_bar_state(inner);
            if let Some(y) = saved_vscroll {
                Self::pin_outer_scroll(inner, y);
            }
        }
    }

    fn handle_table_cell_right_clicked(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
        anchor: gtk4::Widget,
        x: f64,
        y: f64,
    ) {
        let Some(view) = inner.view.upgrade() else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        Self::enter_table_cell(inner, block_id, row, col);
        // F02：先取出旧菜单并在释放 `inner.state` 借用后再 popdown/unparent，防止 GTK4 同步 `closed` 信号重入 panic
        let prev_popover = inner
            .state
            .borrow_mut()
            .active_context_menu
            .take()
            .and_then(|w| w.upgrade());
        if let Some(prev) = prev_popover {
            close_and_unparent_popover(&prev);
        }
        let (model, r, c, menu_gen) = {
            let mut st = inner.state.borrow_mut();
            st.context_menu_gen = st.context_menu_gen.wrapping_add(1);
            let menu_gen = st.context_menu_gen;
            let Some(ref mut sess) = st.table_session else {
                return;
            };
            sess.context_menu_open = true;
            (
                sess.model.clone(),
                sess.active_row,
                sess.active_col,
                menu_gen,
            )
        };
        let weak_act = Rc::downgrade(inner);
        let weak_closed = Rc::downgrade(inner);
        let pop = show_table_context_menu(
            &anchor,
            x,
            y,
            &model,
            r,
            c,
            Rc::new(move |action| {
                if let Some(inner) = weak_act.upgrade() {
                    Self::handle_table_action(&inner, action);
                }
            }),
            Rc::new(move || {
                let clear_if_matching = |inner: &Rc<LivePreviewBlocksInner>| {
                    if let Ok(mut st) = inner.state.try_borrow_mut() {
                        if st.context_menu_gen == menu_gen {
                            if let Some(ref mut sess) = st.table_session {
                                sess.context_menu_open = false;
                            }
                            st.active_context_menu = None;
                        }
                        return true;
                    }
                    false
                };
                if let Some(inner) = weak_closed.upgrade()
                    && !clear_if_matching(&inner)
                {
                    let weak_idle = Rc::downgrade(&inner);
                    glib::idle_add_local_once(move || {
                        if let Some(inner) = weak_idle.upgrade() {
                            let mut st = inner.state.borrow_mut();
                            if st.context_menu_gen == menu_gen {
                                if let Some(ref mut sess) = st.table_session {
                                    sess.context_menu_open = false;
                                }
                                st.active_context_menu = None;
                            }
                        }
                    });
                }
            }),
        );
        {
            let mut st = inner.state.borrow_mut();
            if st.context_menu_gen == menu_gen {
                st.active_context_menu = Some(pop.downgrade());
            }
        }
    }

    fn handle_table_cell_content_changed(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        let matches_session = {
            let st = inner.state.borrow();
            st.table_session.as_ref().is_some_and(|s| {
                s.block_id == block_id && s.active_row == row && s.active_col == col
            })
        };
        if matches_session {
            Self::schedule_table_idle_sync(inner, block_id, row, col);
        }
    }

    fn schedule_table_idle_sync(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        let mut st = inner.state.borrow_mut();
        if let Some(old) = st.table_idle_sync_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::timeout_add_local_once(
            Duration::from_millis(CODE_IDLE_SYNC_DEBOUNCE_MS),
            move || {
                let Some(inner) = weak.upgrade() else { return };
                let can_flush = {
                    let mut st = inner.state.borrow_mut();
                    st.table_idle_sync_source = None;
                    let preedit = st
                        .blocks
                        .iter()
                        .find(|b| b.id == block_id)
                        .and_then(|b| b.table_card.as_ref())
                        .is_some_and(EditableTableCard::is_preedit_active);
                    let Some(sess) = st.table_session.as_mut() else {
                        return;
                    };
                    if sess.block_id != block_id
                        || sess.active_row != row
                        || sess.active_col != col
                    {
                        return;
                    }
                    if preedit {
                        sess.pending_idle_sync = true;
                        false
                    } else {
                        sess.pending_idle_sync = false;
                        true
                    }
                };
                if can_flush {
                    let _ = Self::sync_draft_into_model(&inner, false);
                    let _ = Self::writeback_active_table_if_changed(&inner);
                }
            },
        );
        st.table_idle_sync_source = Some(src);
    }

    fn handle_table_cell_preedit_ended(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        let should_reschedule = {
            let mut st = inner.state.borrow_mut();
            let Some(sess) = st.table_session.as_mut() else {
                return;
            };
            if sess.block_id != block_id || sess.active_row != row || sess.active_col != col {
                return;
            }
            let had_pending = std::mem::take(&mut sess.pending_idle_sync);
            had_pending || st.table_idle_sync_source.is_none()
        };
        if should_reschedule && Self::table_has_uncommitted_draft(inner, block_id) {
            Self::schedule_table_idle_sync(inner, block_id, row, col);
        }
    }

    fn handle_table_cell_focus_out(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        row: usize,
        col: usize,
    ) {
        let mut st = inner.state.borrow_mut();
        if let Some(old) = st.table_focus_out_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            let should_close = {
                let mut st = inner.state.borrow_mut();
                st.table_focus_out_source = None;
                let Some(sess) = st.table_session.as_ref() else {
                    return;
                };
                if sess.block_id != block_id
                    || sess.active_row != row
                    || sess.active_col != col
                    || sess.context_menu_open
                {
                    return;
                }
                let card = st
                    .blocks
                    .iter()
                    .find(|b| b.id == block_id)
                    .and_then(|b| b.table_card.clone());
                let bar = st.table_action_bar.clone();
                let focus_widget = inner
                    .view
                    .upgrade()
                    .and_then(|v| v.root())
                    .and_then(|r| r.focus());
                let inside_table = focus_widget
                    .as_ref()
                    .is_some_and(|w| card.as_ref().is_some_and(|c| c.contains_widget(w)));
                let inside_bar = focus_widget
                    .as_ref()
                    .is_some_and(|w| bar.as_ref().is_some_and(|b| b.contains_widget(w)));
                let inside_popover = focus_widget
                    .as_ref()
                    .is_some_and(|w| w.ancestor(gtk4::Popover::static_type()).is_some());
                !(inside_table || inside_bar || inside_popover)
            };
            if should_close {
                Self::close_table_editor_inner(&inner, true, false);
            }
        });
        st.table_focus_out_source = Some(src);
    }

    /// 供自动化场景与测试直接按表索引进入指定单元格的格内编辑。
    #[cfg(any(test, feature = "automation"))]
    pub fn activate_table_cell_by_table_index(
        &self,
        table_index: usize,
        row: usize,
        col: usize,
    ) -> bool {
        let block_id = self
            .inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter(|b| b.kind == EditBlockKind::Table)
            .nth(table_index)
            .map(|b| b.id);
        let Some(bid) = block_id else {
            return false;
        };
        Self::enter_table_cell(&self.inner, bid, row, col);
        self.is_table_editing()
    }

    /// 供自动化场景与测试触发当前活动表格的结构/对齐/源码操作。
    #[cfg(any(test, feature = "automation"))]
    pub fn trigger_table_action(&self, action: TableAction) {
        Self::handle_table_action(&self.inner, action);
    }

    #[cfg(test)]
    pub fn active_table_cell(&self) -> Option<(usize, usize)> {
        self.inner
            .state
            .borrow()
            .table_session
            .as_ref()
            .map(|s| (s.active_row, s.active_col))
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn active_table_text_view(&self) -> Option<gtk4::TextView> {
        let st = self.inner.state.borrow();
        let sess = st.table_session.as_ref()?;
        st.blocks
            .iter()
            .find(|b| b.id == sess.block_id)
            .and_then(|b| b.table_card.as_ref())
            .and_then(EditableTableCard::active_text_view)
    }

    #[cfg(test)]
    pub fn active_table_card(&self) -> Option<EditableTableCard> {
        let st = self.inner.state.borrow();
        let sess = st.table_session.as_ref()?;
        st.blocks
            .iter()
            .find(|b| b.id == sess.block_id)
            .and_then(|b| b.table_card.clone())
    }

    #[cfg(test)]
    pub fn table_action_bar(&self) -> Option<TableFloatingActionBar> {
        self.inner.state.borrow().table_action_bar.clone()
    }

    #[cfg(test)]
    pub fn dispatch_table_key_for_test(&self, action: TableCellKeyAction) -> bool {
        let info = {
            let st = self.inner.state.borrow();
            let Some(sess) = st.table_session.as_ref() else {
                return false;
            };
            let preedit = st
                .blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.table_card.as_ref())
                .is_some_and(EditableTableCard::is_preedit_active);
            (sess.block_id, sess.active_row, sess.active_col, preedit)
        };
        if info.3 {
            return false;
        }
        Self::handle_table_cell_key(&self.inner, info.0, info.1, info.2, action)
    }

    #[cfg(test)]
    pub fn open_table_context_menu_for_test(
        &self,
        table_index: usize,
        row: usize,
        col: usize,
    ) -> Option<gtk4::Popover> {
        let info = {
            let st = self.inner.state.borrow();
            st.blocks
                .iter()
                .filter(|b| b.kind == EditBlockKind::Table)
                .nth(table_index)
                .and_then(|b| b.table_card.clone().map(|c| (b.id, c)))
        }?;
        let anchor: gtk4::Widget = info.1.grid_widget().clone().upcast();
        Self::handle_table_cell_right_clicked(&self.inner, info.0, row, col, anchor, 12.0, 12.0);
        self.inner
            .state
            .borrow()
            .active_context_menu
            .as_ref()
            .and_then(glib::WeakRef::upgrade)
    }

    fn enter_code_block(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        cursor_char_offset: Option<i32>,
    ) {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return;
        };
        if !view.is_editable() {
            return;
        }
        let saved_vscroll = inner
            .scrolled
            .upgrade()
            .map(|s| s.vadjustment().value());

        if inner.state.borrow().table_session.is_some() {
            Self::close_table_editor_inner(inner, true, false);
        }
        let existing_bid = inner
            .state
            .borrow()
            .code_session
            .as_ref()
            .map(|s| s.block_id);
        if let Some(prev_bid) = existing_bid {
            if prev_bid == block_id {
                let editor = inner
                    .state
                    .borrow()
                    .blocks
                    .iter()
                    .find(|b| b.id == block_id)
                    .and_then(|b| b.code_editor.clone());
                if let Some(ed) = editor {
                    ed.activate(cursor_char_offset);
                    if let Some(y) = saved_vscroll {
                        Self::pin_outer_scroll(inner, y);
                    }
                }
                return;
            }
            Self::close_code_editor_inner(inner, true, false);
        }

        let target = {
            let st = inner.state.borrow();
            st.blocks
                .iter()
                .find(|b| b.id == block_id && b.kind == EditBlockKind::CodeBlock)
                .and_then(|b| {
                    b.code_editor
                        .clone()
                        .map(|ed| (b.first_line, b.last_line, ed))
                })
        };
        let Some((first_line, last_line, editor)) = target else {
            return;
        };
        let Some((_, _, raw_slice)) = Self::read_buffer_line_slice(&buffer, first_line, last_line)
        else {
            return;
        };
        let Some(model) = FencedCodeModel::parse(&raw_slice) else {
            return;
        };
        let synced_body = editor.current_code();

        {
            let mut st = inner.state.borrow_mut();
            if let Some(src) = st.code_focus_out_source.take() {
                src.remove();
            }
            if let Some(src) = st.code_idle_sync_source.take() {
                src.remove();
            }
            let outer_gen = st.non_self_edit_gen;
            st.code_session = Some(ActiveCodeSession {
                block_id,
                first_line,
                last_line,
                model,
                synced_body,
                pending_idle_sync: false,
                outer_sync_stack: Vec::new(),
                last_sync_outer_gen: outer_gen,
            });
        }
        editor.activate(cursor_char_offset);
        if let Some(y) = saved_vscroll {
            Self::pin_outer_scroll(inner, y);
        }
    }

    fn writeback_active_code_if_changed(inner: &Rc<LivePreviewBlocksInner>) -> bool {
        let (Some(view), Some(buffer)) = (inner.view.upgrade(), inner.buffer.upgrade()) else {
            return false;
        };
        if !view.is_editable() {
            return false;
        }
        let draft_info = {
            let st = inner.state.borrow();
            let Some(sess) = st.code_session.as_ref() else {
                return false;
            };
            let Some(ed) = st
                .blocks
                .iter()
                .find(|b| b.id == sess.block_id)
                .and_then(|b| b.code_editor.clone())
            else {
                return false;
            };
            let current = ed.current_code();
            if current == sess.synced_body {
                return false;
            }
            (sess.block_id, sess.first_line, sess.last_line, current)
        };
        let (block_id, first_line, last_line, new_body) = draft_info;

        let (serialized, undo_steps) = {
            let mut st = inner.state.borrow_mut();
            let outer_gen = st.non_self_edit_gen;
            let Some(sess) = st.code_session.as_mut() else {
                return false;
            };
            if sess.block_id != block_id {
                return false;
            }
            sess.pending_idle_sync = false;
            let undo_steps = if sess.last_sync_outer_gen == outer_gen && buffer.can_undo() {
                sess.outer_sync_stack
                    .iter()
                    .rposition(|prev| prev == &new_body)
                    .map(|idx| (idx, sess.outer_sync_stack.len() - idx))
            } else {
                None
            };
            let _ = sess.model.set_body(&new_body);
            (sess.model.serialize(), undo_steps)
        };
        if serialized.is_empty() {
            return false;
        }
        let Some((_, _, old_slice)) =
            Self::read_buffer_line_slice(&buffer, first_line, last_line)
        else {
            return false;
        };
        if serialized == old_slice {
            if let Some(ref mut sess) = inner.state.borrow_mut().code_session
                && sess.block_id == block_id
            {
                sess.synced_body = new_body;
            }
            return false;
        }

        let saved_vscroll = inner
            .scrolled
            .upgrade()
            .map(|s| s.vadjustment().value());
        let old_line_count = last_line - first_line + 1;
        let new_line_count = serialized.bytes().filter(|&b| b == b'\n').count() + 1;
        let line_count_changed = new_line_count != old_line_count;

        let old_pad_px = {
            let mut st = inner.state.borrow_mut();
            st.writing_code_block_id = Some(block_id);
            let old_pad = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.applied_pad_px);
            if (line_count_changed || undo_steps.is_some())
                && let Some(px) = old_pad
                && let Some(tag) = st.pad_tags.get(&px).cloned()
            {
                apply_or_remove_tag_on_lines(&buffer, &tag, first_line, last_line, false);
                if let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id) {
                    blk.applied_pad_px = None;
                }
            }
            old_pad
        };

        // F06：若本地 Ctrl+Z 退回到 code_idle_sync 之前的已同步状态，通过撤销外层对应步数回退，
        // 避免把旧文本当作一笔新编辑重复压入外层撤销栈。
        if let Some((truncate_idx, steps)) = undo_steps {
            for _ in 0..steps {
                if buffer.can_undo() {
                    buffer.undo();
                }
            }
            let new_last_line = inner
                .state
                .borrow()
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .map_or(first_line + new_line_count - 1, |b| b.last_line);
            let hidden = inner.live_hidden.upgrade();
            let masked = inner.live_masked.upgrade();
            {
                let mut st = inner.state.borrow_mut();
                st.writing_code_block_id = None;
                let outer_gen = st.non_self_edit_gen;
                if let Some(ref mut sess) = st.code_session
                    && sess.block_id == block_id
                {
                    sess.last_line = new_last_line;
                    sess.synced_body = new_body;
                    sess.outer_sync_stack.truncate(truncate_idx);
                    sess.last_sync_outer_gen = outer_gen;
                }
                let collapsed_tag =
                    get_or_create_collapsed_line_tag(&buffer, &mut st.collapsed_line_tag);
                Self::apply_fold_tags_on_range(
                    &buffer,
                    hidden.as_ref(),
                    masked.as_ref(),
                    &collapsed_tag,
                    first_line,
                    new_last_line,
                );
                if let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id) {
                    blk.last_line = new_last_line;
                    blk.folded = true;
                }
            }
            Self::reposition_all_inner(inner);
            if let Some(y) = saved_vscroll {
                Self::pin_outer_scroll(inner, y);
            }
            return true;
        }

        seal_gtk_undo_group(&buffer);
        let Some((mut range_start, mut range_end, _)) =
            Self::read_buffer_line_slice(&buffer, first_line, last_line)
        else {
            inner.state.borrow_mut().writing_code_block_id = None;
            return false;
        };
        buffer.begin_user_action();
        buffer.delete(&mut range_start, &mut range_end);
        buffer.insert(&mut range_start, &serialized);
        buffer.end_user_action();

        let new_last_line = first_line + new_line_count - 1;
        let hidden = inner.live_hidden.upgrade();
        let masked = inner.live_masked.upgrade();
        let mut need_reposition = line_count_changed;
        {
            let mut st = inner.state.borrow_mut();
            st.writing_code_block_id = None;
            let outer_gen = st.non_self_edit_gen;
            if let Some(ref mut sess) = st.code_session
                && sess.block_id == block_id
            {
                let prev = std::mem::replace(&mut sess.synced_body, new_body);
                sess.outer_sync_stack.push(prev);
                sess.last_sync_outer_gen = outer_gen;
                sess.last_line = new_last_line;
            }
            let collapsed_tag =
                get_or_create_collapsed_line_tag(&buffer, &mut st.collapsed_line_tag);
            Self::apply_fold_tags_on_range(
                &buffer,
                hidden.as_ref(),
                masked.as_ref(),
                &collapsed_tag,
                first_line,
                new_last_line,
            );
            if !line_count_changed
                && let Some(px) = old_pad_px
                && let Some(pad_tag) = st.pad_tags.get(&px).cloned()
            {
                apply_or_remove_tag_on_lines(
                    &buffer,
                    &pad_tag,
                    new_last_line,
                    new_last_line,
                    true,
                );
            }
            let col_w = st.last_col_w.max(MIN_COLUMN_WIDTH_PX);
            if let Some(blk) = st.blocks.iter_mut().find(|b| b.id == block_id) {
                blk.last_line = new_last_line;
                blk.folded = true;
                let measured_h = blk.slot.measure_full_height(col_w);
                if (measured_h - blk.last_size.1).abs() > 1 {
                    need_reposition = true;
                }
            }
        }

        if need_reposition {
            Self::reposition_all_inner(inner);
        }
        if let Some(y) = saved_vscroll {
            Self::pin_outer_scroll(inner, y);
        }
        true
    }

    fn code_has_uncommitted_draft(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) -> bool {
        let info = {
            let st = inner.state.borrow();
            let Some(sess) = st.code_session.as_ref() else {
                return false;
            };
            if sess.block_id != block_id {
                return false;
            }
            let ed = st
                .blocks
                .iter()
                .find(|b| b.id == block_id)
                .and_then(|b| b.code_editor.clone());
            (ed, sess.synced_body.clone())
        };
        let (Some(ed), synced) = info else {
            return false;
        };
        ed.current_code() != synced
    }

    fn close_code_editor_inner(
        inner: &Rc<LivePreviewBlocksInner>,
        commit_draft: bool,
        return_focus_to_edit_view: bool,
    ) {
        if inner.state.borrow().code_session.is_none() {
            return;
        }
        let saved_vscroll = inner
            .scrolled
            .upgrade()
            .map(|s| s.vadjustment().value());

        if commit_draft {
            Self::writeback_active_code_if_changed(inner);
        }

        let editor_and_synced = {
            let mut st = inner.state.borrow_mut();
            if let Some(src) = st.code_focus_out_source.take() {
                src.remove();
            }
            if let Some(src) = st.code_idle_sync_source.take() {
                src.remove();
            }
            let sess = st.code_session.take();
            sess.and_then(|s| {
                st.blocks
                    .iter()
                    .find(|b| b.id == s.block_id)
                    .and_then(|b| b.code_editor.clone())
                    .map(|ed| (ed, s.synced_body))
            })
        };

        if let Some((ed, synced_body)) = editor_and_synced {
            ed.deactivate();
            // F06：丢弃本地未提交改动时将卡片文本复位回已同步正文并重刷高亮，防止视觉与底层源码分裂
            if !commit_draft && ed.current_code() != synced_body {
                ed.reset_code_and_rehighlight(&synced_body);
            }
        }

        if return_focus_to_edit_view
            && let Some(view) = inner.view.upgrade()
        {
            view.grab_focus();
            if let Some(y) = saved_vscroll {
                Self::pin_outer_scroll(inner, y);
            }
        }
    }

    fn handle_code_block_key(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        action: CodeBlockKeyAction,
    ) -> bool {
        match action {
            CodeBlockKeyAction::Escape => {
                Self::close_code_editor_inner(inner, true, true);
                true
            }
            CodeBlockKeyAction::UndoExternal => {
                // F06：若 code_idle_sync 后本地 Ctrl+Z 已退回到与 synced_body 不一致，先对齐外层撤销栈再继续透传
                if Self::code_has_uncommitted_draft(inner, block_id) {
                    let _ = Self::writeback_active_code_if_changed(inner);
                }
                Self::close_code_editor_inner(inner, false, true);
                if let Some(buffer) = inner.buffer.upgrade()
                    && buffer.can_undo()
                {
                    buffer.undo();
                }
                true
            }
            CodeBlockKeyAction::RedoExternal => {
                // F06：存在未提交本地草稿或外层不可重做时直接吞掉快捷键，保留编辑态与草稿
                let has_draft = Self::code_has_uncommitted_draft(inner, block_id);
                let can_redo = inner.buffer.upgrade().is_some_and(|b| b.can_redo());
                if has_draft || !can_redo {
                    return true;
                }
                Self::close_code_editor_inner(inner, false, true);
                if let Some(buffer) = inner.buffer.upgrade()
                    && buffer.can_redo()
                {
                    buffer.redo();
                }
                true
            }
            CodeBlockKeyAction::UpEdge => {
                let (first_line, last_line) = {
                    let st = inner.state.borrow();
                    let Some(sess) = st.code_session.as_ref() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    (sess.first_line, sess.last_line)
                };
                if first_line == 0 {
                    return false;
                }
                Self::writeback_active_code_if_changed(inner);
                let final_last = inner
                    .state
                    .borrow()
                    .code_session
                    .as_ref()
                    .map_or(last_line, |s| s.last_line);
                Self::close_code_editor_inner(inner, false, false);
                Self::place_cursor_outside_table(inner, true, first_line, final_last);
                true
            }
            CodeBlockKeyAction::DownEdge => {
                let (first_line, last_line) = {
                    let st = inner.state.borrow();
                    let Some(sess) = st.code_session.as_ref() else {
                        return false;
                    };
                    if sess.block_id != block_id {
                        return false;
                    }
                    (sess.first_line, sess.last_line)
                };
                Self::writeback_active_code_if_changed(inner);
                let final_last = inner
                    .state
                    .borrow()
                    .code_session
                    .as_ref()
                    .map_or(last_line, |s| s.last_line);
                let total_lines = inner
                    .buffer
                    .upgrade()
                    .map_or(0, |b| b.line_count().max(1) as usize);
                if final_last + 1 >= total_lines {
                    return false;
                }
                Self::close_code_editor_inner(inner, false, false);
                Self::place_cursor_outside_table(inner, false, first_line, final_last);
                true
            }
        }
    }

    fn handle_code_block_focus_out(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) {
        let mut st = inner.state.borrow_mut();
        if let Some(old) = st.code_focus_out_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::idle_add_local_once(move || {
            let Some(inner) = weak.upgrade() else { return };
            let should_close = {
                let mut st = inner.state.borrow_mut();
                st.code_focus_out_source = None;
                let Some(sess) = st.code_session.as_ref() else {
                    return;
                };
                if sess.block_id != block_id {
                    return;
                }
                let editor = st
                    .blocks
                    .iter()
                    .find(|b| b.id == block_id)
                    .and_then(|b| b.code_editor.clone());
                let focus_widget = inner
                    .view
                    .upgrade()
                    .and_then(|v| v.root())
                    .and_then(|r| r.focus());
                let inside_card = focus_widget
                    .as_ref()
                    .is_some_and(|w| editor.as_ref().is_some_and(|e| e.contains_widget(w)));
                !inside_card
            };
            if should_close {
                Self::close_code_editor_inner(&inner, true, false);
            }
        });
        st.code_focus_out_source = Some(src);
    }

    fn handle_code_block_content_changed(
        inner: &Rc<LivePreviewBlocksInner>,
        block_id: u64,
        line_count_changed: bool,
    ) {
        if line_count_changed {
            Self::schedule_reposition_inner(inner);
        }
        Self::schedule_code_idle_sync(inner, block_id);
    }

    fn schedule_code_idle_sync(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) {
        let mut st = inner.state.borrow_mut();
        if let Some(old) = st.code_idle_sync_source.take() {
            old.remove();
        }
        let weak = Rc::downgrade(inner);
        let src = glib::timeout_add_local_once(
            Duration::from_millis(CODE_IDLE_SYNC_DEBOUNCE_MS),
            move || {
                let Some(inner) = weak.upgrade() else { return };
                let can_flush = {
                    let mut st = inner.state.borrow_mut();
                    st.code_idle_sync_source = None;
                    let preedit = st
                        .blocks
                        .iter()
                        .find(|b| b.id == block_id)
                        .and_then(|b| b.code_editor.as_ref())
                        .is_some_and(InlineCodeBlockEditor::is_preedit_active);
                    let Some(sess) = st.code_session.as_mut() else {
                        return;
                    };
                    if sess.block_id != block_id {
                        return;
                    }
                    if preedit {
                        sess.pending_idle_sync = true;
                        false
                    } else {
                        sess.pending_idle_sync = false;
                        true
                    }
                };
                if can_flush {
                    Self::writeback_active_code_if_changed(&inner);
                }
            },
        );
        st.code_idle_sync_source = Some(src);
    }

    fn handle_code_block_preedit_ended(inner: &Rc<LivePreviewBlocksInner>, block_id: u64) {
        let should_reschedule = {
            let mut st = inner.state.borrow_mut();
            let Some(sess) = st.code_session.as_mut() else {
                return;
            };
            if sess.block_id != block_id {
                return;
            }
            let had_pending = std::mem::take(&mut sess.pending_idle_sync);
            had_pending || st.code_idle_sync_source.is_none()
        };
        if should_reschedule && Self::code_has_uncommitted_draft(inner, block_id) {
            Self::schedule_code_idle_sync(inner, block_id);
        }
    }

    /// 供自动化场景与测试直接按代码块索引原位激活代码卡片编辑。
    #[cfg(any(test, feature = "automation"))]
    pub fn activate_code_block_by_index(
        &self,
        code_index: usize,
        cursor_char_offset: Option<i32>,
    ) -> bool {
        let block_id = self
            .inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter(|b| b.kind == EditBlockKind::CodeBlock)
            .nth(code_index)
            .map(|b| b.id);
        let Some(bid) = block_id else {
            return false;
        };
        Self::enter_code_block(&self.inner, bid, cursor_char_offset);
        self.is_code_editing()
    }

    #[cfg(any(test, feature = "automation"))]
    pub fn active_code_text_view(&self) -> Option<gtk4::TextView> {
        let st = self.inner.state.borrow();
        let sess = st.code_session.as_ref()?;
        st.blocks
            .iter()
            .find(|b| b.id == sess.block_id)
            .and_then(|b| b.code_card.as_ref())
            .map(|c| c.text_view().clone())
    }

    #[cfg(test)]
    pub fn code_editors(&self) -> Vec<InlineCodeBlockEditor> {
        self.inner
            .state
            .borrow()
            .blocks
            .iter()
            .filter_map(|b| b.code_editor.clone())
            .collect()
    }

    #[cfg(test)]
    pub fn active_code_editor(&self) -> Option<InlineCodeBlockEditor> {
        let st = self.inner.state.borrow();
        let sess = st.code_session.as_ref()?;
        st.blocks
            .iter()
            .find(|b| b.id == sess.block_id)
            .and_then(|b| b.code_editor.clone())
    }

    #[cfg(test)]
    pub fn dispatch_code_key_for_test(&self, action: CodeBlockKeyAction) -> bool {
        let Some(bid) = self.inner.state.borrow().code_session.as_ref().map(|s| s.block_id) else {
            return false;
        };
        Self::handle_code_block_key(&self.inner, bid, action)
    }

    #[cfg(test)]
    pub fn discard_active_code_editor_for_test(&self) {
        Self::close_code_editor_inner(&self.inner, false, false);
    }
}

/// 通过一次空内容用户动作内触发 `place_cursor`，封口 GTK4 `GtkTextHistory` 在 `redo()` 后残留的未封口分组，
/// 确保下一次表格原子写回独立入栈且支持单步撤销，同时不移动光标也不增加多余撤销步。
fn seal_gtk_undo_group(buffer: &gtk4::TextBuffer) {
    let cur = buffer.iter_at_mark(&buffer.get_insert());
    buffer.begin_user_action();
    buffer.place_cursor(&cur);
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

fn wrap_with_floating_edit_button(
    child: &impl IsA<gtk4::Widget>,
    edit_btn: &gtk4::Button,
) -> gtk4::Widget {
    edit_btn.add_css_class("hortus-live-block-edit-btn");
    edit_btn.set_halign(gtk4::Align::End);
    edit_btn.set_valign(gtk4::Align::Start);
    edit_btn.set_margin_top(6);
    edit_btn.set_margin_end(6);

    let overlay = gtk4::Overlay::new();
    overlay.set_hexpand(true);
    overlay.set_halign(gtk4::Align::Fill);
    overlay.set_child(Some(child));
    overlay.add_overlay(edit_btn);
    overlay.upcast()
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
    edit_btn: &gtk4::Button,
) {
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak_widget = widget.downgrade();
    let weak_btn = edit_btn.downgrade();
    click.connect_pressed(move |gesture, n_press, x, y| {
        if n_press != 2 {
            return;
        }
        if let Some(w) = weak_widget.upgrade()
            && let Some(picked) = w.pick(x, y, gtk4::PickFlags::DEFAULT)
        {
            // 不拦截工具按钮上的点击（编辑/专注/导出等）
            if picked.ancestor(gtk4::Button::static_type()).is_some()
                || picked.ancestor(gtk4::MenuButton::static_type()).is_some()
                || weak_btn
                    .upgrade()
                    .is_some_and(|b| picked == b.upcast::<gtk4::Widget>())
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

fn compute_effective_column_width(view: &gtk4::TextView, fallback: f64) -> i32 {
    let vw = view.width();
    if vw > 0 {
        (vw - view.left_margin() - view.right_margin()).max(MIN_COLUMN_WIDTH_PX)
    } else {
        fallback.round().max(f64::from(MIN_COLUMN_WIDTH_PX)) as i32
    }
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

/// 彻底卸载 `GtkTextView::add_overlay` 内部的 `GtkTextViewChild` 覆盖层容器：
/// GTK4 4.22 中 `gtk_text_view_remove(view, overlay_child)` 对直接子块会告警不移除，
/// 传入其内部容器 `GtkTextViewChild` 会由 GTK 原生完整触发 `gtk_text_view_child_dispose` 零告警清理全部覆盖控件。
fn detach_overlay_container(
    view: &gtk4::TextView,
    blocks: &mut [ManagedBlock],
    free_slots: &mut Vec<LiveBlockSlot>,
) {
    let view_widget: &gtk4::Widget = view.upcast_ref();
    let find_overlay = |slot: &LiveBlockSlot| {
        let parent = slot.parent()?;
        (parent.parent().as_ref() == Some(view_widget)
            && parent.type_().name() == "GtkTextViewChild")
            .then_some(parent)
    };
    let overlay_parent = blocks
        .iter()
        .find_map(|b| find_overlay(&b.slot))
        .or_else(|| free_slots.iter().find_map(find_overlay));
    if let Some(parent) = overlay_parent {
        view.remove(&parent);
        drop(parent);
    }
    for blk in blocks.iter_mut() {
        blk.mounted = false;
        blk.last_pos = None;
    }
    for slot in free_slots.drain(..) {
        slot.clear_child();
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
        // 优先级低于 live_block_pad_<px> 与 find_match，使 last_line 上的 pad 补偿标签可准确覆盖 pixels_below_lines。
        let transparent = gdk::RGBA::new(0.0, 0.0, 0.0, 0.0);
        let created = gtk4::TextTag::builder()
            .name(NAME)
            .size(1)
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
        let transparent = gdk::RGBA::new(0.0, 0.0, 0.0, 0.0);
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
