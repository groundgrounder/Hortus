// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态块级实时预览的后台准备、阅读模型复用提取与块载荷构建。

use super::{MAX_BLOCK_PAD_PX, MIN_COLUMN_WIDTH_PX, PAD_STEP_PX, WIDTH_BUCKET_PX};
use crate::core::Utf16Mapper;
use crate::editor::code_block_editor::FencedCodeModel;
use crate::editor::live_preview_math::{
    EditInlineMathItem, collect_edit_inline_math, extract_edit_inline_math_from_reading,
};
use crate::platform::frontmatter::{
    FrontmatterField, format_frontmatter_tooltip, parse_frontmatter_yaml,
};
use crate::platform::style::ThemeContext;
use crate::reading::prepare::{DecodedReadingModel, PreparedReadingNote};
use crate::render::code_syntax::{extract_fence_language, find_opening_fence_line};
use crate::render::diagram::{RenderedDiagram, format_diagram_failure, render_block_with_engine};
use crate::render::diagram_card::diagram_render_width;
use crate::render::embed::{EmbedRequest, PreparedEmbed, prepare_embed_bg};
use crate::render::math::{MathRenderService, PreparedMathBlock};
use crate::render::media::{PreparedMedia, prepare_media_blocks_bg};
use gtk4::gdk;
use hortus_document::code_syntax::single_fenced_block_byte_len;
use hortus_ffi::{
    DiagramEngine, DiagramIdentity, DocumentSession, ResolvedLinkInfo, VaultHandle, WorkspaceCore,
};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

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
        fields: Vec<FrontmatterField>,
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

fn line_start_bytes(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(byte, _)| byte + 1))
        .collect()
}

fn utf16_span_to_block_info(
    source_text: &str,
    mapper: &Utf16Mapper,
    line_starts: &[usize],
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
    let first_line = line_starts.partition_point(|&start| start <= b0) - 1;
    let last_line = line_starts.partition_point(|&start| start <= b1) - 1;
    let line_start_b = line_starts[first_line];
    let line_end_b = line_starts
        .get(last_line + 1)
        .map_or(source_text.len(), |next| next - 1);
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

struct EditBlocksBuildContext<'a> {
    revision: u64,
    note_path: &'a str,
    vault_root: &'a str,
    source_text: &'a str,
    model: &'a DecodedReadingModel,
    src_mapper: &'a Utf16Mapper,
    line_starts: &'a [usize],
    core: &'a Arc<WorkspaceCore>,
    handle: Option<&'a Arc<VaultHandle>>,
    diagram_engine: &'a Arc<DiagramEngine>,
    math_service: &'a Arc<MathRenderService>,
    content_width: f64,
    width_bucket: i32,
    font_size: f64,
    dark: bool,
    high_contrast: bool,
    accent_rgba_bits: [u32; 4],
}

fn empty_edit_blocks_payload(
    revision: u64,
    dark: bool,
    high_contrast: bool,
    font_size: f64,
    width_bucket: i32,
    content_width: f64,
) -> PreparedEditBlocksPayload {
    PreparedEditBlocksPayload {
        revision,
        dark,
        high_contrast,
        font_size,
        width_bucket,
        content_width,
        blocks: Vec::new(),
        inline_math: Vec::new(),
    }
}

fn find_embed_link_for_u16<'a>(
    embed_links: &[&'a ResolvedLinkInfo],
    src_u16: u64,
) -> Option<&'a ResolvedLinkInfo> {
    embed_links
        .iter()
        .copied()
        .find(|l| src_u16 >= l.start_utf16 && src_u16 < l.start_utf16 + l.length_utf16)
}

fn filter_embed_links(links: &[ResolvedLinkInfo]) -> Vec<&ResolvedLinkInfo> {
    links
        .iter()
        .filter(|l| l.embed && !l.attachment && !l.in_diagram)
        .collect()
}

fn build_edit_blocks_payload(
    ctx: &EditBlocksBuildContext<'_>,
    diagrams: Vec<(u64, u64, RenderedDiagram)>,
    prepared_math: &[PreparedMathBlock],
    prepared_media: &[PreparedMedia],
    prepared_embeds: &HashMap<usize, PreparedEmbedEntry>,
    inline_math: Vec<EditInlineMathItem>,
) -> PreparedEditBlocksPayload {
    let shared_source: Arc<str> = Arc::from(ctx.source_text);
    let fenced_code =
        extract_fenced_code_blocks_for_edit(ctx.model, ctx.source_text, ctx.src_mapper);
    let blocks = collect_prepared_edit_blocks(
        ctx.source_text,
        ctx.src_mapper,
        ctx.line_starts,
        &shared_source,
        ctx.note_path,
        ctx.vault_root,
        ctx.core,
        ctx.handle,
        ctx.diagram_engine,
        ctx.math_service,
        diagrams,
        prepared_math,
        prepared_media,
        prepared_embeds,
        fenced_code,
        ctx.dark,
        ctx.high_contrast,
        ctx.accent_rgba_bits,
        ctx.font_size,
        ctx.width_bucket,
    );
    PreparedEditBlocksPayload {
        revision: ctx.revision,
        dark: ctx.dark,
        high_contrast: ctx.high_contrast,
        font_size: ctx.font_size,
        width_bucket: ctx.width_bucket,
        content_width: ctx.content_width,
        blocks,
        inline_math,
    }
}

