// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 后台阅读模型解码与全量媒体/公式/Mermaid/嵌入准备（完全在工作线程执行）。

use crate::core::Utf16Mapper;
use crate::core::model::HeadingItem;
use crate::render::diagram::{RenderedDiagram, format_diagram_failure, render_block_with_engine};
use crate::render::diagram_card::diagram_render_width;
use crate::render::embed::{EmbedRequest, PreparedEmbed, prepare_embed_bg};
use crate::render::math::{MathRenderService, PreparedMathBlock};
use crate::render::media::{
    LocalMediaBlock, LocalMediaRun, LocalTableCell, PreparedMedia, prepare_media_blocks_bg,
};
use hortus_ffi::{
    DiagramEngine, DiagramIdentity, DocumentSession, KnowledgeMarkupInfo, MathBlock, MathStyle,
    ReadingModel, ResolvedLinkInfo, VaultHandle, WorkspaceCore,
};
#[cfg(feature = "automation")]
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;

#[derive(Clone, Debug)]
pub struct DecodedBlock {
    pub id: u64,
    pub source_start: u64,
    pub source_length: u64,
    pub display_start: u64,
    pub display_length: u64,
    pub run_start: usize,
    pub run_len: usize,
    pub diagram: bool,
}

#[derive(Clone, Debug)]
pub struct DecodedRun {
    pub start: u64,
    pub length: u64,
    pub source_start: u64,
    pub source_length: u64,
    pub mask: u32,
}

#[derive(Clone, Debug)]
pub struct DecodedReadingModel {
    pub text: String,
    pub blocks: Vec<DecodedBlock>,
    pub runs: Vec<DecodedRun>,
}

fn read_u32_le(data: &[u8], off: usize) -> Result<u32, String> {
    let slice = data
        .get(off..off + 4)
        .ok_or_else(|| crate::i18n::tr(crate::i18n::Key::ModelCorrupt).to_string())?;
    Ok(u32::from_le_bytes(slice.try_into().unwrap()))
}

fn read_u64_le(data: &[u8], off: usize) -> Result<u64, String> {
    let slice = data
        .get(off..off + 8)
        .ok_or_else(|| crate::i18n::tr(crate::i18n::Key::ModelCorrupt).to_string())?;
    Ok(u64::from_le_bytes(slice.try_into().unwrap()))
}

