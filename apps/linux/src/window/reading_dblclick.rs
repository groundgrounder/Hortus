// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 阅读态全元素双击进入编辑与零跳动保锚事务：
//! - 统一承接正文/标题/列表/引用/Callout/行内公式、代码块、表格单元格与全部块级元素的双击意图；
//! - 校验 `(note_path, reading_revision, surface_id)` 同版快照，彻底防止过时异步表面或快速切页错跳偏移；
//! - 非源码模式下代码块与表格保持卡片折叠直接激活原位编辑，其余元素与源码/降级场景精准落光标并实测零跳动。

use crate::core::Utf16Mapper;
use crate::editor::code_block_editor::FencedCodeModel;
use crate::window::mode_anchor::{
    EditAnchorMeasure, ModeSwitchAnchor, choose_edit_cursor_char,
    launch_reading_dblclick_anchor_sync, launch_source_mode_anchor_sync,
};
use crate::window::shell::WindowInner;
use gtk4::prelude::*;
use std::rc::Rc;

/// 阅读态双击目标类型与精准落点载荷。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadingDoubleClickTarget {
    /// 段落、标题、列表、引用、Callout、行内公式（精准源字节偏移）。
    Prose {
        exact_source_byte: u64,
    },
    /// 代码块（正文点击携带内层 `TextView` 精确字符偏移；顶栏非按钮区为 `Some(0)`）。
    CodeBlock {
        inner_char_offset: Option<usize>,
    },
    /// 表格单元格（精确 `(row, col)`）。
    TableCell {
        row: usize,
        col: usize,
    },
    /// 块级公式、图片、Mermaid、嵌入笔记、Frontmatter、水平分隔线。
    SourceBlock,
    DiagramNode {
        first_line: u32,
        last_line: u32,
    },
}

/// 统一结构化阅读态双击意图，携带同版快照凭证与实测相对视口顶部像素 Y。
#[derive(Clone, Debug, PartialEq)]
pub struct ReadingDoubleClickRequest {
    pub note_path: String,
    pub reading_revision: u64,
    pub surface_id: u64,
    pub source_byte_start: u64,
    pub source_byte_end: u64,
    pub viewport_offset_y: f64,
    pub target: ReadingDoubleClickTarget,
}

/// 将任意字节偏移安全向下对齐至 UTF-8 字符边界。
pub fn clamp_utf8_boundary(text: &str, byte_off: u64) -> usize {
    let mut b = (byte_off as usize).min(text.len());
    while b > 0 && !text.is_char_boundary(b) {
        b -= 1;
    }
    b
}

fn byte_offset_of_char(s: &str, char_idx: usize) -> usize {
    s.char_indices().nth(char_idx).map_or(s.len(), |(b, _)| b)
}

fn strip_reading_list_symbol_prefix(s: &str) -> Option<(usize, &str)> {
    let mut chars = s.chars();
    let first = chars.next()?;
    if matches!(first, '•' | '◦' | '▪' | '☐' | '☑') {
        let rest = chars.as_str();
        if let Some(after_sp) = rest.strip_prefix(' ') {
            return Some((2, after_sp));
        }
        return Some((1, rest));
    }
    None
}

