// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 阅读分段模型组装：合并连续文本段与行内公式，遇到块级非文本元素切分原生子控件。

use crate::core::Utf16Mapper;
use crate::platform::callout::CalloutKind;
use crate::platform::frontmatter::{
    FormattedFrontmatterLine, extract_frontmatter_yaml_body, format_reading_frontmatter_line,
    parse_frontmatter_summary_line, parse_frontmatter_yaml,
};
#[cfg(feature = "automation")]
use crate::reading::prepare::NoteReadingStats;
#[cfg(feature = "automation")]
use crate::reading::prepare::PreparedReadingNote;
use crate::reading::prepare::{DecodedBlock, DecodedReadingModel, DecodedRun};
use crate::reading::surface::ReadingEnv;
use crate::render::code_block::{CodeBlockCard, build_reading_code_block_card};
use crate::render::code_syntax::{extract_fence_language, find_opening_fence_line};
use crate::render::diagram::{DiagramExportKind, DiagramExportMeta, RenderedDiagram};
use crate::render::diagram_card::{DiagramCallbacks, DiagramCard, build_diagram_card};
use crate::render::embed::{
    EmbedBodyBuilder, EmbedCard, EmbedRequest, PreparedEmbed, build_embed_card,
};
use crate::render::math::PreparedMathBlock;
use crate::render::math_widgets::{
    DisplayMathBlock, build_display_math_widget, build_inline_math_widget,
};
#[cfg(feature = "automation")]
use crate::render::media::summarize_media_stats;
use crate::render::media::{
    ImageBlock, PreparedMedia, TableBlock, build_image_widget, build_table_widget,
};
use gtk4::pango;
use hortus_ffi::{
    EmbedContentInfo, KnowledgeMarkupInfo, ResolvedLinkInfo, extract_markdown_link_at_utf16,
    extract_wiki_link_at_utf16,
};
use libadwaita as adw;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

const MAX_LOCAL_LINK_SLICE_BYTES: usize = 16 * 1024;
const MAX_REF_LINK_FALLBACK_BYTES: usize = 512 * 1024;

/// 截取当前 UTF-16 偏移所在单行（最多 16 KiB）及该切片的起始 UTF-16 偏移，避免链接解析循环反复克隆整篇源码。
fn local_line_slice_for_utf16<'a>(
    source: &'a str,
    mapper: &Utf16Mapper,
    abs_u16: u64,
) -> (&'a str, u64) {
    let byte = mapper.utf16_to_byte(abs_u16 as usize).min(source.len());
    let line_start = source[..byte].rfind('\n').map_or(0, |i| i + 1);
    let line_end = source[byte..].find('\n').map_or(source.len(), |i| byte + i);
    if line_end.saturating_sub(line_start) <= MAX_LOCAL_LINK_SLICE_BYTES {
        let slice_start_u16 = mapper.byte_to_utf16(line_start) as u64;
        return (&source[line_start..line_end], slice_start_u16);
    }
    let half = MAX_LOCAL_LINK_SLICE_BYTES / 2;
    let mut win_start = byte.saturating_sub(half).max(line_start);
    while win_start < byte && !source.is_char_boundary(win_start) {
        win_start += 1;
    }
    let mut win_end = (byte + half).min(line_end);
    while win_end > byte && !source.is_char_boundary(win_end) {
        win_end -= 1;
    }
    let slice_start_u16 = mapper.byte_to_utf16(win_start) as u64;
    (&source[win_start..win_end], slice_start_u16)
}

fn extract_wiki_link_local(
    source: &str,
    mapper: &Utf16Mapper,
    abs_u16: u64,
) -> Option<hortus_ffi::WikiLinkHitInfo> {
    let (slice, slice_start_u16) = local_line_slice_for_utf16(source, mapper, abs_u16);
    let local_u16 = abs_u16.saturating_sub(slice_start_u16);
    extract_wiki_link_at_utf16(slice.to_owned(), local_u16)
}

fn extract_markdown_link_local(
    source: &str,
    mapper: &Utf16Mapper,
    abs_u16: u64,
) -> Option<hortus_ffi::MarkdownLinkHitInfo> {
    let (slice, slice_start_u16) = local_line_slice_for_utf16(source, mapper, abs_u16);
    let local_u16 = abs_u16.saturating_sub(slice_start_u16);
    if let Some(mut hit) = extract_markdown_link_at_utf16(slice.to_owned(), local_u16) {
        hit.start_utf16 = hit.start_utf16.saturating_add(slice_start_u16);
        hit.end_utf16 = hit.end_utf16.saturating_add(slice_start_u16);
        return Some(hit);
    }
    if slice.contains(']') && source.len() <= MAX_REF_LINK_FALLBACK_BYTES {
        return extract_markdown_link_at_utf16(source.to_owned(), abs_u16);
    }
    None
}

#[derive(Clone)]
pub enum LinkAction {
    Wiki {
        target: String,
        heading: Option<String>,
        resolved_path: Option<String>,
    },
    ExternalUrl(String),
    Tag(String),
}

#[derive(Clone)]
pub struct LinkSpan {
    pub char_start: i32,
    pub char_end: i32,
    pub action: LinkAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplaySpanKind {
    Prose,
    Frontmatter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplaySourceSpan {
    pub disp_char_start: i32,
    pub disp_char_end: i32,
    pub src_byte_start: u64,
    pub src_byte_end: u64,
    pub kind: DisplaySpanKind,
}

#[derive(Clone)]
pub struct InlineAnchor {
    pub local_char_pos: usize,
    pub widget: gtk4::Widget,
    pub rise_pango: i32,
    pub source_byte_start: u64,
    pub source_byte_end: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadingCalloutMeta {
    pub start_char: i32,
    pub end_char: i32,
    pub header_char: i32,
    pub kind: CalloutKind,
}

pub struct TextSegmentData {
    pub text: String,
    pub runs: Vec<(i32, i32, u32)>,
    pub inline_anchors: Vec<InlineAnchor>,
    pub link_spans: Vec<LinkSpan>,
    pub source_anchors: Vec<(u64, i32)>,
    pub source_spans: Vec<DisplaySourceSpan>,
    pub callout_blocks: Vec<ReadingCalloutMeta>,
    pub frontmatter_layout: Option<FormattedFrontmatterLine>,
    pub source_text: Arc<str>,
    pub source_start: u64,
    pub source_end: u64,
}

pub enum AssembledSegment {
    Text(Box<TextSegmentData>),
    Diagram {
        card: DiagramCard,
        source_start: u64,
        source_end: u64,
        source_byte_start: u64,
        source_byte_end: u64,
    },
    Table {
        table: TableBlock,
        source_start: u64,
        source_end: u64,
        source_byte_start: u64,
        source_byte_end: u64,
    },
    Image {
        image: ImageBlock,
        source_start: u64,
        source_end: u64,
        source_byte_start: u64,
        source_byte_end: u64,
    },
    DisplayMath {
        math: DisplayMathBlock,
        source_start: u64,
        source_end: u64,
        source_byte_start: u64,
        source_byte_end: u64,
    },
    Embed {
        embed: EmbedCard,
        source_start: u64,
        source_end: u64,
        source_byte_start: u64,
        source_byte_end: u64,
    },
    CodeBlock {
        card: CodeBlockCard,
        source_start: u64,
        source_end: u64,
        source_byte_start: u64,
        source_byte_end: u64,
    },
    Hr {
        source_start: u64,
        source_end: u64,
        source_byte_start: u64,
        source_byte_end: u64,
    },
}

enum BlockBreakKind {
    Diagram(DiagramCard),
    Table(TableBlock),
    Image(ImageBlock),
    DisplayMath(DisplayMathBlock),
    Embed(EmbedCard),
    CodeBlock(CodeBlockCard),
    Hr,
}

struct BlockBreak {
    char_start: usize,
    char_end: usize,
    source_start: u64,
    source_end: u64,
    source_byte_start: u64,
    source_byte_end: u64,
    kind: BlockBreakKind,
}

#[derive(Clone)]
struct CharRun {
    char_start: usize,
    char_end: usize,
    mask: u32,
}

fn find_link_at<'a>(links: &[&'a ResolvedLinkInfo], src_u16: u64) -> Option<&'a ResolvedLinkInfo> {
    let end_idx = links.partition_point(|l| l.start_utf16 <= src_u16);
    links[..end_idx]
        .iter()
        .rev()
        .copied()
        .find(|l| src_u16 < l.start_utf16 + l.length_utf16)
}