/// 后台工作线程执行：采集当前修订号下的可渲染块（Mermaid / 块级公式 / 图片 / 表格 / 围栏代码 / 独立行嵌入）与行内公式并完成渲染准备（零主线程阻塞）。
pub fn prepare_edit_blocks_bg(
    req: &PrepareEditBlocksRequest,
) -> Result<PreparedEditBlocksPayload, String> {
    let width_bucket = quantize_width_bucket(req.content_width);
    let font_size_bits = req.font_size.to_bits();
    if req.session.file_kind() != hortus_ffi::FileKind::Markdown {
        let rev = req.session.snapshot().map(|s| s.revision).unwrap_or(0);
        return Ok(empty_edit_blocks_payload(
            rev,
            req.dark,
            req.high_contrast,
            req.font_size,
            width_bucket,
            req.content_width,
        ));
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
        let collapsed = if req.session.is_standalone() {
            Vec::new()
        } else {
            req.core
                .collapsed_nodes(req.vault_root.clone(), req.note_path.clone(), ordinal)
                .unwrap_or_default()
        };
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

    let line_starts = line_start_bytes(&source_text);
    let mut prepared_embeds: HashMap<usize, PreparedEmbedEntry> = HashMap::new();
    let has_standalone_embed = prepared_media.iter().any(|item| {
        item.block.columns.is_empty()
            && item.block.image_wiki
            && item.reason.starts_with("embed.")
            && utf16_span_to_block_info(
                &source_text,
                &src_mapper,
                &line_starts,
                item.block.source_start,
                item.block.source_length,
            )
            .is_some_and(|s| s.standalone_line)
    });
    if has_standalone_embed && let Some(ref handle) = req.handle {
        let know = handle.knowledge_markup(req.note_path.clone(), source_text.clone());
        let embed_links = filter_embed_links(&know.links);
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
                &line_starts,
                item.block.source_start,
                item.block.source_length,
            ) else {
                continue;
            };
            if !span.standalone_line {
                continue;
            }
            if let Some(link) = find_embed_link_for_u16(&embed_links, item.block.source_start) {
                let embed_req = EmbedRequest {
                    source_path: req.note_path.clone(),
                    target: link.target.clone(),
                    heading: link.heading.clone(),
                    alias: link.alias.clone(),
                    ancestors: vec![req.note_path.clone()],
                    width: req.content_width.max(160.0),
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

    let ctx = EditBlocksBuildContext {
        revision: wire.revision,
        note_path: &req.note_path,
        vault_root: &req.vault_root,
        source_text: &source_text,
        model: &model,
        src_mapper: &src_mapper,
        line_starts: &line_starts,
        core: &req.core,
        handle: req.handle.as_ref(),
        diagram_engine: &req.diagram_engine,
        math_service: &req.math_service,
        content_width: req.content_width,
        width_bucket,
        font_size: req.font_size,
        dark: req.dark,
        high_contrast: req.high_contrast,
        accent_rgba_bits: req.accent_rgba_bits,
    };
    Ok(build_edit_blocks_payload(
        &ctx,
        diagrams,
        &prepared_math,
        &prepared_media,
        &prepared_embeds,
        inline_math,
    ))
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
    if prepared.is_mmd || prepared.is_plain_text {
        return empty_edit_blocks_payload(
            prepared.revision,
            theme.is_dark,
            theme.high_contrast,
            font_size,
            width_bucket,
            content_width,
        );
    }

    let source_text = &prepared.source_text;
    let mapper = Utf16Mapper::new(source_text);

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
        let embed_links = filter_embed_links(&know.links);
        for (&idx, pre) in &prepared.embeds {
            let Some(item) = prepared.media.get(idx) else {
                continue;
            };
            if let Some(link) = find_embed_link_for_u16(&embed_links, item.block.source_start) {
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
    let ctx = EditBlocksBuildContext {
        revision: prepared.revision,
        note_path: &prepared.path,
        vault_root,
        source_text,
        model: &prepared.model,
        src_mapper: &mapper,
        line_starts: &line_start_bytes(source_text),
        core,
        handle,
        diagram_engine,
        math_service,
        content_width,
        width_bucket,
        font_size,
        dark: theme.is_dark,
        high_contrast: theme.high_contrast,
        accent_rgba_bits: accent_bits,
    };
    build_edit_blocks_payload(
        &ctx,
        diagram_entries,
        &prepared.math,
        &prepared.media,
        &prepared_embeds,
        inline_math,
    )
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
                find_opening_fence_line(source_text, blk_src_b0, body_src_b0)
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
            let Some(rel_end) = source_text
                .get(fence_b0..blk_src_b1)
                .and_then(single_fenced_block_byte_len)
            else {
                return;
            };
            let end_b1 = (fence_b0 + rel_end).min(blk_src_b1);
            let Some(fence_raw) = source_text.get(fence_b0..end_b1) else {
                return;
            };
            if FencedCodeModel::parse(fence_raw).is_none() {
                return;
            }
            let start_u16 = src_mapper.byte_to_utf16(fence_b0) as u64;
            let end_u16 = (src_mapper.byte_to_utf16(end_b1) as u64).min(blk_src_end_u16);
            if end_u16 > start_u16 && body_end_u16 <= end_u16 {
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
/// 解析结构化键值与无方括号标签胶囊列表，供编辑态与阅读态共享展示口径。
fn extract_frontmatter_for_edit(
    source_text: &str,
    mapper: &Utf16Mapper,
) -> Option<(usize, usize, usize, usize, usize, Vec<FrontmatterField>)> {
    if !(source_text.starts_with("---\n") || source_text.starts_with("---\r\n")) {
        return None;
    }
    let first_nl = source_text.find('\n')?;
    let body_start = first_nl + 1;
    let mut byte_pos = body_start;
    let mut closing: Option<(usize, usize, usize)> = None;

    for (line_idx, raw_line) in (1usize..).zip(source_text[body_start..].split_inclusive('\n')) {
        let trimmed_end = raw_line.trim_end_matches(['\r', '\n']);
        if matches!(trimmed_end.trim(), "---" | "...") {
            closing = Some((line_idx, byte_pos, byte_pos + trimmed_end.len()));
            break;
        }
        byte_pos += raw_line.len();
    }

    let (last_line, body_end, end_byte) = closing?;
    let yaml_body = source_text.get(body_start..body_end).unwrap_or("");
    let fields = parse_frontmatter_yaml(yaml_body);
    Some((
        0,
        last_line,
        0,
        mapper.byte_to_char(end_byte),
        end_byte,
        fields,
    ))
}

#[allow(clippy::too_many_arguments)]
fn collect_prepared_edit_blocks(
    source_text: &str,
    mapper: &Utf16Mapper,
    line_starts: &[usize],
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
    let theme_bytes = [
        u8::from(dark),
        u8::from(high_contrast),
        (width_bucket & 0xff) as u8,
        ((width_bucket >> 8) & 0xff) as u8,
    ];
    let font_bytes = font_size.to_bits().to_le_bytes();
    let accent_bytes: Vec<u8> = accent_bits.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut blocks = Vec::new();

    if let Some((first_line, last_line, source_start_char, source_end_char, end_byte, fields)) =
        extract_frontmatter_for_edit(source_text, mapper)
    {
        let snippet = source_text.get(0..end_byte).unwrap_or("");
        let prop_label = crate::i18n::tr(crate::i18n::Key::ReadingPropertiesLabel);
        let summary_fp = format_frontmatter_tooltip(prop_label, &fields);
        let fp = hash_bytes(
            7,
            &[
                snippet.as_bytes(),
                summary_fp.as_bytes(),
                &[u8::from(dark), u8::from(high_contrast)],
                &font_bytes,
                &accent_bytes,
            ],
        );
        blocks.push(PreparedEditBlock {
            kind: EditBlockKind::Frontmatter,
            first_line,
            last_line,
            source_start_char,
            source_end_char,
            fingerprint: fp,
            data: PreparedEditBlockData::Frontmatter { fields },
        });
    }

    for (u16_start, u16_len, diag) in diagrams {
        let Some(span) =
            utf16_span_to_block_info(source_text, mapper, line_starts, u16_start, u16_len)
        else {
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
            mapper,
            line_starts,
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
            mapper,
            line_starts,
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
        let Some(span) =
            utf16_span_to_block_info(source_text, mapper, line_starts, u16_start, u16_len)
        else {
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