/// 将阅读态文本段内的局部字符偏移 `rel_char` 精确映射为源码字节偏移：
/// - `disp_slice == src_slice` 时 1:1 精确映射（覆盖多字节中文与 4 字节 emoji）；
/// - 含行内/块级语法剥离（如 `**粗体**`、`==高亮==`、`# 标题`、`> 引用`）时按子串精确回推；
/// - 含阅读态列表符号替换（`• ` / `◦ ` / `▪ ` / `☐ ` / `☑ `）时剥除符号后精确匹配正文；
/// - 多行或复杂转义段先定位同源行再回推，确保严格落在对应源行有效 UTF-8 边界。
pub fn map_display_char_to_source_byte(
    disp_slice: &str,
    rel_char: usize,
    src_slice: &str,
    src_byte_start: u64,
) -> u64 {
    if src_slice.is_empty() {
        return src_byte_start;
    }
    if disp_slice.is_empty() {
        return src_byte_start;
    }

    // 1. 完全 1:1 对齐段（覆盖中文与 emoji）
    if disp_slice == src_slice {
        return src_byte_start + byte_offset_of_char(src_slice, rel_char) as u64;
    }

    // 2. 源码包含完整显示段（如 **粗体** / ==高亮== / `code` / ## 标题 / > 引用）
    if let Some(inner_b) = src_slice.find(disp_slice) {
        return src_byte_start + (inner_b + byte_offset_of_char(disp_slice, rel_char)) as u64;
    }

    // 3. 列表符号替换段（• / ◦ / ▪ / ☐ / ☑）
    if let Some((prefix_chars, body)) = strip_reading_list_symbol_prefix(disp_slice) {
        if rel_char < prefix_chars {
            return src_byte_start;
        }
        if !body.is_empty()
            && let Some(inner_b) = src_slice.find(body)
        {
            let body_char = rel_char - prefix_chars;
            return src_byte_start + (inner_b + byte_offset_of_char(body, body_char)) as u64;
        }
    }

    // 4. 多行段：先按行对齐再对单行递归映射
    if disp_slice.contains('\n') && src_slice.contains('\n') {
        let mut acc_chars = 0usize;
        let mut target_line_idx = 0usize;
        let mut target_line_disp = "";
        let mut rel_in_line = 0usize;
        for (idx, line) in disp_slice.split_inclusive('\n').enumerate() {
            let line_chars = line.chars().count();
            if rel_char < acc_chars + line_chars
                || idx == disp_slice.split_inclusive('\n').count() - 1
            {
                target_line_idx = idx;
                target_line_disp = line.trim_end_matches(['\r', '\n']);
                rel_in_line = rel_char.saturating_sub(acc_chars);
                break;
            }
            acc_chars += line_chars;
        }
        let mut src_line_byte = 0usize;
        let mut matched_src_line: Option<(usize, &str)> = None;
        for (idx, sline) in src_slice.split_inclusive('\n').enumerate() {
            let trimmed = sline.trim_end_matches(['\r', '\n']);
            if idx == target_line_idx {
                matched_src_line = Some((src_line_byte, trimmed));
                break;
            }
            src_line_byte += sline.len();
        }
        if let Some((line_b, sline)) = matched_src_line {
            return map_display_char_to_source_byte(
                target_line_disp,
                rel_in_line,
                sline,
                src_byte_start + line_b as u64,
            );
        }
    }

    // 5. 行内局部锚点窗口匹配（处理转义字符或部分剥离语法）
    let disp_chars: Vec<char> = disp_slice.chars().collect();
    let clamped_rel = rel_char.min(disp_chars.len());
    for win_len in [4usize, 3, 2, 1] {
        if clamped_rel < disp_chars.len() && clamped_rel + win_len <= disp_chars.len() {
            let needle: String = disp_chars[clamped_rel..clamped_rel + win_len]
                .iter()
                .collect();
            if !needle.trim().is_empty()
                && let Some(pos) = src_slice.find(&needle)
            {
                return src_byte_start + pos as u64;
            }
        }
        if clamped_rel >= win_len {
            let needle: String = disp_chars[clamped_rel - win_len..clamped_rel]
                .iter()
                .collect();
            if !needle.trim().is_empty()
                && let Some(pos) = src_slice.find(&needle)
            {
                return src_byte_start + (pos + needle.len()) as u64;
            }
        }
    }

    // 6. 兜底按字符比例回推到有效 UTF-8 字符边界
    let src_char_count = src_slice.chars().count();
    let disp_char_count = disp_chars.len().max(1);
    let approx = ((clamped_rel * src_char_count) / disp_char_count).min(src_char_count);
    src_byte_start + byte_offset_of_char(src_slice, approx) as u64
}

