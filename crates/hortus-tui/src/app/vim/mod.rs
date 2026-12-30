// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Optional 80/20 Vim modal keymap layered cleanly over `DocSession` and WYSIWYG boundaries.

mod edits;
mod motions;
mod normal;

use crate::app::doc_keys::switch_workspace_mode;
use crate::doc::layout::VisualLayout;
use crate::doc::{Mode, SaveError, SourcePos, WrapAffinity};
use crate::graphics::Rasterizer;
use crate::i18n::{Key, tr};
use crate::tty::{CellMetrics, ImageRegistry};
use crate::ui::{InputAction, SingleLineInput};
use crate::workspace::{Keymap, Workspace};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use motions::{classify_line, find_search_match, first_non_blank_col, snap_to_editable_line};
use normal::{handle_insert_key, handle_normal_key, handle_visual_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VimMode {
    #[default]
    Normal,
    Insert,
    VisualChar,
    VisualLine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VimOperator {
    Delete,
    Change,
    Yank,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VimPromptKind {
    Command,
    Search,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VimPrompt {
    pub kind: VimPromptKind,
    pub input: SingleLineInput,
}

impl VimPrompt {
    pub fn prefix(&self) -> char {
        match self.kind {
            VimPromptKind::Command => ':',
            VimPromptKind::Search => '/',
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VimRegister {
    pub text: String,
    pub linewise: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisualSelection {
    Char { start: SourcePos, end: SourcePos },
    Line { start_line: usize, end_line: usize },
}

#[derive(Clone, Debug, Default)]
pub struct VimState {
    pub mode: VimMode,
    pub visual_anchor: Option<SourcePos>,
    pub pending_op: Option<VimOperator>,
    pub op_count: Option<usize>,
    pub pending_count: Option<usize>,
    pub pending_g: bool,
    pub pending_replace: bool,
    pub prompt: Option<VimPrompt>,
    pub register: Option<VimRegister>,
    pub last_search: Option<String>,
}

impl VimState {
    pub fn reset_to_normal(&mut self) {
        self.mode = VimMode::Normal;
        self.visual_anchor = None;
        self.clear_pending();
        self.prompt = None;
    }

    pub fn reset_for_keymap(&mut self, _keymap: Keymap) {
        self.reset_to_normal();
    }

    pub fn clear_pending(&mut self) {
        self.pending_op = None;
        self.op_count = None;
        self.pending_count = None;
        self.pending_g = false;
        self.pending_replace = false;
    }

    pub fn has_pending(&self) -> bool {
        self.pending_op.is_some()
            || self.pending_count.is_some()
            || self.pending_g
            || self.pending_replace
    }

    pub fn visual_selection(&self, cursor: SourcePos) -> Option<VisualSelection> {
        let anchor = self.visual_anchor?;
        match self.mode {
            VimMode::VisualChar => {
                let (start, end) =
                    if (anchor.line, anchor.byte_col) <= (cursor.line, cursor.byte_col) {
                        (anchor, cursor)
                    } else {
                        (cursor, anchor)
                    };
                Some(VisualSelection::Char { start, end })
            }
            VimMode::VisualLine => Some(VisualSelection::Line {
                start_line: anchor.line.min(cursor.line),
                end_line: anchor.line.max(cursor.line),
            }),
            VimMode::Normal | VimMode::Insert => None,
        }
    }

    pub fn status_badge_key(&self) -> Key {
        match self.mode {
            VimMode::Normal => Key::VimModeNormal,
            VimMode::Insert => Key::VimModeInsert,
            VimMode::VisualChar => Key::VimModeVisual,
            VimMode::VisualLine => Key::VimModeVisualLine,
        }
    }

    pub fn pending_indicator(&self) -> String {
        let mut out = String::new();
        if let Some(c) = self.op_count {
            out.push_str(&c.to_string());
        }
        if let Some(op) = self.pending_op {
            out.push(match op {
                VimOperator::Delete => 'd',
                VimOperator::Change => 'c',
                VimOperator::Yank => 'y',
            });
        }
        if let Some(c) = self.pending_count {
            out.push_str(&c.to_string());
        }
        if self.pending_g {
            out.push('g');
        }
        if self.pending_replace {
            out.push('r');
        }
        out
    }

    fn take_total_count(&mut self) -> usize {
        let a = self.op_count.take().unwrap_or(1);
        let b = self.pending_count.take().unwrap_or(1);
        a.saturating_mul(b).clamp(1, 9999)
    }

    fn take_raw_count(&mut self) -> Option<usize> {
        let a = self.op_count.take();
        let b = self.pending_count.take();
        match (a, b) {
            (None, None) => None,
            (x, y) => Some(x.unwrap_or(1).saturating_mul(y.unwrap_or(1)).clamp(1, 9999)),
        }
    }

    fn push_digit(&mut self, digit: usize) {
        let next = self
            .pending_count
            .unwrap_or(0)
            .saturating_mul(10)
            .saturating_add(digit)
            .clamp(1, 9999);
        self.pending_count = Some(next);
    }
}

pub(super) fn is_escape_key(key: KeyEvent) -> bool {
    key.code == KeyCode::Esc
        || (key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('[')))
}

pub(super) fn is_redo_key(key: KeyEvent) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    ctrl && (key.code == KeyCode::Char('y')
        || (shift && matches!(key.code, KeyCode::Char('z') | KeyCode::Char('Z'))))
}

pub(super) fn store_register(ws: &mut Workspace, reg: VimRegister) {
    ws.pending_clipboard_osc52 = Some(reg.text.clone());
    ws.vim.register = Some(reg);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_vim_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    rasterizer: &mut Rasterizer,
    image_registry: &mut ImageRegistry,
    cell_metrics: CellMetrics,
    content_w: usize,
    viewport_rows: usize,
) -> bool {
    if ws.vim.prompt.is_some() {
        return handle_prompt_key(key, ws);
    }

    if ws.active_session().mode == Mode::Read {
        return handle_read_mode_key(
            key,
            ws,
            layout,
            rasterizer,
            image_registry,
            cell_metrics,
            content_w,
            viewport_rows,
        );
    }

    match ws.vim.mode {
        VimMode::Insert => {
            handle_insert_key(key, ws, layout, viewport_rows);
            false
        }
        VimMode::Normal => handle_normal_key(key, ws, layout, viewport_rows),
        VimMode::VisualChar | VimMode::VisualLine => {
            handle_visual_key(key, ws, layout, viewport_rows);
            false
        }
    }
}

fn handle_prompt_key(key: KeyEvent, ws: &mut Workspace) -> bool {
    if is_escape_key(key) {
        ws.vim.prompt = None;
        return false;
    }
    let Some(mut prompt) = ws.vim.prompt.take() else {
        return false;
    };
    if key.code == KeyCode::Backspace && prompt.input.is_empty() {
        ws.vim.prompt = Some(prompt);
        return false;
    }
    match prompt.input.handle_key(key) {
        InputAction::Cancel => false,
        InputAction::Submit => {
            let value = prompt.input.as_str().to_owned();
            match prompt.kind {
                VimPromptKind::Search => {
                    execute_search(ws, &value, true);
                    false
                }
                VimPromptKind::Command => execute_ex_command(ws, &value),
            }
        }
        InputAction::Changed | InputAction::Ignored => {
            ws.vim.prompt = Some(prompt);
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_read_mode_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    rasterizer: &mut Rasterizer,
    image_registry: &mut ImageRegistry,
    cell_metrics: CellMetrics,
    content_w: usize,
    viewport_rows: usize,
) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if is_escape_key(key) {
        if ws.vim.has_pending() {
            ws.vim.clear_pending();
        } else {
            ws.narrow_overlay_pane = None;
        }
        return false;
    }
    if ctrl {
        match key.code {
            KeyCode::Char('d') => {
                let step = (viewport_rows / 2).max(1);
                let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
                let s = ws.active_session_mut();
                s.scroll_row = s.scroll_row.saturating_add(step).min(max_scroll);
                ws.vim.clear_pending();
                return false;
            }
            KeyCode::Char('u') => {
                let step = (viewport_rows / 2).max(1);
                let s = ws.active_session_mut();
                s.scroll_row = s.scroll_row.saturating_sub(step);
                ws.vim.clear_pending();
                return false;
            }
            _ => return false,
        }
    }
    match key.code {
        KeyCode::Char('0') if ws.vim.pending_count.is_some() => ws.vim.push_digit(0),
        KeyCode::Char(d @ '1'..='9') => ws.vim.push_digit((d as u8 - b'0') as usize),
        KeyCode::Char('g') => {
            if ws.vim.pending_g {
                ws.vim.pending_g = false;
                let count = ws.vim.take_raw_count();
                jump_to_line_read(ws, layout, count.unwrap_or(1), viewport_rows);
            } else {
                ws.vim.pending_g = true;
            }
        }
        KeyCode::Char('j') if ws.vim.pending_g => {
            ws.vim.pending_g = false;
            let count = ws.vim.take_total_count();
            let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
            let s = ws.active_session_mut();
            s.scroll_row = s.scroll_row.saturating_add(count).min(max_scroll);
        }
        KeyCode::Char('k') if ws.vim.pending_g => {
            ws.vim.pending_g = false;
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            s.scroll_row = s.scroll_row.saturating_sub(count);
        }
        KeyCode::Char('G') => {
            let line_count = ws.active_session().line_count();
            let target = ws.vim.take_raw_count().unwrap_or(line_count);
            ws.vim.pending_g = false;
            jump_to_line_read(ws, layout, target, viewport_rows);
        }
        KeyCode::Char('j') | KeyCode::Down => {
            let count = ws.vim.take_total_count();
            let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
            let s = ws.active_session_mut();
            s.scroll_row = s.scroll_row.saturating_add(count).min(max_scroll);
        }
        KeyCode::Char('k') | KeyCode::Up => {
            let count = ws.vim.take_total_count();
            let s = ws.active_session_mut();
            s.scroll_row = s.scroll_row.saturating_sub(count);
        }
        KeyCode::PageDown => {
            let step = viewport_rows.saturating_sub(2).max(1);
            let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
            let s = ws.active_session_mut();
            s.scroll_row = s.scroll_row.saturating_add(step).min(max_scroll);
        }
        KeyCode::PageUp => {
            let step = viewport_rows.saturating_sub(2).max(1);
            let s = ws.active_session_mut();
            s.scroll_row = s.scroll_row.saturating_sub(step);
        }
        KeyCode::Char('/') => {
            ws.vim.clear_pending();
            ws.vim.prompt = Some(VimPrompt {
                kind: VimPromptKind::Search,
                input: SingleLineInput::default(),
            });
        }
        KeyCode::Char(':') => {
            ws.vim.clear_pending();
            ws.vim.prompt = Some(VimPrompt {
                kind: VimPromptKind::Command,
                input: SingleLineInput::default(),
            });
        }
        KeyCode::Char('n') => {
            ws.vim.clear_pending();
            repeat_search(ws, true);
        }
        KeyCode::Char('N') => {
            ws.vim.clear_pending();
            repeat_search(ws, false);
        }
        KeyCode::Char('i') | KeyCode::Char('a') => {
            ws.vim.reset_to_normal();
            switch_workspace_mode(
                ws,
                layout,
                Mode::Edit,
                rasterizer,
                image_registry,
                cell_metrics,
                content_w,
                viewport_rows,
            );
            ws.vim.mode = VimMode::Insert;
            ws.toast = None;
        }
        _ => ws.vim.clear_pending(),
    }
    false
}

fn jump_to_line_read(
    ws: &mut Workspace,
    layout: &VisualLayout,
    line_1: usize,
    viewport_rows: usize,
) {
    let s = ws.active_session_mut();
    let max_line = s.line_count().saturating_sub(1);
    let target = line_1.saturating_sub(1).min(max_line);
    s.cursor = SourcePos {
        line: target,
        byte_col: 0,
    };
    let vrow = layout.line_to_first_vrow.get(target).copied().unwrap_or(0);
    let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
    s.scroll_row = vrow.min(max_scroll);
}

pub(super) fn move_vertical_doc(
    session: &mut crate::doc::session::DocSession,
    layout: &VisualLayout,
    delta: isize,
) {
    session.free_scroll = false;
    session.break_undo_group();
    if delta.abs() == 1 && session.move_table_vertical(delta) {
        return;
    }
    session.active_table_cell = None;
    session.pending_table_space = None;
    let mut pref = session.preferred_col;
    let mut aff = session.cursor_affinity;
    session.cursor = layout.move_vertical_with_affinity(session.cursor, &mut aff, delta, &mut pref);
    session.cursor_affinity = aff;
    session.preferred_col = pref;
    session.collapsed_drawer = None;
}

pub(super) fn target_editable_line(
    session: &crate::doc::session::DocSession,
    explicit_1based: Option<usize>,
    first: bool,
) -> usize {
    let text = session.text();
    let lines: Vec<&str> = text.split('\n').collect();
    if let Some(n) = explicit_1based {
        let raw = n.saturating_sub(1).min(lines.len().saturating_sub(1));
        snap_to_editable_line(session, &text, &lines, raw, 1)
    } else if first {
        snap_to_editable_line(session, &text, &lines, 0, 1)
    } else {
        snap_to_editable_line(session, &text, &lines, lines.len().saturating_sub(1), -1)
    }
}

pub(super) fn jump_to_line_edit(session: &mut crate::doc::session::DocSession, line: usize) {
    let text = session.text();
    let lines: Vec<&str> = text.split('\n').collect();
    let line_text = lines.get(line).copied().unwrap_or("");
    let col = if classify_line(session, &text, &lines, line).is_protected() {
        0
    } else {
        first_non_blank_col(line_text)
    };
    session.cursor = SourcePos {
        line,
        byte_col: col,
    };
    session.cursor_affinity = WrapAffinity::Downstream;
    session.preferred_col = None;
    session.active_table_cell = None;
    session.pending_table_space = None;
    session.pending_scroll_to_cursor = true;
    session.break_undo_group();
}

fn execute_search(ws: &mut Workspace, raw: &str, forward: bool) {
    let pat = if raw.is_empty() {
        let Some(prev) = ws.vim.last_search.clone() else {
            ws.toast = Some(tr(ws.lang, Key::StatusVimNoPreviousSearch).to_owned());
            return;
        };
        prev
    } else {
        ws.vim.last_search = Some(raw.to_owned());
        raw.to_owned()
    };
    let text = ws.active_session().text();
    let cur = ws.active_session().cursor;
    let Some(hit) = find_search_match(&text, &pat, cur, forward) else {
        ws.toast = Some(tr(ws.lang, Key::StatusVimPatternNotFound).to_owned());
        return;
    };
    let s = ws.active_session_mut();
    s.cursor = hit;
    s.cursor_affinity = WrapAffinity::Downstream;
    s.preferred_col = None;
    s.pending_scroll_to_cursor = true;
    s.break_undo_group();
    ws.toast = None;
}

pub(super) fn repeat_search(ws: &mut Workspace, forward: bool) {
    execute_search(ws, "", forward);
}

fn execute_ex_command(ws: &mut Workspace, raw: &str) -> bool {
    let cmd = raw.trim();
    if cmd.is_empty() {
        return false;
    }
    if cmd.chars().all(|c| c.is_ascii_digit()) {
        if let Ok(line_1) = cmd.parse::<usize>() {
            let target = target_editable_line(ws.active_session(), Some(line_1), true);
            jump_to_line_edit(ws.active_session_mut(), target);
            ws.toast = None;
        }
        return false;
    }
    match cmd {
        "w" | "write" => {
            save_with_toast(ws);
            false
        }
        "q" | "quit" => {
            if ws.tabs.len() > 1 {
                if ws.active_session().dirty {
                    ws.toast = Some(tr(ws.lang, Key::StatusVimSaveFirstToClose).to_owned());
                    return false;
                }
                ws.close_active_tab();
                false
            } else if !ws.dirty_tabs_snapshot().is_empty() {
                ws.toast = Some(tr(ws.lang, Key::StatusVimSaveFirstToQuit).to_owned());
                false
            } else {
                true
            }
        }
        "q!" | "quit!" => {
            if ws.tabs.len() > 1 {
                ws.tabs.remove(ws.active_tab);
                ws.pending_close_tab = None;
                if ws.active_tab >= ws.tabs.len() {
                    ws.active_tab = ws.tabs.len() - 1;
                }
                ws.vim.reset_to_normal();
                ws.toast = None;
                false
            } else {
                true
            }
        }
        "wq" | "x" => {
            if !save_with_toast(ws) {
                return false;
            }
            if ws.tabs.len() > 1 {
                ws.close_active_tab();
                false
            } else if !ws.dirty_tabs_snapshot().is_empty() {
                ws.toast = Some(tr(ws.lang, Key::StatusVimSaveFirstToQuit).to_owned());
                false
            } else {
                true
            }
        }
        "e" | "edit" => {
            let _ = ws.queue_external_editor();
            false
        }
        "set" | "settings" => {
            ws.open_settings(ws.settings.tab);
            false
        }
        _ => {
            ws.toast = Some(format!(
                "{}: {cmd}",
                tr(ws.lang, Key::StatusVimUnknownCommand)
            ));
            false
        }
    }
}

fn save_with_toast(ws: &mut Workspace) -> bool {
    match ws.save_active_tab() {
        Ok(()) => true,
        Err(SaveError::Changed) => {
            ws.toast = Some(tr(ws.lang, Key::StatusConflict).to_owned());
            false
        }
        Err(SaveError::Missing) => {
            ws.toast = Some(tr(ws.lang, Key::StatusMissing).to_owned());
            false
        }
        Err(SaveError::Io(_)) => {
            ws.toast = Some(tr(ws.lang, Key::StatusSaveFailed).to_owned());
            false
        }
    }
}
