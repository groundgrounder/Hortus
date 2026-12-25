// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 编辑态原生代码块卡片原位编辑模型与控制器：
//! - `FencedCodeModel`：无损解析/序列化围栏代码块（保留反引号/波浪号、围栏长度、缩进、完整 info string、CRLF/LF），
//!   并在正文出现同字符围栏碰撞时自动扩容开闭围栏至 `max_body_run + 1`；
//! - `InlineCodeBlockEditor`：在既有 `CodeBlockCard` 上原位挂载单击激活（精准字符落点）、实时词法高亮、
//!   `Tab`/`Shift+Tab`/`Return` 自动缩进、首末行方向键穿出、中文 IME `preedit` 保护与 `Ctrl+Z`/`Ctrl+Shift+Z` 协同；
//! - 全程仅持弱引用，`teardown()` 彻底断开信号、移除控制器与防抖定时器，确保零引用循环。

use crate::render::code_block::{
    CodeBlockCard, apply_code_plain_only, apply_code_syntax_highlighting, extract_fence_language,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const INSTANT_HIGHLIGHT_MAX_BYTES: usize = 8 * 1024;
const FAST_DEBOUNCE_MAX_BYTES: usize = 32 * 1024;
const SLOW_DEBOUNCE_MAX_BYTES: usize = 128 * 1024;
const FAST_HIGHLIGHT_DEBOUNCE_MS: u64 = 45;
const SLOW_HIGHLIGHT_DEBOUNCE_MS: u64 = 180;

/// 无损围栏代码块纯文本模型（严格只接受顶级 0–3 空格缩进的 ```` ``` ```` / `~~~` 围栏块，豁免缩进代码块）。
pub(crate) fn is_undo_or_redo_shortcut(keyval: gdk::Key, state: gdk::ModifierType) -> bool {
    state.contains(gdk::ModifierType::CONTROL_MASK)
        && !state.intersects(
            gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK
                | gdk::ModifierType::META_MASK,
        )
        && matches!(
            keyval,
            gdk::Key::z | gdk::Key::Z | gdk::Key::y | gdk::Key::Y
        )
}

pub(crate) fn offer_history_key_to_ime(
    controller: &gtk4::EventControllerKey,
    view: &gtk4::TextView,
) -> glib::Propagation {
    if let Some(event) = controller.current_event() {
        view.im_context_filter_keypress(&event);
    }
    // If the IME declines the key, GTK would otherwise bubble a failed
    // inner undo to the outer TextView's native history action.
    glib::Propagation::Stop
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FencedCodeModel {
    fence_char: char,
    opening_fence_len: usize,
    closing_fence_len: usize,
    has_closing_fence: bool,
    opening_indent: String,
    body_indent: String,
    info_string: String,
    closing_indent: String,
    closing_trailing: String,
    line_ending: &'static str,
    trailing_newline: bool,
    had_zero_body_lines: bool,
    body: String,
}

impl FencedCodeModel {
    /// 从 `edit_buffer` 的块切片无损解析围栏代码块；非法输入或缩进代码块返回 `None`。
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.is_empty() {
            return None;
        }
        let line_ending = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let trailing_newline = raw.ends_with("\r\n") || raw.ends_with('\n');
        let trimmed_eof = raw
            .strip_suffix("\r\n")
            .or_else(|| raw.strip_suffix('\n'))
            .unwrap_or(raw);
        let lines: Vec<&str> = trimmed_eof
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        if lines.is_empty() {
            return None;
        }

        let open_line = lines[0];
        let indent_len = open_line.bytes().take_while(|&b| b == b' ').count();
        if indent_len > 3 {
            return None;
        }
        let rest = &open_line[indent_len..];
        let first_char = rest.chars().next()?;
        if first_char != '`' && first_char != '~' {
            return None;
        }
        let opening_fence_len = rest.chars().take_while(|&c| c == first_char).count();
        if opening_fence_len < 3 {
            return None;
        }
        let info_string = &rest[opening_fence_len..];
        // CommonMark 规范：反引号围栏的 info string 中不得包含反引号
        if first_char == '`' && info_string.contains('`') {
            return None;
        }

        let (has_closing_fence, closing_indent, closing_fence_len, closing_trailing, body_lines) =
            if lines.len() >= 2
                && let Some((c_indent, c_len, c_trail)) =
                    parse_closing_fence_line(lines[lines.len() - 1], first_char, opening_fence_len)
            {
                (true, c_indent, c_len, c_trail, &lines[1..lines.len() - 1])
            } else {
                (
                    false,
                    String::new(),
                    opening_fence_len,
                    String::new(),
                    &lines[1..],
                )
            };

        let opening_indent = open_line[..indent_len].to_string();
        let body_indent = if !opening_indent.is_empty()
            && !body_lines.is_empty()
            && body_lines
                .iter()
                .all(|l| l.is_empty() || l.starts_with(opening_indent.as_str()))
        {
            opening_indent.clone()
        } else {
            String::new()
        };

        let body = if body_indent.is_empty() {
            body_lines.join("\n")
        } else {
            body_lines
                .iter()
                .map(|l| l.strip_prefix(body_indent.as_str()).unwrap_or(l))
                .collect::<Vec<_>>()
                .join("\n")
        };

        Some(Self {
            fence_char: first_char,
            opening_fence_len,
            closing_fence_len,
            has_closing_fence,
            opening_indent,
            body_indent,
            info_string: info_string.to_string(),
            closing_indent,
            closing_trailing,
            line_ending,
            trailing_newline,
            had_zero_body_lines: body_lines.is_empty(),
            body,
        })
    }

    #[cfg(test)]
    pub fn fence_char(&self) -> char {
        self.fence_char
    }

    #[cfg(test)]
    pub fn opening_fence_len(&self) -> usize {
        self.opening_fence_len
    }

    pub fn has_closing_fence(&self) -> bool {
        self.has_closing_fence
    }

    pub fn language(&self) -> Option<String> {
        let fence: String = std::iter::repeat_n(self.fence_char, self.opening_fence_len).collect();
        let open_line = format!("{}{}{}", self.opening_indent, fence, self.info_string);
        extract_fence_language(&open_line)
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn set_body(&mut self, new_body: &str) -> bool {
        let normalized = normalize_body_line_endings(new_body);
        if normalized == self.body {
            return false;
        }
        self.had_zero_body_lines = normalized.is_empty();
        self.body = normalized;
        true
    }

    /// 计算序列化后的有效围栏长度：若正文内存在连续长度 `>= opening_fence_len` 的同字符围栏行，
    /// 自动扩容至 `max_body_run + 1`；无冲突时严格保持原长度不变。
    pub fn effective_fence_len(&self) -> usize {
        let max_run = max_fence_run_in_body(&self.body, self.fence_char);
        if max_run >= self.opening_fence_len {
            max_run + 1
        } else {
            self.opening_fence_len
        }
    }

    /// 序列化为完整 Markdown 围栏代码块文本。
    pub fn serialize(&self) -> String {
        let eff_open = self.effective_fence_len();
        let eff_close = if eff_open > self.opening_fence_len {
            eff_open.max(self.closing_fence_len)
        } else {
            self.closing_fence_len.max(eff_open)
        };
        let open_fence: String = std::iter::repeat_n(self.fence_char, eff_open).collect();
        let close_fence: String = std::iter::repeat_n(self.fence_char, eff_close).collect();

        let mut out = String::with_capacity(self.body.len() + 32);
        out.push_str(&self.opening_indent);
        out.push_str(&open_fence);
        out.push_str(&self.info_string);

        if !(self.body.is_empty() && self.had_zero_body_lines) {
            for line in self.body.split('\n') {
                out.push_str(self.line_ending);
                if !line.is_empty() && !self.body_indent.is_empty() {
                    out.push_str(&self.body_indent);
                }
                out.push_str(line);
            }
        }

        if self.has_closing_fence {
            out.push_str(self.line_ending);
            out.push_str(&self.closing_indent);
            out.push_str(&close_fence);
            out.push_str(&self.closing_trailing);
        }

        if self.trailing_newline {
            out.push_str(self.line_ending);
        }
        out
    }

    /// 将代码正文内的字符偏移映射为序列化围栏块内的精确字符偏移（供切入源码模式无缝交接光标与选区）。
    pub fn body_char_offset_to_source_offset(&self, body_char_off: usize) -> usize {
        let eff_open = self.effective_fence_len();
        let line_ending_chars = self.line_ending.chars().count();
        let mut src_off =
            self.opening_indent.chars().count() + eff_open + self.info_string.chars().count();
        if self.body.is_empty() && self.had_zero_body_lines {
            return src_off;
        }
        let body_indent_chars = self.body_indent.chars().count();
        let mut rem = body_char_off.min(self.body.chars().count());
        for (idx, line) in self.body.split('\n').enumerate() {
            src_off += line_ending_chars;
            let line_chars = line.chars().count();
            if !line.is_empty() {
                src_off += body_indent_chars;
            }
            if rem <= line_chars {
                return src_off + rem;
            }
            src_off += line_chars;
            // 消耗逻辑正文中的 '\n'
            rem = rem.saturating_sub(line_chars + 1);
            let _ = idx;
        }
        src_off
    }
}

fn parse_closing_fence_line(
    line: &str,
    fence_char: char,
    min_len: usize,
) -> Option<(String, usize, String)> {
    let indent_len = line.bytes().take_while(|&b| b == b' ').count();
    if indent_len > 3 {
        return None;
    }
    let rest = &line[indent_len..];
    let run = rest.chars().take_while(|&c| c == fence_char).count();
    if run < min_len {
        return None;
    }
    let trailing = &rest[run..];
    if !trailing.bytes().all(|b| b == b' ' || b == b'\t') {
        return None;
    }
    Some((line[..indent_len].to_string(), run, trailing.to_string()))
}

fn normalize_body_line_endings(input: &str) -> String {
    if !input.contains('\r') {
        return input.to_string();
    }
    input.replace("\r\n", "\n").replace('\r', "\n")
}

fn max_fence_run_in_body(body: &str, fence_char: char) -> usize {
    let mut max_run = 0usize;
    for line in body.split('\n') {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let run = trimmed.chars().take_while(|&c| c == fence_char).count();
        if run > max_run {
            max_run = run;
        }
    }
    max_run
}

/// 提取一行的前导空白缩进前缀（仅 `' '` 与 `'\t'`）。
pub fn leading_indent_prefix(line: &str) -> &str {
    let len = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    &line[..len]
}

/// 卡内 `Tab` 缩进：无选区或单行选区插入 4 个空格；多行选区时批量为选中各行行首插入 4 个空格。
pub fn apply_code_tab_indent(buffer: &gtk4::TextBuffer) {
    if let Some((start, end)) = buffer.selection_bounds() {
        let start_line = start.line();
        let mut end_line = end.line();
        if end_line > start_line && end.starts_line() {
            end_line -= 1;
        }
        if end_line > start_line {
            let start_off = start.offset();
            let end_off = end.offset();
            let line_count = end_line - start_line + 1;
            buffer.begin_user_action();
            for line in start_line..=end_line {
                if let Some(mut line_it) = buffer.iter_at_line(line) {
                    buffer.insert(&mut line_it, "    ");
                }
            }
            buffer.end_user_action();
            let new_start = buffer.iter_at_offset((start_off + 4).min(buffer.char_count()));
            let new_end =
                buffer.iter_at_offset((end_off + line_count * 4).min(buffer.char_count()));
            buffer.select_range(&new_start, &new_end);
            return;
        }
        buffer.begin_user_action();
        buffer.delete_selection(true, true);
        buffer.insert_at_cursor("    ");
        buffer.end_user_action();
        return;
    }

    buffer.begin_user_action();
    buffer.insert_at_cursor("    ");
    buffer.end_user_action();
}

/// 卡内 `Shift+Tab` 反缩进：移除当前行或选中各行行首最多 4 个空格或 1 个 `\t`。
pub fn apply_code_shift_tab_outdent(buffer: &gtk4::TextBuffer) {
    let (start_line, end_line, had_selection) =
        if let Some((start, end)) = buffer.selection_bounds() {
            let s = start.line();
            let mut e = end.line();
            if e > s && end.starts_line() {
                e -= 1;
            }
            (s, e, true)
        } else {
            let cur = buffer.iter_at_mark(&buffer.get_insert());
            let line = cur.line();
            (line, line, false)
        };

    let mut removals: Vec<(i32, i32)> = Vec::new();
    for line in start_line..=end_line {
        let Some(line_start) = buffer.iter_at_line(line) else {
            continue;
        };
        let mut probe = line_start;
        if !probe.ends_line() {
            let _ = probe.forward_to_line_end();
        }
        let line_text = buffer.text(&line_start, &probe, false);
        let remove_chars = if line_text.starts_with('\t') {
            1
        } else {
            line_text.chars().take(4).take_while(|&c| c == ' ').count() as i32
        };
        if remove_chars > 0 {
            removals.push((line, remove_chars));
        }
    }
    if removals.is_empty() {
        return;
    }

    buffer.begin_user_action();
    for (line, count) in removals {
        if let Some(mut s_it) = buffer.iter_at_line(line) {
            let mut e_it = s_it;
            e_it.forward_chars(count);
            buffer.delete(&mut s_it, &mut e_it);
        }
    }
    buffer.end_user_action();

    if had_selection
        && let (Some(sel_s), Some(mut sel_e)) = (
            buffer.iter_at_line(start_line),
            buffer.iter_at_line(end_line),
        )
    {
        if !sel_e.ends_line() {
            let _ = sel_e.forward_to_line_end();
        }
        buffer.select_range(&sel_s, &sel_e);
    }
}

/// 卡内 `Return` 自动续缩进：延续当前行光标之前的前导空白（空格或制表符）。
pub fn apply_code_auto_indent_return(buffer: &gtk4::TextBuffer) {
    let cursor = buffer.iter_at_mark(&buffer.get_insert());
    let anchor = if let Some((sel_s, _)) = buffer.selection_bounds() {
        sel_s
    } else {
        cursor
    };
    let indent = if let Some(line_start) = buffer.iter_at_line(anchor.line()) {
        let before_cursor = buffer.text(&line_start, &anchor, false);
        leading_indent_prefix(&before_cursor).to_string()
    } else {
        String::new()
    };

    buffer.begin_user_action();
    if buffer.has_selection() {
        buffer.delete_selection(true, true);
    }
    let insertion = format!("\n{indent}");
    buffer.insert_at_cursor(&insertion);
    buffer.end_user_action();
}

/// 根据 `GtkTextView` 控件坐标计算最精确的光标 `TextIter`（含行尾空白与右半字符对齐）。
pub fn iter_for_widget_point(text_view: &gtk4::TextView, x: f64, y: f64) -> gtk4::TextIter {
    let buffer = text_view.buffer();
    let (buf_x, buf_y) = text_view.window_to_buffer_coords(
        gtk4::TextWindowType::Widget,
        x.round() as i32,
        y.round() as i32,
    );
    if let Some((mut it, trailing)) = text_view.iter_at_position(buf_x, buf_y) {
        if trailing > 0 {
            it.forward_chars(trailing);
        }
        return it;
    }
    if let Some(it) = text_view.iter_at_location(buf_x, buf_y) {
        return it;
    }
    let (mut line_it, _) = text_view.line_at_y(buf_y.max(0));
    if !line_it.ends_line() {
        let _ = line_it.forward_to_line_end();
    }
    let _ = buffer;
    line_it
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeBlockKeyAction {
    UpEdge,
    DownEdge,
    Escape,
    UndoExternal,
    RedoExternal,
}

type CodeCanEditCb = Rc<dyn Fn() -> bool>;
type CodeActivateCb = Rc<dyn Fn(u64, Option<i32>)>;
type CodeKeyCb = Rc<dyn Fn(u64, CodeBlockKeyAction) -> bool>;
type CodeFocusOutCb = Rc<dyn Fn(u64)>;
type CodeChangedCb = Rc<dyn Fn(u64, bool)>;
type CodePreeditEndedCb = Rc<dyn Fn(u64)>;

#[derive(Clone)]
pub struct CodeCardCallbacks {
    pub can_edit: CodeCanEditCb,
    pub on_activate: CodeActivateCb,
    pub on_key: CodeKeyCb,
    pub on_focus_out: CodeFocusOutCb,
    pub on_content_changed: CodeChangedCb,
    pub on_preedit_ended: CodePreeditEndedCb,
}

struct InlineCodeBlockEditorInner {
    block_id: u64,
    card: CodeBlockCard,
    editing: Cell<bool>,
    preedit_active: Cell<bool>,
    last_line_count: Cell<i32>,
    pending_rehighlight: Cell<bool>,
    rehighlight_source: RefCell<Option<glib::SourceId>>,
    callbacks: RefCell<Option<CodeCardCallbacks>>,
    buffer_changed_id: RefCell<Option<glib::SignalHandlerId>>,
    preedit_changed_id: RefCell<Option<glib::SignalHandlerId>>,
    unmap_id: RefCell<Option<glib::SignalHandlerId>>,
    controllers: RefCell<Vec<(glib::WeakRef<gtk4::Widget>, gtk4::EventController)>>,
}

impl Drop for InlineCodeBlockEditorInner {
    fn drop(&mut self) {
        if let Some(src) = self.rehighlight_source.borrow_mut().take() {
            src.remove();
        }
    }
}

/// 编辑态代码块原位编辑器包装：复用原生 `CodeBlockCard` 视觉外壳与词法高亮表，
/// 在编辑态提供单击精准落点激活、实时词法高亮、代码缩进/续行/边界穿行、IME 保护与零泄漏卸载。
#[derive(Clone)]
pub struct InlineCodeBlockEditor {
    inner: Rc<InlineCodeBlockEditorInner>,
}

impl InlineCodeBlockEditor {
    pub fn attach(block_id: u64, card: CodeBlockCard, callbacks: CodeCardCallbacks) -> Self {
        let initial_lines = card.buffer().line_count();
        let inner = Rc::new(InlineCodeBlockEditorInner {
            block_id,
            card: card.clone(),
            editing: Cell::new(false),
            preedit_active: Cell::new(false),
            last_line_count: Cell::new(initial_lines),
            pending_rehighlight: Cell::new(false),
            rehighlight_source: RefCell::new(None),
            callbacks: RefCell::new(Some(callbacks)),
            buffer_changed_id: RefCell::new(None),
            preedit_changed_id: RefCell::new(None),
            unmap_id: RefCell::new(None),
            controllers: RefCell::new(Vec::new()),
        });

        let tv = card.text_view().clone();
        let buffer = card.buffer().clone();

        // 1. 单击代码区原位激活编辑并精准落点（避开复制/铅笔工具区与顶栏）
        {
            let click = gtk4::GestureClick::new();
            click.set_button(1);
            click.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak_inner = Rc::downgrade(&inner);
            let weak_tv = tv.downgrade();
            click.connect_pressed(move |_, n_press, x, y| {
                if n_press != 1 {
                    return;
                }
                let (Some(inner), Some(tv)) = (weak_inner.upgrade(), weak_tv.upgrade()) else {
                    return;
                };
                if inner.editing.get() {
                    return;
                }
                // 确认点击未落在悬浮工具胶囊/按钮上（无顶栏代码块右上角有 Overlay 工具区）
                if let Some(picked) = tv.pick(x, y, gtk4::PickFlags::DEFAULT)
                    && (picked.ancestor(gtk4::Button::static_type()).is_some()
                        || picked == inner.card.tools_box().clone().upcast::<gtk4::Widget>()
                        || picked.is_ancestor(inner.card.tools_box()))
                {
                    return;
                }
                let can_edit = inner
                    .callbacks
                    .borrow()
                    .as_ref()
                    .is_some_and(|c| (c.can_edit)());
                if !can_edit {
                    return;
                }
                let target_iter = iter_for_widget_point(&tv, x, y);
                let char_off = target_iter.offset();
                let on_activate = inner
                    .callbacks
                    .borrow()
                    .as_ref()
                    .map(|c| c.on_activate.clone());
                if let Some(cb) = on_activate {
                    cb(inner.block_id, Some(char_off));
                }
            });
            tv.add_controller(click.clone());
            inner
                .controllers
                .borrow_mut()
                .push((tv.upcast_ref::<gtk4::Widget>().downgrade(), click.upcast()));
        }

        // 2. IME preedit-changed 监听（中文/CJK 选词期间严禁拦截组合键；组合态归空时通知宿主补挂空闲同步）
        {
            let weak_inner = Rc::downgrade(&inner);
            let id = tv.connect_preedit_changed(move |_, preedit| {
                if let Some(inner) = weak_inner.upgrade() {
                    let was_active = inner.preedit_active.replace(!preedit.is_empty());
                    if was_active && preedit.is_empty() && inner.editing.get() {
                        let on_end = inner
                            .callbacks
                            .borrow()
                            .as_ref()
                            .map(|c| c.on_preedit_ended.clone());
                        if let Some(cb) = on_end {
                            cb(inner.block_id);
                        }
                    }
                }
            });
            *inner.preedit_changed_id.borrow_mut() = Some(id);
        }

        // 3. Capture 阶段键盘导航：Tab / Shift+Tab / Return / Up / Down / Esc / Ctrl+Z / Ctrl+Shift+Z
        {
            let key_ctrl = gtk4::EventControllerKey::new();
            key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let weak_inner = Rc::downgrade(&inner);
            let weak_tv = tv.downgrade();
            key_ctrl.connect_key_pressed(move |controller, keyval, _, state| {
                let (Some(inner), Some(tv)) = (weak_inner.upgrade(), weak_tv.upgrade()) else {
                    return glib::Propagation::Proceed;
                };
                if inner.preedit_active.get() && is_undo_or_redo_shortcut(keyval, state) {
                    return offer_history_key_to_ime(controller, &tv);
                }
                Self::handle_key_pressed_inner(&inner, &tv, keyval, state)
            });
            tv.add_controller(key_ctrl.clone());
            inner.controllers.borrow_mut().push((
                tv.upcast_ref::<gtk4::Widget>().downgrade(),
                key_ctrl.upcast(),
            ));
        }

        // 4. 失焦与 unmap 监听：强制归零 preedit_active，并在焦点离开卡片时通知宿主提交收起
        {
            let weak_inner = Rc::downgrade(&inner);
            let id = tv.connect_unmap(move |_| {
                if let Some(inner) = weak_inner.upgrade() {
                    inner.preedit_active.set(false);
                }
            });
            *inner.unmap_id.borrow_mut() = Some(id);
        }
        {
            let focus_ctrl = gtk4::EventControllerFocus::new();
            let weak_inner = Rc::downgrade(&inner);
            focus_ctrl.connect_leave(move |_| {
                let Some(inner) = weak_inner.upgrade() else {
                    return;
                };
                inner.preedit_active.set(false);
                if !inner.editing.get() {
                    return;
                }
                let on_focus_out = inner
                    .callbacks
                    .borrow()
                    .as_ref()
                    .map(|c| c.on_focus_out.clone());
                if let Some(cb) = on_focus_out {
                    cb(inner.block_id);
                }
            });
            tv.add_controller(focus_ctrl.clone());
            inner.controllers.borrow_mut().push((
                tv.upcast_ref::<gtk4::Widget>().downgrade(),
                focus_ctrl.upcast(),
            ));
        }

        // 5. 文本变更：原地重刷词法高亮（不触碰原生撤销栈）并通知宿主同步高度与空闲写回
        {
            let weak_inner = Rc::downgrade(&inner);
            let id = buffer.connect_changed(move |buf| {
                let Some(inner) = weak_inner.upgrade() else {
                    return;
                };
                if !inner.editing.get() {
                    return;
                }
                Self::schedule_rehighlight_inner(&inner, buf);
                let new_lines = buf.line_count();
                let line_count_changed = inner.last_line_count.replace(new_lines) != new_lines;
                let on_changed = inner
                    .callbacks
                    .borrow()
                    .as_ref()
                    .map(|c| c.on_content_changed.clone());
                if let Some(cb) = on_changed {
                    cb(inner.block_id, line_count_changed);
                }
            });
            *inner.buffer_changed_id.borrow_mut() = Some(id);
        }

        Self { inner }
    }

    pub fn card(&self) -> &CodeBlockCard {
        &self.inner.card
    }

    pub fn is_preedit_active(&self) -> bool {
        self.inner.preedit_active.get()
    }

    #[cfg(test)]
    pub fn set_preedit_active_for_test(&self, active: bool) {
        let was_active = self.inner.preedit_active.replace(active);
        if was_active && !active && self.inner.editing.get() {
            let on_end = self
                .inner
                .callbacks
                .borrow()
                .as_ref()
                .map(|c| c.on_preedit_ended.clone());
            if let Some(cb) = on_end {
                cb(self.inner.block_id);
            }
        }
    }

    pub fn contains_widget(&self, widget: &gtk4::Widget) -> bool {
        self.inner.card.contains_widget(widget)
    }

    pub fn current_code(&self) -> String {
        self.inner.card.code_text()
    }

    pub fn selection_char_offsets(&self) -> (usize, usize) {
        let buf = self.inner.card.buffer();
        let ins = buf.iter_at_mark(&buf.get_insert()).offset().max(0) as usize;
        let bound = buf.iter_at_mark(&buf.selection_bound()).offset().max(0) as usize;
        (ins, bound)
    }

    pub fn last_line_char_offset(&self) -> i32 {
        let buf = self.inner.card.buffer();
        let last_line = (buf.line_count() - 1).max(0);
        buf.iter_at_line(last_line)
            .map(|mut it| {
                if !it.ends_line() {
                    let _ = it.forward_to_line_end();
                }
                it.offset()
            })
            .unwrap_or_else(|| buf.char_count())
    }

    /// 激活卡片内原位直接编辑，重置本地撤销栈并将光标精确落到指定字符偏移。
    pub fn activate(&self, cursor_char_offset: Option<i32>) {
        let tv = self.inner.card.text_view();
        let buf = self.inner.card.buffer();
        let was_editing = self.inner.editing.replace(true);
        self.inner.last_line_count.set(buf.line_count());
        if !was_editing {
            // 清空卡片缓冲旧 Undo 栈但不改动正文与高亮标签，保证初始进入时 can_undo() == false
            buf.set_enable_undo(false);
            buf.set_enable_undo(true);
        }
        tv.set_editable(true);
        tv.set_cursor_visible(true);
        self.inner
            .card
            .widget()
            .add_css_class("hortus-code-card-editing");
        if let Some(off) = cursor_char_offset {
            let clamped = off.clamp(0, buf.char_count());
            let iter = buf.iter_at_offset(clamped);
            buf.place_cursor(&iter);
        }
        tv.grab_focus();
    }

    /// 退出卡片内原位编辑：关闭可编辑与光标显示、移除焦点态样式并落定词法高亮。
    pub fn deactivate(&self) {
        if !self.inner.editing.replace(false) {
            return;
        }
        self.inner.preedit_active.set(false);
        if let Some(src) = self.inner.rehighlight_source.borrow_mut().take() {
            src.remove();
        }
        if self.inner.pending_rehighlight.replace(false) {
            self.rehighlight_now();
        }
        let tv = self.inner.card.text_view();
        tv.set_editable(false);
        tv.set_cursor_visible(false);
        self.inner
            .card
            .widget()
            .remove_css_class("hortus-code-card-editing");
    }

    /// 在丢弃本地未提交改动时将卡片缓冲复位回已同步正文并立即重刷高亮，消除卡片显示与底层源码分裂。
    pub fn reset_code_and_rehighlight(&self, text: &str) {
        let was_editing = self.inner.editing.replace(false);
        let buf = self.inner.card.buffer();
        let undo_enabled = buf.enables_undo();
        buf.set_enable_undo(false);
        buf.set_text(text);
        buf.set_enable_undo(undo_enabled);
        self.inner.last_line_count.set(buf.line_count());
        self.rehighlight_now();
        self.inner.editing.set(was_editing);
    }

    pub fn rehighlight_now(&self) {
        if let Some(src) = self.inner.rehighlight_source.borrow_mut().take() {
            src.remove();
        }
        self.inner.pending_rehighlight.set(false);
        let buf = self.inner.card.buffer();
        let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
        if text.len() > SLOW_DEBOUNCE_MAX_BYTES
            || crate::render::code_block::exceeds_code_highlight_guardrail(&text)
        {
            apply_code_plain_only(buf);
        } else {
            self.inner.card.rehighlight();
        }
    }

    fn schedule_rehighlight_inner(inner: &Rc<InlineCodeBlockEditorInner>, buf: &gtk4::TextBuffer) {
        if let Some(src) = inner.rehighlight_source.borrow_mut().take() {
            src.remove();
        }
        let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
        let byte_len = text.len();
        if byte_len > SLOW_DEBOUNCE_MAX_BYTES
            || crate::render::code_block::exceeds_code_highlight_guardrail(&text)
        {
            inner.pending_rehighlight.set(false);
            apply_code_plain_only(buf);
            return;
        }
        if byte_len <= INSTANT_HIGHLIGHT_MAX_BYTES {
            inner.pending_rehighlight.set(false);
            apply_code_syntax_highlighting(buf, inner.card.language());
            return;
        }
        let delay_ms = if byte_len <= FAST_DEBOUNCE_MAX_BYTES {
            FAST_HIGHLIGHT_DEBOUNCE_MS
        } else {
            SLOW_HIGHLIGHT_DEBOUNCE_MS
        };
        inner.pending_rehighlight.set(true);
        let weak = Rc::downgrade(inner);
        let src = glib::timeout_add_local_once(Duration::from_millis(delay_ms), move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            *inner.rehighlight_source.borrow_mut() = None;
            inner.pending_rehighlight.set(false);
            let buf = inner.card.buffer();
            apply_code_syntax_highlighting(buf, inner.card.language());
        });
        *inner.rehighlight_source.borrow_mut() = Some(src);
    }

    fn handle_key_pressed_inner(
        inner: &Rc<InlineCodeBlockEditorInner>,
        tv: &gtk4::TextView,
        keyval: gdk::Key,
        state: gdk::ModifierType,
    ) -> glib::Propagation {
        if !inner.editing.get() {
            return glib::Propagation::Proceed;
        }
        if inner.preedit_active.get()
            && matches!(
                keyval,
                gdk::Key::Tab
                    | gdk::Key::ISO_Left_Tab
                    | gdk::Key::Return
                    | gdk::Key::KP_Enter
                    | gdk::Key::Up
                    | gdk::Key::Down
                    | gdk::Key::Escape
            )
        {
            return glib::Propagation::Proceed;
        }

        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let alt = state.contains(gdk::ModifierType::ALT_MASK);
        let super_or_meta = state.contains(gdk::ModifierType::SUPER_MASK)
            || state.contains(gdk::ModifierType::META_MASK);
        let buf = tv.buffer();

        // Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y：本地撤销栈耗尽时平滑退卡并透传给外层 edit_buffer
        if ctrl && !alt && !super_or_meta {
            let is_z = matches!(keyval, gdk::Key::z | gdk::Key::Z);
            let is_y = matches!(keyval, gdk::Key::y | gdk::Key::Y);
            if inner.preedit_active.get() && (is_z || is_y) {
                return glib::Propagation::Proceed;
            }
            if is_z && !shift && !buf.can_undo() {
                if let Some(cb) = inner.callbacks.borrow().as_ref().map(|c| c.on_key.clone())
                    && cb(inner.block_id, CodeBlockKeyAction::UndoExternal)
                {
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }
            if ((is_z && shift) || (is_y && !shift)) && !buf.can_redo() {
                if let Some(cb) = inner.callbacks.borrow().as_ref().map(|c| c.on_key.clone())
                    && cb(inner.block_id, CodeBlockKeyAction::RedoExternal)
                {
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }
            return glib::Propagation::Proceed;
        }

        if keyval == gdk::Key::ISO_Left_Tab
            || (keyval == gdk::Key::Tab && shift && !ctrl && !alt && !super_or_meta)
        {
            apply_code_shift_tab_outdent(&buf);
            return glib::Propagation::Stop;
        }
        if keyval == gdk::Key::Tab && !shift && !ctrl && !alt && !super_or_meta {
            apply_code_tab_indent(&buf);
            return glib::Propagation::Stop;
        }
        if matches!(keyval, gdk::Key::Return | gdk::Key::KP_Enter)
            && !ctrl
            && !alt
            && !super_or_meta
        {
            apply_code_auto_indent_return(&buf);
            return glib::Propagation::Stop;
        }
        if keyval == gdk::Key::Escape && !ctrl && !alt && !super_or_meta {
            if let Some(cb) = inner.callbacks.borrow().as_ref().map(|c| c.on_key.clone())
                && cb(inner.block_id, CodeBlockKeyAction::Escape)
            {
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        if keyval == gdk::Key::Up && !shift && !ctrl && !alt && !super_or_meta {
            if !buf.has_selection() {
                let cur = buf.iter_at_mark(&buf.get_insert());
                if cur.line() == 0
                    && let Some(cb) = inner.callbacks.borrow().as_ref().map(|c| c.on_key.clone())
                    && cb(inner.block_id, CodeBlockKeyAction::UpEdge)
                {
                    return glib::Propagation::Stop;
                }
            }
            return glib::Propagation::Proceed;
        }
        if keyval == gdk::Key::Down && !shift && !ctrl && !alt && !super_or_meta {
            if !buf.has_selection() {
                let cur = buf.iter_at_mark(&buf.get_insert());
                if cur.line() + 1 >= buf.line_count()
                    && let Some(cb) = inner.callbacks.borrow().as_ref().map(|c| c.on_key.clone())
                    && cb(inner.block_id, CodeBlockKeyAction::DownEdge)
                {
                    return glib::Propagation::Stop;
                }
            }
            return glib::Propagation::Proceed;
        }

        glib::Propagation::Proceed
    }

    #[cfg(test)]
    pub fn simulate_key(&self, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        Self::handle_key_pressed_inner(&self.inner, self.inner.card.text_view(), keyval, state)
    }

    #[cfg(test)]
    pub fn simulate_click_at_point(&self, x: f64, y: f64) -> bool {
        if self.inner.editing.get() {
            return false;
        }
        let can_edit = self
            .inner
            .callbacks
            .borrow()
            .as_ref()
            .is_some_and(|c| (c.can_edit)());
        if !can_edit {
            return false;
        }
        let target_iter = iter_for_widget_point(self.inner.card.text_view(), x, y);
        let char_off = target_iter.offset();
        let on_activate = self
            .inner
            .callbacks
            .borrow()
            .as_ref()
            .map(|c| c.on_activate.clone());
        if let Some(cb) = on_activate {
            cb(self.inner.block_id, Some(char_off));
            true
        } else {
            false
        }
    }

    /// 彻底断开信号、移除控制器、取消防抖定时器并释放回调，杜绝循环引用。
    pub fn teardown(&self) {
        self.inner.editing.set(false);
        self.inner.preedit_active.set(false);
        if let Some(src) = self.inner.rehighlight_source.borrow_mut().take() {
            src.remove();
        }
        if let Some(id) = self.inner.buffer_changed_id.borrow_mut().take() {
            self.inner.card.buffer().disconnect(id);
        }
        if let Some(id) = self.inner.preedit_changed_id.borrow_mut().take() {
            self.inner.card.text_view().disconnect(id);
        }
        if let Some(id) = self.inner.unmap_id.borrow_mut().take() {
            self.inner.card.text_view().disconnect(id);
        }
        for (weak_w, ctrl) in self.inner.controllers.borrow_mut().drain(..) {
            if let Some(w) = weak_w.upgrade() {
                w.remove_controller(&ctrl);
            }
        }
        *self.inner.callbacks.borrow_mut() = None;
    }
}