/// 代码块降级到源码模式或不可原位编辑块（4 空格缩进 / 列表引用嵌套）时，
/// 将阅读代码卡内字符偏移精准映射到文档全局字符偏移。
pub fn resolve_code_block_fallback_source_char(
    source_text: &str,
    block_byte_start: usize,
    block_byte_end: usize,
    inner_char_offset: Option<usize>,
) -> usize {
    let mapper = Utf16Mapper::new(source_text);
    let b0 = clamp_utf8_boundary(source_text, block_byte_start as u64);
    let b1 = clamp_utf8_boundary(source_text, block_byte_end as u64).max(b0);
    let block_start_char = mapper.byte_to_char(b0);
    let Some(inner_off) = inner_char_offset else {
        return block_start_char;
    };
    let raw_slice = &source_text[b0..b1];
    if let Some(model) = FencedCodeModel::parse(raw_slice) {
        return (block_start_char + model.body_char_offset_to_source_offset(inner_off))
            .min(mapper.char_len());
    }

    // 4 空格缩进或容器嵌套代码块：逐行剥离单层代码缩进/容器前缀计算精确源码行与列
    let mut body_acc = 0usize;
    let mut src_char_acc = block_start_char;
    for raw_line in raw_slice.split_inclusive('\n') {
        let line_chars = raw_line.chars().count();
        let line_no_nl = raw_line.trim_end_matches(['\r', '\n']);
        let prefix_chars = strip_indented_code_prefix_chars(line_no_nl);
        let content_chars = line_no_nl.chars().count().saturating_sub(prefix_chars);
        let has_nl = raw_line.ends_with('\n');
        let display_line_len = content_chars + usize::from(has_nl);
        if inner_off <= body_acc + content_chars {
            let col = inner_off.saturating_sub(body_acc).min(content_chars);
            return (src_char_acc + prefix_chars + col).min(mapper.char_len());
        }
        body_acc += display_line_len;
        src_char_acc += line_chars;
    }
    block_start_char
}

fn strip_indented_code_prefix_chars(line: &str) -> usize {
    let mut chars = line.chars().peekable();
    let mut skipped = 0usize;
    // 跳过可选的引用前缀（如 `> `）
    while matches!(chars.peek(), Some(' ')) && skipped < 3 {
        chars.next();
        skipped += 1;
    }
    if matches!(chars.peek(), Some('>')) {
        chars.next();
        skipped += 1;
        if matches!(chars.peek(), Some(' ')) {
            chars.next();
            skipped += 1;
        }
    }
    // 剥离单层 4 空格或 1 制表符缩进
    if matches!(chars.peek(), Some('\t')) {
        skipped + 1
    } else {
        let mut spaces = 0usize;
        while spaces < 4 && matches!(chars.peek(), Some(' ')) {
            chars.next();
            spaces += 1;
        }
        skipped + spaces
    }
}

/// 表格降级到源码模式或不可原位编辑表时，将 `(row, col)` 精准定位至对应 GFM 源码行首。
pub fn resolve_table_fallback_source_char(
    source_text: &str,
    block_byte_start: usize,
    row: usize,
) -> usize {
    let mapper = Utf16Mapper::new(source_text);
    let b0 = clamp_utf8_boundary(source_text, block_byte_start as u64);
    let start_char = mapper.byte_to_char(b0);
    // GFM 表格第 0 行为表头，第 1 行为 `| --- |` 分隔行，第 row>=1 数据行对应源码偏移 `row + 1` 行
    let target_rel_line = if row == 0 { 0 } else { row + 1 };
    let mut byte_pos = b0;
    for (idx, line) in source_text[b0..].split_inclusive('\n').enumerate() {
        if idx == target_rel_line {
            return mapper.byte_to_char(byte_pos);
        }
        if line.trim().is_empty() {
            break;
        }
        byte_pos += line.len();
    }
    start_char
}