impl DecodedReadingModel {
    pub fn decode(wire: &ReadingModel) -> Result<Self, String> {
        let b_data = &wire.packed_blocks;
        let r_data = &wire.packed_runs;
        if b_data.len() < 8 || r_data.len() < 8 {
            return Err(crate::i18n::tr(crate::i18n::Key::ModelCorrupt).into());
        }
        let b_ver = read_u32_le(b_data, 0)?;
        let b_cnt = read_u32_le(b_data, 4)? as usize;
        let b_rec = match b_ver {
            1 => 64usize,
            2 => 36usize,
            _ => return Err(crate::i18n::tr(crate::i18n::Key::ModelCorrupt).into()),
        };
        if b_data.len() != 8 + b_cnt * b_rec {
            return Err(crate::i18n::tr(crate::i18n::Key::ModelCorrupt).into());
        }

        let r_ver = read_u32_le(r_data, 0)?;
        let r_cnt = read_u32_le(r_data, 4)? as usize;
        let r_rec = match r_ver {
            1 => 40usize,
            2 => 20usize,
            _ => return Err(crate::i18n::tr(crate::i18n::Key::ModelCorrupt).into()),
        };
        if r_data.len() != 8 + r_cnt * r_rec {
            return Err(crate::i18n::tr(crate::i18n::Key::ModelCorrupt).into());
        }

        let mut blocks = Vec::with_capacity(b_cnt);
        for i in 0..b_cnt {
            let base = 8 + i * b_rec;
            let (id, source_start, source_length, display_start, display_length, rs, rl, diagram) =
                if b_ver == 2 {
                    (
                        read_u64_le(b_data, base)?,
                        u64::from(read_u32_le(b_data, base + 8)?),
                        u64::from(read_u32_le(b_data, base + 12)?),
                        u64::from(read_u32_le(b_data, base + 16)?),
                        u64::from(read_u32_le(b_data, base + 20)?),
                        read_u32_le(b_data, base + 24)? as usize,
                        read_u32_le(b_data, base + 28)? as usize,
                        read_u32_le(b_data, base + 32)? != 0,
                    )
                } else {
                    (
                        read_u64_le(b_data, base)?,
                        read_u64_le(b_data, base + 8)?,
                        read_u64_le(b_data, base + 16)?,
                        read_u64_le(b_data, base + 24)?,
                        read_u64_le(b_data, base + 32)?,
                        read_u64_le(b_data, base + 40)? as usize,
                        read_u64_le(b_data, base + 48)? as usize,
                        read_u64_le(b_data, base + 56)? != 0,
                    )
                };
            if rs.checked_add(rl).is_none_or(|e| e > r_cnt) {
                return Err(crate::i18n::tr(crate::i18n::Key::ModelCorrupt).into());
            }
            blocks.push(DecodedBlock {
                id,
                source_start,
                source_length,
                display_start,
                display_length,
                run_start: rs,
                run_len: rl,
                diagram,
            });
        }

        let mut runs = Vec::with_capacity(r_cnt);
        for i in 0..r_cnt {
            let base = 8 + i * r_rec;
            let (start, length, source_start, source_length, mask) = if r_ver == 2 {
                (
                    u64::from(read_u32_le(r_data, base)?),
                    u64::from(read_u32_le(r_data, base + 4)?),
                    u64::from(read_u32_le(r_data, base + 8)?),
                    u64::from(read_u32_le(r_data, base + 12)?),
                    read_u32_le(r_data, base + 16)?,
                )
            } else {
                (
                    read_u64_le(r_data, base)?,
                    read_u64_le(r_data, base + 8)?,
                    read_u64_le(r_data, base + 16)?,
                    read_u64_le(r_data, base + 24)?,
                    read_u64_le(r_data, base + 32)? as u32,
                )
            };
            runs.push(DecodedRun {
                start,
                length,
                source_start,
                source_length,
                mask,
            });
        }

        Ok(Self {
            text: wire.text.clone(),
            blocks,
            runs,
        })
    }
}

#[cfg(feature = "automation")]
#[derive(Clone, Debug, Default, Serialize)]
pub struct NoteReadingStats {
    pub diagram_count: usize,
    pub diagram_rendered: usize,
    pub diagram_fallback: usize,
    pub diagram_collapsed_count: usize,
    pub diagram_kinds: Vec<String>,
    pub math_total: usize,
    pub math_rendered: usize,
    pub math_fallback_error: usize,
    pub math_cjk_fallback_codepoints: Vec<u32>,
    pub math_feedback_rounds: usize,
    pub table_count: usize,
    pub local_image_count: usize,
    pub remote_image_count: usize,
    pub sanitized_svg_external_refs: usize,
    pub sanitized_svg_scripts: usize,
    pub embed_count: usize,
    pub embed_kinds: Vec<String>,
    pub wikilink_count: usize,
    pub prepared_off_main_thread: bool,
}

pub struct PreparedReadingNote {
    pub path: String,
    pub is_mmd: bool,
    pub is_plain_text: bool,
    pub syntax_language: Option<&'static str>,
    pub revision: u64,
    pub source_text: String,
    pub headings: Vec<HeadingItem>,
    pub model: DecodedReadingModel,
    pub diagrams: Vec<RenderedDiagram>,
    pub math: Vec<PreparedMathBlock>,
    pub media: Vec<PreparedMedia>,
    pub knowledge: Option<KnowledgeMarkupInfo>,
    pub embeds: HashMap<usize, PreparedEmbed>,
    pub source_mapper: Option<Arc<Utf16Mapper>>,
    #[cfg_attr(not(feature = "automation"), allow(dead_code))]
    pub prepared_off_main_thread: bool,
}

pub struct PrepareReadingRequest {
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
    pub main_thread: ThreadId,
}

