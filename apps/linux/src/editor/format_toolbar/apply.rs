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

const LOCAL_FORMAT_THRESHOLD_CHARS: usize = 64 * 1024;
const LOCAL_FORMAT_CONTEXT_LINES: i32 = 32;

fn utf16_offset_to_char_in_str(text: &str, u16_target: usize) -> usize {
    let mut u16_acc = 0usize;
    let mut chars = 0usize;
    for ch in text.chars() {
        let len = ch.len_utf16();
        if u16_acc + len > u16_target {
            break;
        }
        u16_acc += len;
        chars += 1;
    }
    chars
}

/// 在目标 `GtkTextBuffer` 上原子应用 `CORE-02` 格式补丁（严格单步原生 Undo），
/// 并在落补丁前触发可选折叠块安全展开钩子，最后直接由局部替换增量精准还原新选区（零二次整文复制）。
pub fn apply_format_to_buffer(
    buffer: &gtk4::TextBuffer,
    action: MarkdownFormatAction,
    before_mutate_lines: Option<&dyn Fn(usize, usize)>,
) -> bool {
    let total_chars = buffer.char_count().max(0) as usize;
    let (sel_start, sel_end) = buffer_selection_chars(buffer);
    let sel_start = sel_start.min(total_chars);
    let sel_end = sel_end.min(total_chars);

    let (slice_start_char, text) = if total_chars > LOCAL_FORMAT_THRESHOLD_CHARS {
        let sel_start_it = buffer.iter_at_offset(sel_start as i32);
        let table = buffer.tag_table();
        if table
            .lookup("frontmatter")
            .is_some_and(|tag| sel_start_it.has_tag(&tag))
            || table
                .lookup("codeblock")
                .is_some_and(|tag| sel_start_it.has_tag(&tag))
        {
            return false;
        }
        let sel_end_it = buffer.iter_at_offset(sel_end as i32);
        let total_lines = buffer.line_count().max(1);
        let win_start_line = (sel_start_it.line() - LOCAL_FORMAT_CONTEXT_LINES).max(0);
        let win_end_line = (sel_end_it.line() + LOCAL_FORMAT_CONTEXT_LINES).min(total_lines - 1);
        let win_start_it = buffer
            .iter_at_line(win_start_line)
            .unwrap_or_else(|| buffer.start_iter());
        let mut win_end_it = buffer
            .iter_at_line(win_end_line)
            .unwrap_or_else(|| buffer.end_iter());
        if !win_end_it.ends_line() {
            win_end_it.forward_to_line_end();
        }
        (
            win_start_it.offset().max(0) as usize,
            buffer.text(&win_start_it, &win_end_it, true).to_string(),
        )
    } else {
        (
            0usize,
            buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string(),
        )
    };

    let mapper = Utf16Mapper::new(&text);
    let local_sel_start = sel_start.saturating_sub(slice_start_char);
    let local_sel_end = sel_end.saturating_sub(slice_start_char);
    let sel_start_u16 = mapper.char_to_utf16(local_sel_start.min(mapper.char_len())) as u64;
    let sel_end_u16 = mapper.char_to_utf16(local_sel_end.min(mapper.char_len())) as u64;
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
    let rep_start_local = mapper.utf16_to_char(rep_start_u16 as usize);
    let rep_end_local = mapper.utf16_to_char(rep_end_u16 as usize);
    let rep_start_char = slice_start_char
        .saturating_add(rep_start_local)
        .min(total_chars);
    let rep_end_char = slice_start_char
        .saturating_add(rep_end_local)
        .min(total_chars);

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

    let rep_new_u16 = edit.replacement.encode_utf16().count() as u64;
    let rep_new_chars = edit.replacement.chars().count();
    let rep_old_u16 = rep_end_u16.saturating_sub(rep_start_u16);
    let map_post_u16 = |u: u64| -> usize {
        if u <= rep_start_u16 {
            slice_start_char.saturating_add(mapper.utf16_to_char(u as usize))
        } else if u <= rep_start_u16.saturating_add(rep_new_u16) {
            let inside_u16 = (u - rep_start_u16) as usize;
            slice_start_char
                .saturating_add(rep_start_local)
                .saturating_add(utf16_offset_to_char_in_str(&edit.replacement, inside_u16))
        } else {
            let pre_u16 = u.saturating_sub(rep_new_u16).saturating_add(rep_old_u16) as usize;
            let pre_char = mapper.utf16_to_char(pre_u16);
            slice_start_char
                .saturating_add(rep_start_local)
                .saturating_add(rep_new_chars)
                .saturating_add(pre_char.saturating_sub(rep_end_local))
        }
    };

    let new_total = buffer.char_count().max(0) as usize;
    let new_start = map_post_u16(edit.selection_start).min(new_total);
    let new_end = map_post_u16(edit.selection_end).min(new_total);
    let ins_it = buffer.iter_at_offset(new_end as i32);
    let bound_it = buffer.iter_at_offset(new_start as i32);
    buffer.select_range(&ins_it, &bound_it);
    true
}