impl WindowInner {
    /// 统一处理阅读态全元素双击意图：校验同版快照、切入编辑态并按元素类型执行原位激活或精准源码定位零跳动保锚。
    pub fn handle_reading_double_click(self: &Rc<Self>, req: ReadingDoubleClickRequest) {
        if self.focus.is_open() || self.tab_overview.is_open() {
            return;
        }
        if !self.focus_visible_note(&req.note_path) {
            return;
        }

        if let ReadingDoubleClickTarget::DiagramNode {
            first_line,
            last_line,
        } = req.target
        {
            let valid = self
                .state
                .borrow()
                .tabs
                .get(&req.note_path)
                .is_some_and(|tab| {
                    !tab.editing
                        && !tab.source_mode
                        && tab.reading_loaded
                        && tab.source_loaded
                        && tab.reading_revision == req.reading_revision
                        && tab.edit_state.borrow().revision == req.reading_revision
                        && tab
                            .reading
                            .as_ref()
                            .is_some_and(|reading| reading.surface_id() == req.surface_id)
                });
            if valid {
                self.navigate_source_line(&req.note_path, first_line, Some(last_line), None, true);
            }
            return;
        }

        let validated = {
            let mut st = self.state.borrow_mut();
            let Some(tab) = st.tabs.get_mut(&req.note_path) else {
                return;
            };
            if tab.editing || tab.source_mode || !tab.reading_loaded || !tab.source_loaded {
                return;
            }
            let current_surface_id = tab.reading.as_ref().map(|r| r.surface_id());
            if current_surface_id != Some(req.surface_id) {
                return;
            }
            if tab.reading_revision != req.reading_revision {
                return;
            }
            let (edit_text, edit_rev) = {
                let edit = tab.edit_state.borrow();
                (edit.text.clone(), edit.revision)
            };
            if edit_rev != req.reading_revision {
                return;
            }

            tab.mode_anchor.cancel();
            tab.editing = true;
            tab.edit_scroll_gen = tab.edit_scroll_gen.wrapping_add(1);
            let inline_cards_allowed = !tab.source_mode
                && tab.is_markdown()
                && tab.live_preview.is_enabled()
                && tab.edit_view.is_editable();
            (
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.live_preview.clone(),
                tab.live_preview_blocks.clone(),
                tab.content_stack.clone(),
                tab.edit_host.clone(),
                tab.reading_viewport.width(),
                tab.find.clone(),
                tab.edit_scroll_gen,
                edit_text,
                inline_cards_allowed,
            )
        };

        let (
            edit_view,
            edit_buffer,
            live_preview,
            blocks,
            content_stack,
            edit_host,
            vp_w,
            find,
            scroll_gen,
            edit_text,
            inline_cards_allowed,
        ) = validated;

        live_preview.reset_preedit();
        let sync_w = if edit_host.width() > 0 {
            edit_host.width()
        } else if vp_w > 0 {
            vp_w
        } else {
            self.reading_viewport_width_hint(Some(&req.note_path))
        };
        edit_host.sync_margins_for_width(sync_w);
        let total_chars = edit_buffer.char_count().max(0) as usize;
        let mapper = Utf16Mapper::new(&edit_text);
        let b0 = clamp_utf8_boundary(&edit_text, req.source_byte_start);
        let b1 = clamp_utf8_boundary(&edit_text, req.source_byte_end).max(b0);
        let start_char = mapper.byte_to_char(b0).min(total_chars);
        let start_line = edit_buffer.iter_at_offset(start_char as i32).line().max(0) as usize;

        let try_inline_code = matches!(req.target, ReadingDoubleClickTarget::CodeBlock { .. })
            && inline_cards_allowed
            && blocks.has_editable_code_block_at_line(start_line);
        let try_inline_table = matches!(req.target, ReadingDoubleClickTarget::TableCell { .. })
            && inline_cards_allowed
            && blocks.has_editable_table_at_line(start_line);

        let fallback_target_char = match req.target {
            ReadingDoubleClickTarget::Prose { exact_source_byte } => {
                let tb = clamp_utf8_boundary(&edit_text, exact_source_byte);
                mapper.byte_to_char(tb).min(total_chars)
            }
            ReadingDoubleClickTarget::CodeBlock { inner_char_offset } => {
                resolve_code_block_fallback_source_char(&edit_text, b0, b1, inner_char_offset)
                    .min(total_chars)
            }
            ReadingDoubleClickTarget::TableCell { row, .. } => {
                resolve_table_fallback_source_char(&edit_text, b0, row).min(total_chars)
            }
            ReadingDoubleClickTarget::SourceBlock
            | ReadingDoubleClickTarget::DiagramNode { .. } => start_char,
        };

        // 切栈前先落位外层光标，避免首帧闪现旧光标或旧展开块
        let pre_cursor = if try_inline_code || try_inline_table {
            choose_edit_cursor_char(&edit_buffer, &blocks, start_char, false).min(total_chars)
        } else {
            fallback_target_char
        };
        let pre_it = edit_buffer.iter_at_offset(pre_cursor as i32);
        edit_buffer.place_cursor(&pre_it);

        content_stack.set_visible_child_name("edit");
        if find.is_open() || find.has_targets() {
            find.bind(&edit_view, &edit_buffer, edit_view.is_editable());
            find.recompute_if_open();
        }
        self.sync_active_tab_ui();

        let mut activated_inline = false;
        let mut anchor_char = fallback_target_char;
        let mut anchor_measure = EditAnchorMeasure::GlyphTop;

        if try_inline_code {
            let ReadingDoubleClickTarget::CodeBlock { inner_char_offset } = req.target else {
                unreachable!()
            };
            blocks.ensure_repositioned_now();
            if blocks.activate_code_block_at_line(
                start_line,
                inner_char_offset.map(|o| o as i32),
                false,
            ) {
                activated_inline = true;
                anchor_char = start_char;
                anchor_measure = EditAnchorMeasure::InlineCodeLine { inner_char_offset };
            }
        } else if try_inline_table {
            let ReadingDoubleClickTarget::TableCell { row, col } = req.target else {
                unreachable!()
            };
            blocks.ensure_repositioned_now();
            if blocks.activate_table_cell_at_line(start_line, row, col, false) {
                activated_inline = true;
                anchor_char = start_char;
                anchor_measure = EditAnchorMeasure::InlineTableCell { row, col };
            }
        }

        if !activated_inline {
            if try_inline_code || try_inline_table {
                let cursor_it = edit_buffer.iter_at_offset(fallback_target_char as i32);
                edit_buffer.place_cursor(&cursor_it);
            }
            anchor_char = fallback_target_char;
            anchor_measure = EditAnchorMeasure::GlyphTop;
            blocks.schedule_reposition();
            edit_view.grab_focus();
        }

        let anchor_utf16 = mapper.char_to_utf16(anchor_char) as u64;
        launch_reading_dblclick_anchor_sync(
            self,
            &req.note_path,
            anchor_char,
            ModeSwitchAnchor {
                source_utf16: anchor_utf16,
                viewport_offset_y: req.viewport_offset_y,
            },
            anchor_measure,
            scroll_gen,
        );
        self.sync_active_outline_highlight();
        self.persist_window_session();
    }