/// 在后台线程准备整篇笔记的 Reading 数据：解码模型、渲染 Mermaid、排版公式、清洗/解码图片及解析嵌入。
pub fn prepare_reading_note_bg(req: &PrepareReadingRequest) -> Result<PreparedReadingNote, String> {
    let file_kind = crate::core::session_file_kind(&req.session);
    let is_mmd = file_kind == crate::core::FileKind::Mermaid;
    let is_plain_text = file_kind == crate::core::FileKind::PlainText;
    let is_standalone = req.session.is_standalone();
    let canonical = req.session.canonical_path();
    let syntax_language = crate::core::effective_syntax_language(
        &req.note_path,
        is_standalone,
        (!canonical.is_empty()).then_some(canonical.as_str()),
        file_kind,
    );
    if is_plain_text {
        let snapshot = req
            .session
            .snapshot()
            .map_err(|e| crate::i18n::fmt1(crate::i18n::Key::ReadNoteFailed, e))?;
        return Ok(PreparedReadingNote {
            path: req.note_path.clone(),
            is_mmd: false,
            is_plain_text: true,
            syntax_language,
            revision: snapshot.revision,
            source_text: snapshot.text,
            headings: Vec::new(),
            model: DecodedReadingModel {
                text: String::new(),
                blocks: Vec::new(),
                runs: Vec::new(),
            },
            diagrams: Vec::new(),
            math: Vec::new(),
            media: Vec::new(),
            knowledge: None,
            embeds: HashMap::new(),
            source_mapper: None,
            prepared_off_main_thread: std::thread::current().id() != req.main_thread,
        });
    }
    let mut consistent = None;
    for _ in 0..3 {
        let wire = req
            .session
            .reading_model()
            .map_err(|e| crate::i18n::fmt1(crate::i18n::Key::ReadNoteFailed, e))?;
        let snapshot = req
            .session
            .snapshot()
            .map_err(|e| crate::i18n::fmt1(crate::i18n::Key::ReadNoteFailed, e))?;
        let outline = req
            .session
            .outline()
            .map_err(|e| crate::i18n::fmt1(crate::i18n::Key::ReadNoteFailed, e))?;
        if wire.revision != snapshot.revision || wire.revision != outline.revision {
            continue;
        }
        let math_blocks = req.session.math_blocks().unwrap_or_default();
        let raw_media_blocks = req
            .session
            .media_blocks(req.content_width.max(160.0), req.font_size)
            .unwrap_or_default();
        let after = req
            .session
            .outline()
            .map_err(|e| crate::i18n::fmt1(crate::i18n::Key::ReadNoteFailed, e))?;
        if after.revision == wire.revision {
            consistent = Some((wire, snapshot, outline, math_blocks, raw_media_blocks));
            break;
        }
    }
    let (wire, snapshot, outline, math_blocks, raw_media_blocks) =
        consistent.ok_or_else(|| "reading.revision_changed".to_string())?;
    let model = DecodedReadingModel::decode(&wire)?;
    let source_text = snapshot.text;
    let headings: Vec<HeadingItem> = outline
        .headings
        .into_iter()
        .map(HeadingItem::from)
        .collect();
    let media_blocks = crate::adapt_media_blocks!(&raw_media_blocks);
    let knowledge = req
        .handle
        .as_ref()
        .map(|h| h.knowledge_markup(req.note_path.clone(), source_text.clone()));

    let mut diagrams = Vec::new();
    let mut ordinal = 0u32;
    let diagram_width = diagram_render_width(req.content_width);
    let mut precomputed_src_mapper: Option<Arc<Utf16Mapper>> = None;
    if is_mmd {
        let collapsed = if is_standalone {
            Vec::new()
        } else {
            req.core
                .collapsed_nodes(req.vault_root.clone(), req.note_path.clone(), 1)
                .unwrap_or_default()
        };
        match render_block_with_engine(
            &req.diagram_engine,
            &source_text,
            true,
            diagram_width,
            &collapsed,
            DiagramIdentity {
                document: req.note_path.clone(),
                block: 1,
                revision: wire.revision,
                dark: req.dark,
                font_generation: req.font_size.to_bits(),
                request_generation: 1,
            },
            None,
        ) {
            Ok(scene) => diagrams.push(RenderedDiagram {
                ordinal: 1,
                source_start: 0,
                source_end: source_text.len() as u64,
                previous: scene.previous.clone(),
                scene: Some(scene),
                failure: None,
                collapsed,
            }),
            Err(err) => diagrams.push(RenderedDiagram {
                ordinal: 1,
                source_start: 0,
                source_end: source_text.len() as u64,
                previous: None,
                scene: None,
                failure: Some(format_diagram_failure(&err)),
                collapsed,
            }),
        }
    } else {
        let src_mapper = Arc::new(Utf16Mapper::new(&source_text));
        precomputed_src_mapper = Some(Arc::clone(&src_mapper));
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
            let collapsed = if is_standalone {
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
                    font_generation: req.font_size.to_bits(),
                    request_generation: 1,
                },
                None,
            ) {
                Ok(scene) => diagrams.push(RenderedDiagram {
                    ordinal,
                    source_start: s_start,
                    source_end: s_end,
                    previous: scene.previous.clone(),
                    scene: Some(scene),
                    failure: None,
                    collapsed,
                }),
                Err(err) => diagrams.push(RenderedDiagram {
                    ordinal,
                    source_start: s_start,
                    source_end: s_end,
                    previous: None,
                    scene: None,
                    failure: Some(format_diagram_failure(&err)),
                    collapsed,
                }),
            }
        }
    }

    let prepared_math = if !math_blocks.is_empty() {
        req.math_service
            .prepare_blocks(&math_blocks, req.font_size, false)
    } else {
        Vec::new()
    };

    let prepared_media = prepare_media_blocks_bg(
        &media_blocks,
        &req.vault_root,
        req.font_size,
        &req.math_service,
    );

    let mut embeds = HashMap::new();
    if let (Some(handle), Some(know)) = (&req.handle, &knowledge) {
        let embed_links: Vec<&ResolvedLinkInfo> = know
            .links
            .iter()
            .filter(|l| l.embed && !l.attachment && !l.in_diagram)
            .collect();
        for (idx, item) in prepared_media.iter().enumerate() {
            if item.block.image_wiki && item.reason.starts_with("embed.") {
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
                        embeds.insert(idx, pre);
                    }
                }
            }
        }
    }

    Ok(PreparedReadingNote {
        path: req.note_path.clone(),
        is_mmd,
        is_plain_text: false,
        syntax_language: None,
        revision: wire.revision,
        source_text,
        headings,
        model,
        diagrams,
        math: prepared_math,
        media: prepared_media,
        knowledge,
        embeds,
        source_mapper: precomputed_src_mapper,
        prepared_off_main_thread: std::thread::current().id() != req.main_thread,
    })
}