#[allow(clippy::too_many_arguments)]
pub fn assemble_reading_segments(
    model: &DecodedReadingModel,
    source_text: &str,
    knowledge: Option<&KnowledgeMarkupInfo>,
    diagrams: &[RenderedDiagram],
    math: &[PreparedMathBlock],
    media: &[PreparedMedia],
    precomputed_embeds: &HashMap<usize, PreparedEmbed>,
    env: &ReadingEnv,
    on_diagram_collapse: Rc<dyn Fn(u32, Vec<String>, hortus_ffi::SceneData)>,
    on_diagram_scene_updated: Rc<dyn Fn(u32, hortus_ffi::SceneData)>,
    embed_body_builder: &EmbedBodyBuilder,
) -> Vec<AssembledSegment> {
    assemble_reading_segments_with_source_mapper(
        model,
        source_text,
        None,
        knowledge,
        diagrams,
        math,
        media,
        precomputed_embeds,
        env,
        on_diagram_collapse,
        on_diagram_scene_updated,
        embed_body_builder,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn assemble_reading_segments_with_source_mapper(
    model: &DecodedReadingModel,
    source_text: &str,
    precomputed_source_mapper: Option<&Utf16Mapper>,
    knowledge: Option<&KnowledgeMarkupInfo>,
    diagrams: &[RenderedDiagram],
    math: &[PreparedMathBlock],
    media: &[PreparedMedia],
    precomputed_embeds: &HashMap<usize, PreparedEmbed>,
    env: &ReadingEnv,
    on_diagram_collapse: Rc<dyn Fn(u32, Vec<String>, hortus_ffi::SceneData)>,
    on_diagram_scene_updated: Rc<dyn Fn(u32, hortus_ffi::SceneData)>,
    embed_body_builder: &EmbedBodyBuilder,
) -> Vec<AssembledSegment> {
    let prop_label = crate::i18n::tr(crate::i18n::Key::ReadingPropertiesLabel);
    let has_props = model.text.starts_with('\u{e000}');
    let (text_cow, prop_delta_u16, frontmatter_layout): (
        std::borrow::Cow<'_, str>,
        isize,
        Option<FormattedFrontmatterLine>,
    ) = if has_props {
        let old_line_end = model.text.find('\n').unwrap_or(model.text.len());
        let old_line = &model.text[..old_line_end];
        let fields = extract_frontmatter_yaml_body(source_text)
            .map(parse_frontmatter_yaml)
            .unwrap_or_else(|| parse_frontmatter_summary_line(&old_line['\u{e000}'.len_utf8()..]));
        let formatted = format_reading_frontmatter_line(prop_label, &fields);
        let old_u16 = old_line.encode_utf16().count() as isize;
        let new_u16 = formatted.text.encode_utf16().count() as isize;
        let mut owned =
            String::with_capacity(formatted.text.len() + model.text.len() - old_line_end);
        owned.push_str(&formatted.text);
        owned.push_str(&model.text[old_line_end..]);
        (
            std::borrow::Cow::Owned(owned),
            new_u16 - old_u16,
            Some(formatted),
        )
    } else {
        (std::borrow::Cow::Borrowed(model.text.as_str()), 0, None)
    };
    let text: &str = text_cow.as_ref();

    let disp_mapper = Utf16Mapper::new(text);
    let owned_src_mapper;
    let src_mapper = match precomputed_source_mapper {
        Some(existing) => existing,
        None => {
            owned_src_mapper = Utf16Mapper::new(source_text);
            &owned_src_mapper
        }
    };
    let shared_diagram_source: Arc<str> = Arc::from(source_text);

    let mut block_index_by_id = HashMap::with_capacity(model.blocks.len());
    let mut block_disp_starts_u16 = Vec::with_capacity(model.blocks.len());
    for (idx, blk) in model.blocks.iter().enumerate() {
        block_index_by_id.insert(blk.id, idx);
        let shifted = if idx == 0 {
            blk.display_start as usize
        } else {
            (blk.display_start as isize + prop_delta_u16).max(0) as usize
        };
        block_disp_starts_u16.push(shifted);
    }

    let mut wiki_links: Vec<&ResolvedLinkInfo> = knowledge
        .map(|k| {
            k.links
                .iter()
                .filter(|l| !l.embed && !l.in_diagram)
                .collect()
        })
        .unwrap_or_default();
    wiki_links.sort_by_key(|l| l.start_utf16);
    let mut embed_links: Vec<&ResolvedLinkInfo> = knowledge
        .map(|k| {
            k.links
                .iter()
                .filter(|l| l.embed && !l.attachment && !l.in_diagram)
                .collect()
        })
        .unwrap_or_default();
    embed_links.sort_by_key(|l| l.start_utf16);

    let mut char_runs: Vec<CharRun> = Vec::with_capacity(model.runs.len());
    let mut block_breaks: Vec<BlockBreak> = Vec::new();
    let mut inline_anchors: Vec<(usize, gtk4::Widget, i32, u64, u64)> = Vec::new();
    let mut link_spans: Vec<LinkSpan> = Vec::new();
    let mut markdown_link: Option<hortus_ffi::MarkdownLinkHitInfo> = None;
    let mut source_char_anchors: Vec<(u64, usize)> = Vec::new();
    let mut display_source_spans: Vec<DisplaySourceSpan> = Vec::with_capacity(model.runs.len());
    let mut callout_blocks: Vec<ReadingCalloutMeta> = Vec::new();
    let mut seen_hr_chars = HashSet::new();

    for (idx, blk) in model.blocks.iter().enumerate() {
        let blk_disp_u16 = block_disp_starts_u16[idx];
        let blk_src_u16 = blk.source_start;
        let blk_char = disp_mapper.utf16_to_char(blk_disp_u16);
        source_char_anchors.push((blk_src_u16, blk_char));

        let slice = &model.runs[blk.run_start..blk.run_start + blk.run_len];
        let blk_has_callout = slice.iter().any(|r| (r.mask & 4096) != 0);
        let mut active_callout: Option<(usize, usize, CalloutKind)> = None;

        let flush_callout =
            |active: Option<(usize, usize, CalloutKind)>,
             char_runs: &mut Vec<CharRun>,
             callout_blocks: &mut Vec<ReadingCalloutMeta>| {
                let Some((cs, mut ce, kind)) = active else {
                    return;
                };
                while ce > cs {
                    let b0 = disp_mapper.char_to_byte(ce - 1);
                    let b1 = disp_mapper.char_to_byte(ce);
                    if text.get(b0..b1).is_some_and(|s| s == "\n" || s == "\r") {
                        ce -= 1;
                    } else {
                        break;
                    }
                }
                if ce > cs {
                    char_runs.push(CharRun {
                        char_start: cs,
                        char_end: ce,
                        mask: crate::platform::source_styles::MASK_CALLOUT_BLOCK
                            | kind.to_mask_bits(),
                    });
                    callout_blocks.push(ReadingCalloutMeta {
                        start_char: cs as i32,
                        end_char: ce as i32,
                        header_char: cs as i32,
                        kind,
                    });
                }
            };

        for (r_idx, run) in slice.iter().enumerate() {
            let mut r_start = blk_disp_u16 + run.start as usize;
            let mut r_len = run.length as usize;
            if has_props && idx == 0 {
                if run.start == 0 && run.mask == 16384 {
                    r_len = (r_len as isize + prop_delta_u16).max(0) as usize;
                } else if run.start >= 1 {
                    r_start = (r_start as isize + prop_delta_u16).max(0) as usize;
                }
            }
            let r_char_start = disp_mapper.utf16_to_char(r_start);
            let r_char_end = disp_mapper.utf16_to_char(r_start + r_len);
            let abs_src_u16 = blk_src_u16 + run.source_start;

            let mut final_mask = run.mask;
            if blk_has_callout {
                if (final_mask & 4096) != 0 {
                    let kind = if let Some((_, _, existing_kind)) = active_callout {
                        existing_kind
                    } else {
                        let src_b = src_mapper.utf16_to_byte(abs_src_u16 as usize);
                        let src_line = line_slice_at_byte(source_text, src_b);
                        let disp_b = disp_mapper.char_to_byte(r_char_start);
                        let disp_line = line_slice_at_byte(text, disp_b);
                        CalloutKind::from_source_line(src_line)
                            .or_else(|| CalloutKind::from_reading_display_line(disp_line))
                            .unwrap_or(CalloutKind::Note)
                    };
                    final_mask |=
                        crate::platform::source_styles::MASK_CALLOUT_BLOCK | kind.to_mask_bits();
                    match active_callout.as_mut() {
                        Some((_, end, _)) => *end = (*end).max(r_char_end),
                        None => active_callout = Some((r_char_start, r_char_end, kind)),
                    }
                } else if let Some((_, end, kind)) = active_callout.as_mut() {
                    if (final_mask & 64) != 0 {
                        final_mask |= crate::platform::source_styles::MASK_CALLOUT_BLOCK
                            | kind.to_mask_bits();
                        *end = (*end).max(r_char_end);
                    } else {
                        let b0 = disp_mapper.char_to_byte(r_char_start);
                        let b1 = disp_mapper.char_to_byte(r_char_end);
                        let is_ws = text.get(b0..b1).is_some_and(|s| s.trim().is_empty());
                        let more_quote_ahead = slice[r_idx + 1..]
                            .iter()
                            .any(|nr| (nr.mask & (64 | 4096)) != 0);
                        if is_ws && more_quote_ahead {
                            final_mask |= crate::platform::source_styles::MASK_CALLOUT_BLOCK
                                | kind.to_mask_bits();
                            *end = (*end).max(r_char_end);
                        } else if !is_ws {
                            flush_callout(
                                active_callout.take(),
                                &mut char_runs,
                                &mut callout_blocks,
                            );
                        }
                    }
                }
            }

            if r_char_end > r_char_start {
                if (final_mask & 16384) != 0 {
                    let fm_b0 = src_mapper.utf16_to_byte(blk_src_u16 as usize) as u64;
                    let fm_b1 =
                        src_mapper.utf16_to_byte((blk_src_u16 + blk.source_length) as usize) as u64;
                    display_source_spans.push(DisplaySourceSpan {
                        disp_char_start: r_char_start as i32,
                        disp_char_end: r_char_end as i32,
                        src_byte_start: fm_b0,
                        src_byte_end: fm_b1.max(fm_b0),
                        kind: DisplaySpanKind::Frontmatter,
                    });
                } else if run.source_length > 0 {
                    let sb0 = src_mapper.utf16_to_byte(abs_src_u16 as usize) as u64;
                    let sb1 =
                        src_mapper.utf16_to_byte((abs_src_u16 + run.source_length) as usize) as u64;
                    display_source_spans.push(DisplaySourceSpan {
                        disp_char_start: r_char_start as i32,
                        disp_char_end: r_char_end as i32,
                        src_byte_start: sb0,
                        src_byte_end: sb1.max(sb0),
                        kind: DisplaySpanKind::Prose,
                    });
                }
            }

            if r_char_end > r_char_start && run.source_length > 0 {
                source_char_anchors.push((abs_src_u16, r_char_start));
                if run.length == run.source_length {
                    let b0 = disp_mapper.char_to_byte(r_char_start);
                    let b1 = disp_mapper.char_to_byte(r_char_end);
                    if let Some(slice_str) = text.get(b0..b1)
                        && slice_str.contains('\n')
                    {
                        let mut u16_acc = 0u64;
                        let mut ch_acc = 0usize;
                        for ch in slice_str.chars() {
                            u16_acc += ch.len_utf16() as u64;
                            ch_acc += 1;
                            if ch == '\n' && r_char_start + ch_acc < r_char_end {
                                source_char_anchors
                                    .push((abs_src_u16 + u16_acc, r_char_start + ch_acc));
                            }
                        }
                    }
                }
            }

            if final_mask & 32768 != 0
                && let Some(zw_byte) =
                    find_char_near_utf16(text, &disp_mapper, r_start, r_len, '\u{200b}')
            {
                let zw_char = disp_mapper.byte_to_char(zw_byte);
                if seen_hr_chars.insert(zw_char) {
                    let hr_src_end = blk_src_u16 + blk.source_length;
                    block_breaks.push(BlockBreak {
                        char_start: zw_char,
                        char_end: zw_char + 1,
                        source_start: blk_src_u16,
                        source_end: hr_src_end,
                        source_byte_start: src_mapper.utf16_to_byte(blk_src_u16 as usize) as u64,
                        source_byte_end: src_mapper.utf16_to_byte(hr_src_end as usize) as u64,
                        kind: BlockBreakKind::Hr,
                    });
                }
            }

            if final_mask & (1 << 18) != 0 && r_char_end > r_char_start {
                let link = find_link_at(&wiki_links, abs_src_u16);
                let action = if let Some(link) = link {
                    if link.resolved_path.is_none() {
                        final_mask |= 1 << 19;
                    }
                    Some(LinkAction::Wiki {
                        target: link.target.clone(),
                        heading: link.heading.clone(),
                        resolved_path: link.resolved_path.clone(),
                    })
                } else {
                    extract_wiki_link_local(source_text, src_mapper, abs_src_u16).map(|link| {
                        LinkAction::Wiki {
                            target: link.target,
                            heading: link.heading,
                            resolved_path: None,
                        }
                    })
                };
                if let Some(action) = action {
                    link_spans.push(LinkSpan {
                        char_start: r_char_start as i32,
                        char_end: r_char_end as i32,
                        action,
                    });
                }
            } else if final_mask & 128 != 0 && r_char_end > r_char_start {
                if !markdown_link
                    .as_ref()
                    .is_some_and(|hit| (hit.start_utf16..hit.end_utf16).contains(&abs_src_u16))
                {
                    markdown_link =
                        extract_markdown_link_local(source_text, src_mapper, abs_src_u16);
                }
                if let Some(hit) = &markdown_link {
                    link_spans.push(LinkSpan {
                        char_start: r_char_start as i32,
                        char_end: r_char_end as i32,
                        action: LinkAction::ExternalUrl(hit.destination.clone()),
                    });
                }
            }

            if final_mask & (512 | 8192) != 0 && r_char_end > r_char_start {
                let b0 = disp_mapper.char_to_byte(r_char_start);
                let b1 = disp_mapper.char_to_byte(r_char_end);
                let tag_text = text.get(b0..b1).unwrap_or("");
                let tag = tag_text.trim_start_matches('#').trim().to_string();
                if !tag.is_empty() {
                    link_spans.push(LinkSpan {
                        char_start: r_char_start as i32,
                        char_end: r_char_end as i32,
                        action: LinkAction::Tag(tag),
                    });
                }
            }

            if r_char_end > r_char_start && final_mask != 0 {
                char_runs.push(CharRun {
                    char_start: r_char_start,
                    char_end: r_char_end,
                    mask: final_mask,
                });
            }
        }
        flush_callout(active_callout.take(), &mut char_runs, &mut callout_blocks);
    }

    let mut diag_ord = 0u32;
    for (idx, blk) in model.blocks.iter().enumerate() {
        if !blk.diagram {
            continue;
        }
        diag_ord += 1;
        let blk_disp_u16 = block_disp_starts_u16[idx];
        let blk_len_u16 = blk.display_length as usize;
        if let Some(byte_pos) =
            find_char_near_utf16(text, &disp_mapper, blk_disp_u16, blk_len_u16, '\u{fffc}')
        {
            let char_pos = disp_mapper.byte_to_char(byte_pos);
            let diag = diagrams
                .iter()
                .find(|d| d.ordinal == diag_ord)
                .cloned()
                .unwrap_or(RenderedDiagram {
                    ordinal: diag_ord,
                    source_start: 0,
                    source_end: 0,
                    scene: None,
                    failure: Some(crate::i18n::tr(crate::i18n::Key::DiagramNotReady).into()),
                    collapsed: Vec::new(),
                    previous: None,
                });
            let card = build_diagram_card(
                env.note_path.clone(),
                Arc::clone(&shared_diagram_source),
                false,
                diag,
                Arc::clone(&env.diagram_engine),
                make_diagram_callbacks(
                    env,
                    env.note_path.clone(),
                    on_diagram_collapse.clone(),
                    on_diagram_scene_updated.clone(),
                ),
                env.content_width,
            );
            let diag_end_u16 = blk.source_start + blk.source_length;
            block_breaks.push(BlockBreak {
                char_start: char_pos,
                char_end: char_pos + 1,
                source_start: blk.source_start,
                source_end: diag_end_u16,
                source_byte_start: src_mapper.utf16_to_byte(blk.source_start as usize) as u64,
                source_byte_end: src_mapper.utf16_to_byte(diag_end_u16 as usize) as u64,
                kind: BlockBreakKind::Diagram(card),
            });
        }
    }

    for m in math {
        let Some(&blk_idx) = block_index_by_id.get(&m.block.block_id) else {
            continue;
        };
        let blk = &model.blocks[blk_idx];
        let local_u16 = m.block.display_start.saturating_sub(blk.display_start) as usize;
        let disp_u16 = block_disp_starts_u16[blk_idx] + local_u16;
        if let Some(byte_pos) = find_char_near_utf16(
            text,
            &disp_mapper,
            disp_u16,
            m.block.display_length.max(1) as usize,
            '\u{fffc}',
        ) {
            let char_pos = disp_mapper.byte_to_char(byte_pos);
            if m.block.block {
                let math_block = build_display_math_widget(m, env.content_width);
                let src_start = m.block.source_start;
                let src_end = src_start + m.block.source_length;
                block_breaks.push(BlockBreak {
                    char_start: char_pos,
                    char_end: char_pos + 1,
                    source_start: src_start,
                    source_end: src_end,
                    source_byte_start: src_mapper.utf16_to_byte(src_start as usize) as u64,
                    source_byte_end: src_mapper.utf16_to_byte(src_end as usize) as u64,
                    kind: BlockBreakKind::DisplayMath(math_block),
                });
            } else {
                let widget = build_inline_math_widget(m);
                let rise_pango = m
                    .math
                    .as_ref()
                    .map(|pm| {
                        let px = pm.descent_px;
                        -((px * 0.75 * f64::from(pango::SCALE)).round() as i32)
                    })
                    .unwrap_or(0);
                let src_b0 = src_mapper.utf16_to_byte(m.block.source_start as usize) as u64;
                let src_b1 = src_mapper
                    .utf16_to_byte((m.block.source_start + m.block.source_length) as usize)
                    as u64;
                inline_anchors.push((char_pos, widget, rise_pango, src_b0, src_b1.max(src_b0)));
            }
        }
    }

    for (media_idx, item) in media.iter().enumerate() {
        let Some(&blk_idx) = block_index_by_id.get(&item.block.block_id) else {
            continue;
        };
        let blk = &model.blocks[blk_idx];
        let local_u16 = item.block.display_start.saturating_sub(blk.display_start) as usize;
        let disp_u16 = block_disp_starts_u16[blk_idx] + local_u16;
        let Some(byte_pos) = find_char_near_utf16(
            text,
            &disp_mapper,
            disp_u16,
            item.block.display_length.max(1) as usize,
            '\u{fffc}',
        ) else {
            continue;
        };
        let char_pos = disp_mapper.byte_to_char(byte_pos);

        if item.block.image_wiki && item.reason.starts_with("embed.") {
            let src_u16 = item.block.source_start;
            if let (Some(link), Some(handle)) =
                (find_link_at(&embed_links, src_u16), env.handle.as_ref())
            {
                let embed_req = EmbedRequest {
                    source_path: env.note_path.clone(),
                    target: link.target.clone(),
                    heading: link.heading.clone(),
                    alias: link.alias.clone(),
                    ancestors: env.ancestors.clone(),
                    width: env.content_width,
                    font_size: env.font_size,
                    dark: adw::StyleManager::default().is_dark(),
                    vault_root: env.vault_root.clone(),
                    handle: Arc::clone(handle),
                    core: Arc::clone(&env.core),
                    diagram_engine: Arc::clone(&env.diagram_engine),
                    math_service: Arc::clone(&env.math_service),
                };
                let pre = precomputed_embeds.get(&media_idx).map(|p| PreparedEmbed {
                    info: p.info.clone(),
                    media: p.media.clone(),
                    math: p.math.clone(),
                    diagrams: p.diagrams.clone(),
                });
                let card = build_embed_card(
                    embed_req,
                    pre,
                    env.callbacks.clone(),
                    embed_body_builder.clone(),
                );
                let embed_end_u16 = src_u16 + link.length_utf16;
                block_breaks.push(BlockBreak {
                    char_start: char_pos,
                    char_end: char_pos + 1,
                    source_start: src_u16,
                    source_end: embed_end_u16,
                    source_byte_start: src_mapper.utf16_to_byte(src_u16 as usize) as u64,
                    source_byte_end: src_mapper.utf16_to_byte(embed_end_u16 as usize) as u64,
                    kind: BlockBreakKind::Embed(card),
                });
                continue;
            }
        }

        if !item.block.columns.is_empty() {
            let tbl = build_table_widget(
                item,
                env.content_width,
                Some(env.callbacks.on_open_note.clone()),
                Some(env.callbacks.on_open_external.clone()),
                Some(source_text),
            );
            let tbl_end_u16 = item
                .block
                .source_start
                .max(blk.source_start + blk.source_length);
            block_breaks.push(BlockBreak {
                char_start: char_pos,
                char_end: char_pos + 1,
                source_start: item.block.source_start,
                source_end: tbl_end_u16,
                source_byte_start: src_mapper.utf16_to_byte(item.block.source_start as usize)
                    as u64,
                source_byte_end: src_mapper.utf16_to_byte(tbl_end_u16 as usize) as u64,
                kind: BlockBreakKind::Table(tbl),
            });
        } else {
            let img = build_image_widget(item, env.content_width, env.parent_window.as_ref());
            let img_end_u16 = item.block.source_start + item.block.source_length.max(1);
            block_breaks.push(BlockBreak {
                char_start: char_pos,
                char_end: char_pos + 1,
                source_start: item.block.source_start,
                source_end: img_end_u16,
                source_byte_start: src_mapper.utf16_to_byte(item.block.source_start as usize)
                    as u64,
                source_byte_end: src_mapper.utf16_to_byte(img_end_u16 as usize) as u64,
                kind: BlockBreakKind::Image(img),
            });
        }
    }

    for cb in extract_code_block_spans(
        model,
        text,
        source_text,
        &block_disp_starts_u16,
        &disp_mapper,
        src_mapper,
    ) {
        let card = build_reading_code_block_card(&cb.code, cb.language);
        block_breaks.push(BlockBreak {
            char_start: cb.char_start,
            char_end: cb.char_end,
            source_start: cb.source_start_u16,
            source_end: cb.source_end_u16,
            source_byte_start: cb.source_byte_start,
            source_byte_end: cb.source_byte_end,
            kind: BlockBreakKind::CodeBlock(card),
        });
    }

    block_breaks.sort_by_key(|b| (b.char_start, b.char_end));
    block_breaks.dedup_by_key(|b| b.char_start);
    char_runs.sort_by_key(|r| r.char_start);
    inline_anchors.sort_by_key(|a| a.0);
    inline_anchors.dedup_by_key(|a| a.0);
    link_spans.sort_by_key(|l| l.char_start);
    source_char_anchors.sort_by_key(|a| (a.1, a.0));
    source_char_anchors.dedup_by_key(|a| a.1);
    display_source_spans.sort_by_key(|s| (s.disp_char_start, s.disp_char_end));
    callout_blocks.sort_by_key(|c| (c.start_char, c.end_char));

    split_into_segments(
        text,
        &disp_mapper,
        &char_runs,
        &inline_anchors,
        &link_spans,
        &source_char_anchors,
        &display_source_spans,
        &callout_blocks,
        frontmatter_layout.as_ref(),
        &shared_diagram_source,
        block_breaks,
    )
}

#[derive(Default)]
struct SegmentCursors {
    run_idx: usize,
    inline_idx: usize,
    link_idx: usize,
    anchor_idx: usize,
    span_idx: usize,
    callout_idx: usize,
}

fn line_slice_at_byte(text: &str, byte_pos: usize) -> &str {
    if text.is_empty() {
        return "";
    }
    let clamped = byte_pos.min(text.len());
    let mut b = clamped;
    while b > 0 && !text.is_char_boundary(b) {
        b -= 1;
    }
    let start = text[..b].rfind('\n').map_or(0, |i| i + 1);
    let end = text[b..].find('\n').map_or(text.len(), |i| b + i);
    text.get(start..end).unwrap_or("").trim_end_matches('\r')
}

#[allow(clippy::too_many_arguments)]
fn split_into_segments(
    text: &str,
    disp_mapper: &Utf16Mapper,
    char_runs: &[CharRun],
    inline_anchors: &[(usize, gtk4::Widget, i32, u64, u64)],
    link_spans: &[LinkSpan],
    source_char_anchors: &[(u64, usize)],
    display_source_spans: &[DisplaySourceSpan],
    callout_blocks: &[ReadingCalloutMeta],
    frontmatter_layout: Option<&FormattedFrontmatterLine>,
    shared_source: &Arc<str>,
    block_breaks: Vec<BlockBreak>,
) -> Vec<AssembledSegment> {
    let total_chars = disp_mapper.char_len();
    let mut segments = Vec::with_capacity(block_breaks.len() * 2 + 1);
    let mut raw_start = 0usize;
    let mut last_src_u16 = source_char_anchors.first().map(|a| a.0).unwrap_or(0);
    let mut cursors = SegmentCursors::default();

    for brk in block_breaks {
        let raw_end = brk.char_start.min(total_chars);
        if raw_end < raw_start {
            continue;
        }
        if raw_end > raw_start
            && let Some(seg) = build_text_segment_slice(
                text,
                disp_mapper,
                char_runs,
                inline_anchors,
                link_spans,
                source_char_anchors,
                display_source_spans,
                callout_blocks,
                frontmatter_layout,
                shared_source,
                &mut cursors,
                raw_start,
                raw_end,
                last_src_u16,
                brk.source_start,
            )
        {
            last_src_u16 = seg.source_end;
            segments.push(AssembledSegment::Text(Box::new(seg)));
        }

        let brk_seg = match brk.kind {
            BlockBreakKind::Diagram(card) => AssembledSegment::Diagram {
                card,
                source_start: brk.source_start,
                source_end: brk.source_end,
                source_byte_start: brk.source_byte_start,
                source_byte_end: brk.source_byte_end,
            },
            BlockBreakKind::Table(table) => AssembledSegment::Table {
                table,
                source_start: brk.source_start,
                source_end: brk.source_end,
                source_byte_start: brk.source_byte_start,
                source_byte_end: brk.source_byte_end,
            },
            BlockBreakKind::Image(image) => AssembledSegment::Image {
                image,
                source_start: brk.source_start,
                source_end: brk.source_end,
                source_byte_start: brk.source_byte_start,
                source_byte_end: brk.source_byte_end,
            },
            BlockBreakKind::DisplayMath(math) => AssembledSegment::DisplayMath {
                math,
                source_start: brk.source_start,
                source_end: brk.source_end,
                source_byte_start: brk.source_byte_start,
                source_byte_end: brk.source_byte_end,
            },
            BlockBreakKind::Embed(embed) => AssembledSegment::Embed {
                embed,
                source_start: brk.source_start,
                source_end: brk.source_end,
                source_byte_start: brk.source_byte_start,
                source_byte_end: brk.source_byte_end,
            },
            BlockBreakKind::CodeBlock(card) => AssembledSegment::CodeBlock {
                card,
                source_start: brk.source_start,
                source_end: brk.source_end,
                source_byte_start: brk.source_byte_start,
                source_byte_end: brk.source_byte_end,
            },
            BlockBreakKind::Hr => AssembledSegment::Hr {
                source_start: brk.source_start,
                source_end: brk.source_end,
                source_byte_start: brk.source_byte_start,
                source_byte_end: brk.source_byte_end,
            },
        };
        last_src_u16 = brk.source_end.max(last_src_u16);
        segments.push(brk_seg);
        raw_start = brk.char_end.max(brk.char_start + 1).min(total_chars);
    }

    if raw_start < total_chars {
        let end_src_u16 = source_char_anchors
            .iter()
            .map(|a| a.0)
            .max()
            .unwrap_or(last_src_u16)
            .max(last_src_u16);
        if let Some(seg) = build_text_segment_slice(
            text,
            disp_mapper,
            char_runs,
            inline_anchors,
            link_spans,
            source_char_anchors,
            display_source_spans,
            callout_blocks,
            frontmatter_layout,
            shared_source,
            &mut cursors,
            raw_start,
            total_chars,
            last_src_u16,
            end_src_u16,
        ) {
            segments.push(AssembledSegment::Text(Box::new(seg)));
        }
    }

    segments
}

#[allow(clippy::too_many_arguments)]
fn build_text_segment_slice(
    text: &str,
    disp_mapper: &Utf16Mapper,
    char_runs: &[CharRun],
    inline_anchors: &[(usize, gtk4::Widget, i32, u64, u64)],
    link_spans: &[LinkSpan],
    source_char_anchors: &[(u64, usize)],
    display_source_spans: &[DisplaySourceSpan],
    callout_blocks: &[ReadingCalloutMeta],
    frontmatter_layout: Option<&FormattedFrontmatterLine>,
    shared_source: &Arc<str>,
    cursors: &mut SegmentCursors,
    raw_start: usize,
    raw_end: usize,
    fallback_src_start: u64,
    fallback_src_end: u64,
) -> Option<TextSegmentData> {
    let raw_b0 = disp_mapper.char_to_byte(raw_start);
    let raw_b1 = disp_mapper.char_to_byte(raw_end);
    let raw_slice = text.get(raw_b0..raw_b1)?;

    let lead_trim_bytes = raw_slice
        .bytes()
        .take_while(|&b| b == b'\n' || b == b'\r')
        .count();
    let tail_trim_bytes = raw_slice[lead_trim_bytes..]
        .bytes()
        .rev()
        .take_while(|&b| b == b'\n' || b == b'\r')
        .count();

    let seg_b0 = raw_b0 + lead_trim_bytes;
    let seg_b1 = raw_b1 - tail_trim_bytes;
    if seg_b0 >= seg_b1 {
        return None;
    }
    let seg_text = text.get(seg_b0..seg_b1)?;
    if seg_text.trim().is_empty() {
        return None;
    }

    let seg_start = disp_mapper.byte_to_char(seg_b0);
    let seg_end = disp_mapper.byte_to_char(seg_b1);
    if seg_start >= seg_end {
        return None;
    }

    while cursors.run_idx < char_runs.len() && char_runs[cursors.run_idx].char_end <= seg_start {
        cursors.run_idx += 1;
    }
    let mut seg_runs = Vec::new();
    for r in &char_runs[cursors.run_idx..] {
        if r.char_start >= seg_end {
            break;
        }
        if r.char_end > seg_start {
            let cs = r.char_start.max(seg_start) - seg_start;
            let ce = r.char_end.min(seg_end) - seg_start;
            if cs < ce {
                seg_runs.push((cs as i32, ce as i32, r.mask));
            }
        }
    }

    while cursors.inline_idx < inline_anchors.len()
        && inline_anchors[cursors.inline_idx].0 < seg_start
    {
        cursors.inline_idx += 1;
    }
    let mut seg_inline = Vec::new();
    for (pos, w, rise, sb0, sb1) in &inline_anchors[cursors.inline_idx..] {
        if *pos >= seg_end {
            break;
        }
        seg_inline.push(InlineAnchor {
            local_char_pos: *pos - seg_start,
            widget: w.clone(),
            rise_pango: *rise,
            source_byte_start: *sb0,
            source_byte_end: *sb1,
        });
        cursors.inline_idx += 1;
    }

    while cursors.link_idx < link_spans.len()
        && (link_spans[cursors.link_idx].char_end as usize) <= seg_start
    {
        cursors.link_idx += 1;
    }
    let mut seg_links = Vec::new();
    for l in &link_spans[cursors.link_idx..] {
        if (l.char_start as usize) >= seg_end {
            break;
        }
        if (l.char_end as usize) > seg_start {
            let cs = (l.char_start as usize).max(seg_start) - seg_start;
            let ce = (l.char_end as usize).min(seg_end) - seg_start;
            if cs < ce {
                seg_links.push(LinkSpan {
                    char_start: cs as i32,
                    char_end: ce as i32,
                    action: l.action.clone(),
                });
            }
        }
    }

    while cursors.anchor_idx < source_char_anchors.len()
        && source_char_anchors[cursors.anchor_idx].1 < raw_start
    {
        cursors.anchor_idx += 1;
    }
    let mut seg_anchors = Vec::new();
    for &(src, ch) in &source_char_anchors[cursors.anchor_idx..] {
        if ch > raw_end {
            break;
        }
        seg_anchors.push((src, (ch.clamp(seg_start, seg_end) - seg_start) as i32));
        cursors.anchor_idx += 1;
    }
    if seg_anchors.is_empty() {
        seg_anchors.push((fallback_src_start, 0));
    }

    while cursors.span_idx < display_source_spans.len()
        && (display_source_spans[cursors.span_idx].disp_char_end as usize) <= seg_start
    {
        cursors.span_idx += 1;
    }
    let mut seg_spans = Vec::new();
    for sp in &display_source_spans[cursors.span_idx..] {
        if (sp.disp_char_start as usize) >= seg_end {
            break;
        }
        if (sp.disp_char_end as usize) > seg_start {
            let cs = (sp.disp_char_start as usize).max(seg_start) - seg_start;
            let ce = (sp.disp_char_end as usize).min(seg_end) - seg_start;
            if cs < ce {
                seg_spans.push(DisplaySourceSpan {
                    disp_char_start: cs as i32,
                    disp_char_end: ce as i32,
                    src_byte_start: sp.src_byte_start,
                    src_byte_end: sp.src_byte_end,
                    kind: sp.kind,
                });
            }
        }
    }

    while cursors.callout_idx < callout_blocks.len()
        && (callout_blocks[cursors.callout_idx].end_char as usize) <= seg_start
    {
        cursors.callout_idx += 1;
    }
    let mut seg_callouts = Vec::new();
    for co in &callout_blocks[cursors.callout_idx..] {
        if (co.start_char as usize) >= seg_end {
            break;
        }
        if (co.end_char as usize) > seg_start {
            let cs = (co.start_char as usize).max(seg_start) - seg_start;
            let ce = (co.end_char as usize).min(seg_end) - seg_start;
            let hc = (co.header_char as usize)
                .clamp(seg_start, seg_end)
                .saturating_sub(seg_start);
            if cs < ce {
                seg_callouts.push(ReadingCalloutMeta {
                    start_char: cs as i32,
                    end_char: ce as i32,
                    header_char: hc as i32,
                    kind: co.kind,
                });
            }
        }
    }

    let seg_frontmatter_layout = if seg_start == 0 {
        frontmatter_layout.cloned()
    } else {
        None
    };

    let src_start = seg_anchors
        .first()
        .map(|a| a.0)
        .unwrap_or(fallback_src_start);
    let src_end = seg_anchors
        .last()
        .map(|a| a.0)
        .unwrap_or(fallback_src_end)
        .max(fallback_src_end)
        .max(src_start);

    Some(TextSegmentData {
        text: seg_text.to_string(),
        runs: seg_runs,
        inline_anchors: seg_inline,
        link_spans: seg_links,
        source_anchors: seg_anchors,
        source_spans: seg_spans,
        callout_blocks: seg_callouts,
        frontmatter_layout: seg_frontmatter_layout,
        source_text: Arc::clone(shared_source),
        source_start: src_start,
        source_end: src_end,
    })
}

pub fn make_diagram_callbacks(
    env: &ReadingEnv,
    note_path: String,
    on_collapse_changed: Rc<dyn Fn(u32, Vec<String>, hortus_ffi::SceneData)>,
    on_scene_updated: Rc<dyn Fn(u32, hortus_ffi::SceneData)>,
) -> DiagramCallbacks {
    let open_note = env.callbacks.on_open_note.clone();
    let export_cb = env.callbacks.on_export_diagram.clone();
    let focus_cb = env.callbacks.on_open_focus.clone();
    let shared_path = if note_path == env.note_path {
        Rc::clone(&env.shared_note_path)
    } else {
        Rc::new(std::cell::RefCell::new(note_path))
    };
    let shared_focus = Rc::clone(&shared_path);

    DiagramCallbacks {
        on_collapse_changed,
        on_scene_updated,
        on_open_link: open_note,
        on_focus: Rc::new(move |ordinal| {
            let path = shared_focus.borrow().clone();
            (focus_cb)(path, ordinal);
        }),
        on_export: Rc::new(move |kind: DiagramExportKind, meta: DiagramExportMeta| {
            (export_cb)(kind, meta);
        }),
    }
}

pub fn convert_embed_to_model(info: &EmbedContentInfo) -> DecodedReadingModel {
    let mut blocks = Vec::with_capacity(info.blocks.len());
    let mut runs = Vec::new();
    for blk in &info.blocks {
        let start = runs.len();
        for run in &blk.runs {
            runs.push(DecodedRun {
                start: run.start,
                length: run.length,
                source_start: run.source_start_utf16,
                source_length: run.source_length_utf16,
                mask: run.mask,
            });
        }
        blocks.push(DecodedBlock {
            id: blk.id,
            source_start: blk.source_start_utf16,
            source_length: blk.source_length_utf16,
            display_start: blk.display_start,
            display_length: blk.display_length,
            run_start: start,
            run_len: blk.runs.len(),
            diagram: blk.diagram,
        });
    }
    DecodedReadingModel {
        text: info.text.clone(),
        blocks,
        runs,
    }
}

#[cfg(feature = "automation")]
pub fn compute_stats(prepared: &PreparedReadingNote) -> NoteReadingStats {
    let mut s = NoteReadingStats {
        prepared_off_main_thread: prepared.prepared_off_main_thread,
        diagram_count: prepared.diagrams.len(),
        math_feedback_rounds: prepared
            .math
            .iter()
            .filter_map(|m| m.math.as_ref())
            .map(|m| m.missing_metrics_feedbacks)
            .sum(),
        ..Default::default()
    };
    let mut seen_kinds = HashSet::new();
    for d in &prepared.diagrams {
        if let Some(ref sc) = d.scene {
            s.diagram_rendered += 1;
            s.diagram_collapsed_count += d.collapsed.len();
            if let Some(ref gm) = sc.graph_metrics
                && !gm.stability_reason.is_empty()
                && seen_kinds.insert(gm.stability_reason.clone())
            {
                s.diagram_kinds.push(gm.stability_reason.clone());
            }
        } else {
            s.diagram_fallback += 1;
        }
    }
    s.math_total = prepared.math.len();
    for m in &prepared.math {
        if m.math.is_some() {
            s.math_rendered += 1;
        } else {
            s.math_fallback_error += 1;
        }
    }
    for m in &prepared.media {
        for cell in &m.cell_math {
            for cm in cell {
                s.math_total += 1;
                if cm.math.is_some() {
                    s.math_rendered += 1;
                } else {
                    s.math_fallback_error += 1;
                }
            }
        }
    }

    let (tables, local_img, remote_img, ext_refs, scripts) = summarize_media_stats(&prepared.media);
    s.table_count = tables;
    s.local_image_count = local_img;
    s.remote_image_count = remote_img;
    s.sanitized_svg_external_refs = ext_refs;
    s.sanitized_svg_scripts = scripts;

    if let Some(ref k) = prepared.knowledge {
        s.wikilink_count = k.links.iter().filter(|l| !l.embed).count();
    }
    let mut ek = HashSet::new();
    for pre in prepared.embeds.values() {
        s.embed_count += 1;
        if ek.insert(pre.info.kind.clone()) {
            s.embed_kinds.push(pre.info.kind.clone());
        }
    }
    s
}

#[derive(Debug, PartialEq, Eq)]
struct ExtractedCodeBlock {
    char_start: usize,
    char_end: usize,
    source_start_u16: u64,
    source_end_u16: u64,
    source_byte_start: u64,
    source_byte_end: u64,
    code: String,
    language: Option<String>,
}

fn extract_code_block_spans(
    model: &DecodedReadingModel,
    text: &str,
    source_text: &str,
    block_disp_starts_u16: &[usize],
    disp_mapper: &Utf16Mapper,
    src_mapper: &Utf16Mapper,
) -> Vec<ExtractedCodeBlock> {
    const CODE_BLOCK_MASK: u32 = 32 | 65536;
    const FENCED_CODE_MASK: u32 = 65536;

    struct ActiveCodeSpan {
        blk_idx: usize,
        disp_s_u16: usize,
        disp_e_u16: usize,
        src_s_u16: u64,
        src_e_u16: u64,
        blk_src_b0: usize,
        blk_src_end_u16: u64,
        blk_src_b1: usize,
        is_fenced: bool,
    }

    let flush = |out: &mut Vec<ExtractedCodeBlock>, span: ActiveCodeSpan| {
        let char_start = disp_mapper.utf16_to_char(span.disp_s_u16);
        let char_end = disp_mapper.utf16_to_char(span.disp_e_u16);
        if char_end <= char_start {
            return;
        }
        let b0 = disp_mapper.char_to_byte(char_start);
        let b1 = disp_mapper.char_to_byte(char_end);
        let Some(raw_code) = text.get(b0..b1) else {
            return;
        };
        let display_code = raw_code
            .strip_suffix("\r\n")
            .or_else(|| raw_code.strip_suffix('\n'))
            .unwrap_or(raw_code);
        if display_code.is_empty() && raw_code.trim().is_empty() {
            return;
        }

        let body_src_u16 = span.src_s_u16;
        let body_src_b0 = src_mapper.utf16_to_byte(body_src_u16 as usize);
        let body_end_u16 = span.src_e_u16.min(span.blk_src_end_u16);
        let body_end_b1 = src_mapper.utf16_to_byte(body_end_u16 as usize);

        let (language, source_start_u16, source_end_u16, source_byte_start, source_byte_end) =
            if span.is_fenced {
                if let Some((fence_b0, fence_line)) =
                    find_opening_fence_line(source_text, span.blk_src_b0, body_src_b0)
                {
                    let lang = extract_fence_language(fence_line);
                    let start_u16 = src_mapper.byte_to_utf16(fence_b0) as u64;
                    let is_whole_block = fence_b0 == span.blk_src_b0;
                    let (end_u16, end_b1) = if is_whole_block {
                        (span.blk_src_end_u16, span.blk_src_b1)
                    } else {
                        (body_end_u16, body_end_b1)
                    };
                    (lang, start_u16, end_u16, fence_b0 as u64, end_b1 as u64)
                } else {
                    (
                        None,
                        body_src_u16,
                        body_end_u16,
                        body_src_b0 as u64,
                        body_end_b1 as u64,
                    )
                }
            } else {
                (
                    None,
                    body_src_u16,
                    body_end_u16,
                    body_src_b0 as u64,
                    body_end_b1 as u64,
                )
            };

        out.push(ExtractedCodeBlock {
            char_start,
            char_end,
            source_start_u16,
            source_end_u16,
            source_byte_start,
            source_byte_end,
            code: display_code.to_string(),
            language,
        });
    };

    let mut out = Vec::new();
    let mut active: Option<ActiveCodeSpan> = None;
    for (idx, blk) in model.blocks.iter().enumerate() {
        if blk.diagram {
            if let Some(span) = active.take() {
                flush(&mut out, span);
            }
            continue;
        }
        let blk_disp_u16 = block_disp_starts_u16[idx];
        let blk_src_u16 = blk.source_start;
        let blk_src_end_u16 = blk.source_start + blk.source_length;
        let blk_src_b0 = src_mapper.utf16_to_byte(blk_src_u16 as usize);
        let blk_src_b1 = src_mapper.utf16_to_byte(blk_src_end_u16 as usize);

        let slice = &model.runs[blk.run_start..blk.run_start + blk.run_len];
        for run in slice {
            if run.mask & CODE_BLOCK_MASK == 0 || run.length == 0 {
                if let Some(span) = active.take() {
                    flush(&mut out, span);
                }
                continue;
            }
            let r_s = blk_disp_u16 + run.start as usize;
            let r_e = r_s + run.length as usize;
            let r_src_s = blk_src_u16 + run.source_start;
            let r_src_e = blk_src_u16 + run.source_start + run.source_length;
            let is_fenced = (run.mask & FENCED_CODE_MASK) != 0;

            let can_merge = active.as_ref().is_some_and(|span| {
                span.disp_e_u16 == r_s
                    && span.is_fenced == is_fenced
                    && (span.blk_idx == idx || !is_fenced)
            });
            if can_merge {
                let span = active.as_mut().unwrap();
                span.blk_idx = idx;
                span.disp_e_u16 = r_e;
                span.src_e_u16 = span.src_e_u16.max(r_src_e);
                span.blk_src_end_u16 = span.blk_src_end_u16.max(blk_src_end_u16);
                span.blk_src_b1 = span.blk_src_b1.max(blk_src_b1);
            } else {
                if let Some(prev) = active.take() {
                    flush(&mut out, prev);
                }
                active = Some(ActiveCodeSpan {
                    blk_idx: idx,
                    disp_s_u16: r_s,
                    disp_e_u16: r_e,
                    src_s_u16: r_src_s,
                    src_e_u16: r_src_e,
                    blk_src_b0,
                    blk_src_end_u16,
                    blk_src_b1,
                    is_fenced,
                });
            }
        }
    }
    if let Some(span) = active.take() {
        flush(&mut out, span);
    }
    out
}

fn find_char_near_utf16(
    text: &str,
    mapper: &Utf16Mapper,
    disp_start_u16: usize,
    disp_len_u16: usize,
    needle: char,
) -> Option<usize> {
    let b_start = mapper.utf16_to_byte(disp_start_u16);
    let b_end = mapper.utf16_to_byte(disp_start_u16 + disp_len_u16.max(1));
    text.get(b_start..b_end.min(text.len()))?
        .find(needle)
        .map(|rel| b_start + rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_text_segment_slice_trims_and_rebases_runs_and_links() {
        let text = "\n\nHello world!\n";
        let mapper = Utf16Mapper::new(text);
        let char_runs = vec![CharRun {
            char_start: 2,
            char_end: 7,
            mask: 4,
        }];
        let links = vec![LinkSpan {
            char_start: 8,
            char_end: 13,
            action: LinkAction::Tag("demo".into()),
        }];
        let anchors = vec![(0, 2), (10, 8)];
        let shared_src: Arc<str> = Arc::from(text);
        let mut cursors = SegmentCursors::default();
        let seg = build_text_segment_slice(
            text,
            &mapper,
            &char_runs,
            &[],
            &links,
            &anchors,
            &[],
            &[],
            None,
            &shared_src,
            &mut cursors,
            0,
            text.chars().count(),
            0,
            20,
        )
        .expect("segment should exist");
        assert_eq!(seg.text, "Hello world!");
        assert_eq!(seg.runs, vec![(0, 5, 4)]);
        assert_eq!(seg.link_spans.len(), 1);
        assert_eq!(seg.link_spans[0].char_start, 6);
        assert_eq!(seg.link_spans[0].char_end, 11);
        assert_eq!(seg.source_anchors, vec![(0, 0), (10, 6)]);
    }

    #[test]
    fn extract_code_block_spans_splits_fenced_and_indented_and_skips_mermaid() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let note = concat!(
            "# Demo\n\n",
            "Intro paragraph.\n\n",
            "```python\n",
            "def greet(name: str) -> str:\n",
            "    return f\"hi {name}\"\n",
            "```\n\n",
            "```\n",
            "plain_fence_value = 7\n",
            "```\n\n",
            "    indented_line = 99\n\n",
            "```mermaid\n",
            "flowchart LR\n",
            "  A --> B\n",
            "```\n"
        );
        std::fs::write(vault.join("CodeDemo.md"), note).unwrap();

        let core = hortus_ffi::WorkspaceCore::in_directories(
            tmp.path().join("cfg").to_string_lossy().into_owned(),
            tmp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let session = core
            .open_document(vault.to_string_lossy().into_owned(), "CodeDemo.md".into())
            .unwrap();
        let wire = session.reading_model().unwrap();
        let model = DecodedReadingModel::decode(&wire).unwrap();
        let disp_mapper = Utf16Mapper::new(&model.text);
        let src_mapper = Utf16Mapper::new(note);
        let block_starts: Vec<usize> = model
            .blocks
            .iter()
            .map(|b| b.display_start as usize)
            .collect();

        let extracted = extract_code_block_spans(
            &model,
            &model.text,
            note,
            &block_starts,
            &disp_mapper,
            &src_mapper,
        );
        assert_eq!(
            extracted.len(),
            3,
            "should extract fenced python, unlabeled fenced, and indented code blocks while skipping mermaid"
        );
        assert_eq!(extracted[0].language.as_deref(), Some("python"));
        assert!(extracted[0].code.contains("def greet(name: str) -> str:"));
        assert_eq!(extracted[1].language, None);
        assert_eq!(extracted[1].code, "plain_fence_value = 7");
        assert_eq!(extracted[2].language, None);
        assert!(extracted[2].code.contains("indented_line = 99"));
        assert!(
            extracted.iter().all(|b| !b.code.contains("flowchart LR")),
            "mermaid diagram block must not be turned into a code card"
        );
    }

    #[test]
    fn l17b_f19_display_math_uses_absolute_source_start() {
        crate::editor::live_preview::tests::run_on_gtk_test_thread(
            "l17b_f19_display_math_uses_absolute_source_start",
            || {
                let note = "# Preamble Heading\n\nFirst paragraph with enough UTF-16 length to clearly distinguish absolute vs doubled offsets.\n\nSecond paragraph before math.\n\n$$\nx^2 + y^2 = z^2\n$$\n\n## Trailing Section\n\nBody after math.\n";
                let tmp = tempfile::tempdir().unwrap();
                let vault = tmp.path().join("vault");
                std::fs::create_dir_all(&vault).unwrap();
                std::fs::write(vault.join("math.md"), note).unwrap();

                let core = hortus_ffi::WorkspaceCore::in_directories(
                    tmp.path().join("cfg").to_string_lossy().into_owned(),
                    tmp.path().join("cache").to_string_lossy().into_owned(),
                )
                .unwrap();
                let vault_root = vault.to_string_lossy().into_owned();
                let handle = core.open_vault(vault_root.clone()).unwrap();
                let session = core
                    .open_document(vault_root.clone(), "math.md".into())
                    .unwrap();
                let engine = hortus_ffi::DiagramEngine::new().unwrap();
                let math_service = Arc::new(crate::render::math::MathRenderService::new());

                let prepared = crate::reading::prepare_reading_note_bg(
                    &crate::reading::PrepareReadingRequest {
                        note_path: "math.md".into(),
                        vault_root: vault_root.clone(),
                        session,
                        handle: Some(Arc::clone(&handle)),
                        core: Arc::clone(&core),
                        diagram_engine: Arc::clone(&engine),
                        math_service: Arc::clone(&math_service),
                        content_width: 720.0,
                        font_size: 16.0,
                        dark: false,
                        main_thread: std::thread::current().id(),
                    },
                )
                .unwrap();

                let env = crate::reading::ReadingEnv {
                    note_path: "math.md".into(),
                    shared_note_path: Rc::new(std::cell::RefCell::new("math.md".into())),
                    vault_root,
                    handle: Some(handle),
                    core,
                    diagram_engine: engine,
                    math_service,
                    content_width: 720.0,
                    font_size: 16.0,
                    ancestors: vec!["math.md".into()],
                    parent_window: None,
                    scrolled: None,
                    callbacks: crate::render::embed::EmbedCallbacks {
                        on_open_note: Rc::new(|_, _| {}),
                        on_open_external: Rc::new(|_| {}),
                        on_open_tag: Rc::new(|_| {}),
                        on_export_diagram: Rc::new(|_, _| {}),
                        on_open_focus: Rc::new(|_, _| {}),
                    },
                    on_double_click: None,
                    on_open_tag: Rc::new(|_| {}),
                };
                let embed_builder = crate::reading::surface::make_embed_body_builder();
                let assembled = assemble_reading_segments(
                    &prepared.model,
                    &prepared.source_text,
                    prepared.knowledge.as_ref(),
                    &prepared.diagrams,
                    &prepared.math,
                    &prepared.media,
                    &prepared.embeds,
                    &env,
                    Rc::new(|_, _, _| {}),
                    Rc::new(|_, _| {}),
                    &embed_builder,
                );

                let expected_math_u16 =
                    note[..note.find("$$").unwrap()].encode_utf16().count() as u64;
                let trailing_h2_u16 = note[..note.find("## Trailing Section").unwrap()]
                    .encode_utf16()
                    .count() as u64;
                let math_seg = assembled
                    .iter()
                    .find_map(|s| match s {
                        AssembledSegment::DisplayMath {
                            source_start,
                            source_end,
                            ..
                        } => Some((*source_start, *source_end)),
                        _ => None,
                    })
                    .expect("expected DisplayMath segment");
                assert_eq!(
                    math_seg.0, expected_math_u16,
                    "DisplayMath source_start must be document-absolute UTF-16 offset, not doubled"
                );
                assert!(
                    math_seg.1 <= trailing_h2_u16,
                    "DisplayMath source_end ({}) must precede trailing heading ({trailing_h2_u16})",
                    math_seg.1
                );
            },
        );
    }
}