    /// 阅读态只读源码视图（`!editing && source_mode`）双击原位切入编辑态：
    /// 保持 `source_mode == true` 与当前 `edit_view` 滚动位置不变，按双击坐标精确落位光标并获焦。
    pub(crate) fn handle_readonly_source_double_click_at(
        self: &Rc<Self>,
        path: &str,
        x: f64,
        y: f64,
    ) -> bool {
        if self.focus.is_open() || self.tab_overview.is_open() {
            return false;
        }
        if !self.focus_visible_note(path) {
            return false;
        }

        let info = {
            let mut st = self.state.borrow_mut();
            let Some(tab) = st.tabs.get_mut(path) else {
                return false;
            };
            if !tab.is_readonly_source() || !tab.is_markdown() || !tab.source_loaded {
                return false;
            }
            let (bx, by) = tab.edit_view.window_to_buffer_coords(
                gtk4::TextWindowType::Widget,
                x.round() as i32,
                y.round() as i32,
            );
            let target_iter = tab
                .edit_view
                .iter_at_location(bx, by)
                .or_else(|| tab.edit_view.iter_at_position(bx, by).map(|(it, _)| it))
                .unwrap_or_else(|| tab.edit_view.line_at_y(by.max(0)).0);
            let target_char = target_iter.offset().clamp(0, tab.edit_buffer.char_count());
            let pixels = tab.edit_scrolled.vadjustment().value();
            let (caret, _) = tab.edit_view.cursor_locations(Some(&target_iter));
            let edit = tab.edit_state.borrow();
            let anchor = ModeSwitchAnchor {
                source_utf16: edit
                    .text
                    .chars()
                    .take(target_char as usize)
                    .map(char::len_utf16)
                    .sum::<usize>() as u64,
                viewport_offset_y: f64::from(caret.y() + tab.edit_view.top_margin()) - pixels,
            };
            let locked = edit.is_edit_locked();

            tab.mode_anchor.cancel();
            tab.editing = true;
            tab.edit_scroll_gen = tab.edit_scroll_gen.wrapping_add(1);
            (
                tab.edit_scroll_gen,
                target_char,
                anchor,
                locked,
                tab.edit_view.clone(),
                tab.edit_buffer.clone(),
                tab.live_preview.clone(),
                tab.find.clone(),
            )
        };

        let (scroll_gen, target_char, anchor, locked, edit_view, edit_buffer, live_preview, find) =
            info;

        live_preview.reset_preedit();
        edit_view.set_editable(!locked);
        edit_view.set_cursor_visible(true);
        let cursor_it = edit_buffer.iter_at_offset(target_char);
        edit_buffer.place_cursor(&cursor_it);

        if find.is_open() || find.has_targets() {
            find.bind(&edit_view, &edit_buffer, edit_view.is_editable());
            find.recompute_if_open();
        }

        self.sync_active_tab_ui();
        edit_view.grab_focus();

        launch_source_mode_anchor_sync(self, path, target_char as usize, anchor, scroll_gen, 16);

        self.sync_active_outline_highlight();
        self.persist_window_session();
        true
    }
}