static INLINE_TABLE_FONTS: OnceLock<Mutex<Option<hortus_diagram::SystemFonts>>> = OnceLock::new();

pub struct PreparedInlineMarkdown {
    pub source_text: String,
    pub model: DecodedReadingModel,
    pub diagrams: Vec<RenderedDiagram>,
    pub math: Vec<PreparedMathBlock>,
    pub media: Vec<PreparedMedia>,
    pub knowledge: Option<KnowledgeMarkupInfo>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub prepared_off_main_thread: bool,
}

pub struct PrepareInlineMarkdownRequest {
    pub markdown: String,
    pub virtual_doc_id: String,
    pub vault_root: Option<String>,
    pub handle: Option<Arc<VaultHandle>>,
    pub diagram_engine: Arc<DiagramEngine>,
    pub math_service: Arc<MathRenderService>,
    pub content_width: f64,
    pub font_size: f64,
    pub dark: bool,
    pub request_generation: u64,
    pub main_thread: ThreadId,
}

fn decode_document_reading_model(raw: &hortus_document::reading::Model) -> DecodedReadingModel {
    let text_bytes: usize = raw.blocks.iter().map(|b| b.content.text.len()).sum();
    let run_count: usize = raw.blocks.iter().map(|b| b.content.runs.len()).sum();
    let mut text = String::with_capacity(text_bytes);
    let mut blocks = Vec::with_capacity(raw.blocks.len());
    let mut runs = Vec::with_capacity(run_count);
    let mut display_offset = 0u64;

    for block in &raw.blocks {
        let display_length = block.content.display_len() as u64;
        let run_start = runs.len();
        for run in &block.content.runs {
            runs.push(DecodedRun {
                start: run.display.start as u64,
                length: run.display.len() as u64,
                source_start: run.source.start as u64,
                source_length: run.source.len() as u64,
                mask: run.mask,
            });
        }
        blocks.push(DecodedBlock {
            id: block.id,
            source_start: block.source.start as u64,
            source_length: block.source.len() as u64,
            display_start: display_offset,
            display_length,
            run_start,
            run_len: block.content.runs.len(),
            diagram: block.content.diagram,
        });
        text.push_str(&block.content.text);
        display_offset += display_length;
    }

    DecodedReadingModel { text, blocks, runs }
}

