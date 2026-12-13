// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 共享 UTF-16 ↔ Unicode 字符坐标映射、后台格式上下文计算与单步原生 Undo 缓冲区补丁应用。

use crate::core::Utf16Mapper;
use gtk4::prelude::*;
use hortus_ffi::{MarkdownFormatAction, MarkdownFormatContext};

/// 读取 `GtkTextBuffer` 当前有序字符选区 `(sel_start_char, sel_end_char)`。
pub fn buffer_selection_chars(buffer: &gtk4::TextBuffer) -> (usize, usize) {
    let ins = buffer.iter_at_mark(&buffer.get_insert()).offset().max(0) as usize;
    let bound = buffer
        .iter_at_mark(&buffer.selection_bound())
        .offset()
        .max(0) as usize;
    (ins.min(bound), ins.max(bound))
}

/// 在后台线程按字符选区查询 `CORE-02` 光标格式上下文；表格格内编辑态强制补齐表格约束位。
pub fn compute_format_context_for_chars(
    text: String,
    sel_start_char: usize,
    sel_end_char: usize,
    is_table_cell: bool,
) -> MarkdownFormatContext {
    let mapper = Utf16Mapper::new(&text);
    let u16_start = mapper.char_to_utf16(sel_start_char) as u64;
    let u16_end = mapper.char_to_utf16(sel_end_char) as u64;
    let mut ctx = hortus_ffi::markdown_format_context(text, u16_start, u16_end);
    if is_table_cell {
        ctx.frontmatter = false;
        ctx.code_block = false;
        ctx.math_block = false;
        ctx.table = true;
        ctx.block_formatting_disabled = true;
        ctx.formatting_disabled = false;
    }
    ctx
}

/// 在目标 `GtkTextBuffer` 上原子应用 `CORE-02` 格式补丁（严格单步原生 Undo），
/// 并在落补丁前触发可选折叠块安全展开钩子，最后精准还原新选区。
pub fn apply_format_to_buffer(
    buffer: &gtk4::TextBuffer,
    action: MarkdownFormatAction,
    before_mutate_lines: Option<&dyn Fn(usize, usize)>,
) -> bool {
    let text = buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), true)
        .to_string();
    let total_chars = buffer.char_count().max(0) as usize;
    let (sel_start, sel_end) = buffer_selection_chars(buffer);
    let mapper = Utf16Mapper::new(&text);
    let sel_start_u16 = mapper.char_to_utf16(sel_start.min(total_chars)) as u64;
    let sel_end_u16 = mapper.char_to_utf16(sel_end.min(total_chars)) as u64;
    let edit = hortus_ffi::apply_markdown_format(text, sel_start_u16, sel_end_u16, action);
    if !edit.changed {
        return false;
    }

    let max_u16 = mapper.char_to_utf16(mapper.char_len()) as u64;
    let rep_start_u16 = edit.replace_start.min(max_u16);
    let rep_end_u16 = edit
        .replace_start
        .saturating_add(edit.replace_length)
        .min(max_u16);
    let rep_start_char = mapper
        .utf16_to_char(rep_start_u16 as usize)
        .min(total_chars);
    let rep_end_char = mapper.utf16_to_char(rep_end_u16 as usize).min(total_chars);

    if let Some(hook) = before_mutate_lines {
        let start_line = buffer.iter_at_offset(rep_start_char as i32).line().max(0) as usize;
        let end_line = buffer.iter_at_offset(rep_end_char as i32).line().max(0) as usize;
        hook(start_line, end_line);
    }

    buffer.begin_user_action();
    let mut s_it = buffer.iter_at_offset(rep_start_char as i32);
    let mut e_it = buffer.iter_at_offset(rep_end_char as i32);
    if rep_end_char > rep_start_char {
        buffer.delete(&mut s_it, &mut e_it);
    }
    if !edit.replacement.is_empty() {
        buffer.insert(&mut s_it, &edit.replacement);
    }
    buffer.end_user_action();

    let new_text = buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), true)
        .to_string();
    let new_mapper = Utf16Mapper::new(&new_text);
    let new_total = buffer.char_count().max(0) as usize;
    let new_start = new_mapper
        .utf16_to_char(edit.selection_start as usize)
        .min(new_total);
    let new_end = new_mapper
        .utf16_to_char(edit.selection_end as usize)
        .min(new_total);
    let ins_it = buffer.iter_at_offset(new_end as i32);
    let bound_it = buffer.iter_at_offset(new_start as i32);
    buffer.select_range(&ins_it, &bound_it);
    true
}