fn extract_inline_math_blocks(raw: &hortus_document::reading::Model) -> Vec<MathBlock> {
    let mut out = Vec::new();
    let mut display_offset = 0usize;
    for block in &raw.blocks {
        for item in &block.content.math {
            out.push(MathBlock {
                mask: item.mask,
                block_id: block.id,
                source_start: (block.source.start + item.source.start) as u64,
                source_length: item.source.len() as u64,
                display_start: (display_offset + item.display.start) as u64,
                display_length: item.display.len() as u64,
                display_source: item.display_source.clone(),
                latex: item.latex.clone(),
                style: match item.style {
                    hortus_document::math::Style::Display => MathStyle::Display,
                    hortus_document::math::Style::Text => MathStyle::Text,
                },
                block: item.block,
            });
        }
        display_offset += block.content.display_len();
    }
    out
}

fn extract_inline_media_blocks(
    raw: &hortus_document::reading::Model,
    vault_root: Option<&str>,
    virtual_doc_id: &str,
    content_width: f64,
    font_size: f64,
) -> Vec<LocalMediaBlock> {
    let mut out = Vec::new();
    if raw.blocks.iter().all(|b| b.content.media.is_empty()) {
        return out;
    }
    let width = content_width.max(160.0);
    let vault_non_empty = vault_root.map(str::trim).filter(|s| !s.is_empty());
    let mut display_offset = 0usize;

    for block in &raw.blocks {
        for item in &block.content.media {
            let mut wire = LocalMediaBlock {
                block_id: block.id,
                source_start: (block.source.start + item.source.start) as u64,
                source_length: item.source.len() as u64,
                display_start: (display_offset + item.display.start) as u64,
                display_length: item.display.len() as u64,
                columns: Vec::new(),
                alignments: Vec::new(),
                cells: Vec::new(),
                rows: 0,
                image_target: String::new(),
                image_alt: String::new(),
                image_path: String::new(),
                image_reason: String::new(),
                image_wiki: false,
                image_width: None,
            };
            match &item.kind {
                hortus_document::media::Kind::Table(table) => {
                    let layout = {
                        let cache = INLINE_TABLE_FONTS.get_or_init(|| Mutex::new(None));
                        let mut guard = cache.lock().unwrap_or_else(|poisoned| {
                            let mut g = poisoned.into_inner();
                            *g = None;
                            cache.clear_poison();
                            g
                        });
                        if guard.is_none() {
                            *guard = hortus_diagram::SystemFonts::new().ok();
                        }
                        if let Some(fonts) = guard.as_mut() {
                            table.layout(width, font_size, fonts)
                        } else {
                            table.layout(
                                width,
                                font_size,
                                &mut hortus_diagram::DeterministicMetrics,
                            )
                        }
                    };
                    wire.columns = layout.widths;
                    wire.alignments = table
                        .alignments
                        .iter()
                        .map(|align| match align {
                            hortus_document::media::Align::Left => 0,
                            hortus_document::media::Align::Center => 1,
                            hortus_document::media::Align::Right => 2,
                        })
                        .collect();
                    wire.rows = table.rows.len() as u64;
                    for row in &table.rows {
                        for col in 0..table.alignments.len() {
                            wire.cells.push(row.get(col).map_or_else(
                                || LocalTableCell {
                                    source: String::new(),
                                    text: String::new(),
                                    runs: Vec::new(),
                                    math: Vec::new(),
                                },
                                |cell| {
                                    LocalTableCell {
                                        source: cell.source.clone(),
                                        text: cell.text.clone(),
                                        runs: cell
                                            .runs
                                            .iter()
                                            .map(|r| LocalMediaRun {
                                                start: r.display.start as u64,
                                                length: r.display.len() as u64,
                                                mask: r.mask,
                                            })
                                            .collect(),
                                        math: cell
                                            .math
                                            .iter()
                                            .map(|f| MathBlock {
                                                mask: f.mask,
                                                block_id: block.id,
                                                source_start: f.source.start as u64,
                                                source_length: f.source.len() as u64,
                                                display_start: f.display.start as u64,
                                                display_length: f.display.len() as u64,
                                                display_source: f.display_source.clone(),
                                                latex: f.latex.clone(),
                                                style: MathStyle::Text,
                                                block: false,
                                            })
                                            .collect(),
                                    }
                                },
                            ));
                        }
                    }
                }
                hortus_document::media::Kind::Image(image) => {
                    wire.image_target.clone_from(&image.target);
                    wire.image_alt.clone_from(&image.alt);
                    wire.image_wiki = image.wiki;
                    wire.image_width = image.width;
                    if let Some(root) = vault_non_empty {
                        match hortus_document::media::resolve_image(
                            Path::new(root),
                            Path::new(virtual_doc_id),
                            &image.target,
                            image.wiki,
                        ) {
                            hortus_document::media::ImagePath::Local(path) => {
                                wire.image_path = path.to_string_lossy().into_owned();
                            }
                            hortus_document::media::ImagePath::Rejected(reason) => {
                                wire.image_reason = reason.to_string();
                            }
                        }
                    } else {
                        let lower = image.target.to_ascii_lowercase();
                        wire.image_reason = if lower.starts_with("http:")
                            || lower.starts_with("https:")
                            || image.target.starts_with("//")
                        {
                            "image.remote".to_string()
                        } else {
                            "image.missing".to_string()
                        };
                    }
                }
            }
            out.push(wire);
        }
        display_offset += block.content.display_len();
    }
    out
}

/// 在后台线程纯内存准备内联 Markdown 片段的 Reading 数据（零临时文件、零 WebView），
/// 供 Agent 助手回复等内联容器直接消费。
pub fn prepare_inline_markdown_bg(
    req: &PrepareInlineMarkdownRequest,
) -> Result<PreparedInlineMarkdown, String> {
    let mut doc = hortus_document::Document::new(&req.markdown);
    let raw_model = doc.reading(false).map_err(|e| e.to_string())?;
    let model = decode_document_reading_model(&raw_model);
    let math_blocks = extract_inline_math_blocks(&raw_model);
    let media_blocks = extract_inline_media_blocks(
        &raw_model,
        req.vault_root.as_deref(),
        &req.virtual_doc_id,
        req.content_width,
        req.font_size,
    );

    let knowledge = req
        .handle
        .as_ref()
        .map(|h| h.knowledge_markup(req.virtual_doc_id.clone(), req.markdown.clone()));

    let mermaid_spans = hortus_diagram::mermaid_blocks(&req.markdown);
    let src_mapper = Utf16Mapper::new(&req.markdown);
    let diagram_width = diagram_render_width(req.content_width);
    let mut diagrams = Vec::new();
    let mut ordinal = 0u32;
    for blk in &model.blocks {
        if !blk.diagram {
            continue;
        }
        ordinal += 1;
        let (s_start, s_end) = mermaid_spans
            .get((ordinal - 1) as usize)
            .map(|mb| (mb.fence_range.start as u64, mb.fence_range.end as u64))
            .unwrap_or_else(|| {
                (
                    src_mapper.utf16_to_byte(blk.source_start as usize) as u64,
                    src_mapper.utf16_to_byte((blk.source_start + blk.source_length) as usize)
                        as u64,
                )
            });
        match render_block_with_engine(
            &req.diagram_engine,
            &req.markdown,
            false,
            diagram_width,
            &[],
            DiagramIdentity {
                document: req.virtual_doc_id.clone(),
                block: ordinal,
                revision: req.request_generation.max(1),
                dark: req.dark,
                font_generation: req.font_size.to_bits(),
                request_generation: req.request_generation.max(1),
            },
            None,
        ) {
            Ok(scene) => diagrams.push(RenderedDiagram {
                ordinal,
                source_start: s_start,
                source_end: s_end,
                previous: scene.previous.clone(),
                scene: Some(scene),
                failure: None,
                collapsed: Vec::new(),
            }),
            Err(err) => diagrams.push(RenderedDiagram {
                ordinal,
                source_start: s_start,
                source_end: s_end,
                previous: None,
                scene: None,
                failure: Some(format_diagram_failure(&err)),
                collapsed: Vec::new(),
            }),
        }
    }

    let prepared_math = if !math_blocks.is_empty() {
        req.math_service
            .prepare_blocks(&math_blocks, req.font_size, false)
    } else {
        Vec::new()
    };

    let vault_root_str = req.vault_root.as_deref().unwrap_or("");
    let prepared_media = prepare_media_blocks_bg(
        &media_blocks,
        vault_root_str,
        req.font_size,
        &req.math_service,
    );

    Ok(PreparedInlineMarkdown {
        source_text: req.markdown.clone(),
        model,
        diagrams,
        math: prepared_math,
        media: prepared_media,
        knowledge,
        prepared_off_main_thread: std::thread::current().id() != req.main_thread,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_embeds_and_error_math_after_cjk_markdown() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(vault.join("EmbedTarget.md"), "# Embed\n\nBody\n").unwrap();
        std::fs::write(vault.join("Diag.mmd"), "flowchart LR\nA-->B\n").unwrap();
        let note = "---\ntitle: 中文\n---\n\n# 中文标题\n\n坏行内 $\\badcommand{\\frac{1}$ 与 $\\unknowncmd$ 文本\n\n$$\n\\badcmd{\\frac{1}}\n$$\n\n![[EmbedTarget]]\n\n![[EmbedTarget#Embed]]\n\n![[Diag.mmd]]\n";
        std::fs::write(vault.join("Main.md"), note).unwrap();

        let cfg = tmp.path().join("cfg");
        let cache = tmp.path().join("cache");
        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .unwrap();
        let handle = core
            .open_vault(vault.to_string_lossy().into_owned())
            .unwrap();
        handle.update_search_index(
            vec!["EmbedTarget.md".into(), "Diag.mmd".into(), "Main.md".into()],
            vec![],
        );
        let session = core
            .open_document(vault.to_string_lossy().into_owned(), "Main.md".into())
            .unwrap();
        let diag = DiagramEngine::new().unwrap();
        let math_svc = Arc::new(MathRenderService::new());
        let prep = prepare_reading_note_bg(&PrepareReadingRequest {
            note_path: "Main.md".into(),
            vault_root: vault.to_string_lossy().into_owned(),
            session,
            core,
            handle: Some(handle),
            diagram_engine: diag,
            math_service: math_svc,
            content_width: 680.0,
            font_size: 15.0,
            dark: false,
            main_thread: std::thread::current().id(),
        })
        .unwrap();
        assert_eq!(prep.embeds.len(), 3);
        let kinds: Vec<&str> = prep.embeds.values().map(|e| e.info.kind.as_str()).collect();
        assert!(kinds.contains(&"note"));
        assert!(kinds.contains(&"diagram"));
        assert!(prep.math.iter().any(|m| m.failure.is_some()));
    }

    #[test]
    fn multi_mermaid_with_cjk_maps_exact_failing_block_utf8_slice() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let block1 = "flowchart LR\nA-->B";
        let block2 = "invalidChart\n    中文节点 --> 失败";
        let note = format!(
            "# 中文与图标 🎉\n\n```mermaid\n{block1}\n```\n\n正文 emoji 🚀 后继续。\n\n```mermaid\n{block2}\n```\n"
        );
        std::fs::write(vault.join("Multi.md"), &note).unwrap();

        let core = WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let handle = core
            .open_vault(vault.to_string_lossy().into_owned())
            .unwrap();
        handle.update_search_index(vec!["Multi.md".into()], vec![]);
        let session = core
            .open_document(vault.to_string_lossy().into_owned(), "Multi.md".into())
            .unwrap();
        let prep = prepare_reading_note_bg(&PrepareReadingRequest {
            note_path: "Multi.md".into(),
            vault_root: vault.to_string_lossy().into_owned(),
            session,
            core,
            handle: Some(handle),
            diagram_engine: DiagramEngine::new().unwrap(),
            math_service: Arc::new(MathRenderService::new()),
            content_width: 680.0,
            font_size: 15.0,
            dark: false,
            main_thread: std::thread::current().id(),
        })
        .unwrap();
        assert_eq!(prep.diagrams.len(), 2);
        assert!(prep.diagrams[0].failure.is_none());
        assert!(prep.diagrams[1].failure.is_some());
        let slice = &prep.source_text
            [prep.diagrams[1].source_start as usize..prep.diagrams[1].source_end as usize];
        assert!(slice.contains(block2));
        assert!(!slice.contains(block1));
    }

    #[test]
    fn f16_reading_prepare_produces_single_revision_consistent_snapshot() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(vault.join("Rev.md"), "# First\n\nBody text.\n").unwrap();

        let core = WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let handle = core
            .open_vault(vault.to_string_lossy().into_owned())
            .unwrap();
        let session = core
            .open_document(vault.to_string_lossy().into_owned(), "Rev.md".into())
            .unwrap();
        let rev = session.replace(0, 0, "# Updated\n\n".into()).unwrap();

        let prep = prepare_reading_note_bg(&PrepareReadingRequest {
            note_path: "Rev.md".into(),
            vault_root: vault.to_string_lossy().into_owned(),
            session: Arc::clone(&session),
            core,
            handle: Some(handle),
            diagram_engine: DiagramEngine::new().unwrap(),
            math_service: Arc::new(MathRenderService::new()),
            content_width: 680.0,
            font_size: 15.0,
            dark: false,
            main_thread: std::thread::current().id(),
        })
        .unwrap();

        assert_eq!(prep.revision, rev);
        assert_eq!(prep.source_text, session.snapshot().unwrap().text);
        assert_eq!(
            prep.headings.first().map(|h| h.title.as_str()),
            Some("Updated")
        );
    }

    #[test]
    fn l18_f41_decode_rejects_usize_overflow_run_range() {
        // 构造 v3 块表头（version=3, count=1）+ 1 条 64 字节块记录，其 rs=u64::MAX-2、rl=10 会触发加法溢出
        let mut blocks_bytes = Vec::with_capacity(8 + 64);
        blocks_bytes.extend_from_slice(&3u32.to_le_bytes());
        blocks_bytes.extend_from_slice(&1u32.to_le_bytes());
        blocks_bytes.extend_from_slice(&1u64.to_le_bytes()); // id
        blocks_bytes.extend_from_slice(&0u64.to_le_bytes()); // source_start
        blocks_bytes.extend_from_slice(&4u64.to_le_bytes()); // source_length
        blocks_bytes.extend_from_slice(&0u64.to_le_bytes()); // display_start
        blocks_bytes.extend_from_slice(&4u64.to_le_bytes()); // display_length
        blocks_bytes.extend_from_slice(&(u64::MAX - 2).to_le_bytes()); // rs
        blocks_bytes.extend_from_slice(&10u64.to_le_bytes()); // rl
        blocks_bytes.extend_from_slice(&0u64.to_le_bytes()); // flags

        let mut runs_bytes = Vec::with_capacity(8);
        runs_bytes.extend_from_slice(&3u32.to_le_bytes());
        runs_bytes.extend_from_slice(&0u32.to_le_bytes());

        let wire = ReadingModel {
            revision: 1,
            rebuilt: 1,
            text: "test".into(),
            packed_blocks: blocks_bytes,
            packed_runs: runs_bytes,
            delta_index: u64::MAX,
            block_id: 0,
            source_start: 0,
            source_length: 0,
            display_start: 0,
            display_length: 0,
            diagram: false,
        };
        let decoded = DecodedReadingModel::decode(&wire);
        assert!(
            decoded.is_err(),
            "F41：畸形块 run 范围 rs+rl 溢出时必须返回 Err 而非 panic 或绕过上界检查"
        );
        eprintln!("PASS [non-skipped]: l18_f41_decode_rejects_usize_overflow_run_range");
    }
}
