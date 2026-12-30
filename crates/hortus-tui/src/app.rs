// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Interactive terminal event loop powered by Ratatui and Crossterm.

use crate::i18n::{Key, Lang, tr};
use crate::layout::{
    LayoutParams, VisualLayout, VisualPos, build_visual_layout, ensure_cursor_visible,
    preserve_anchor_scroll,
};
use crate::protocol::{Proto, encode_virtual_delete};
use crate::raster::Rasterizer;
use crate::render::{
    FileSwitcherState, RenderOverlay, UploadedImages, content_geometry, render_frame,
};
use crate::session::{DocSession, Mode, SaveError, SourcePos};
use crate::theme::Palette;
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui_core::layout::Rect;
use ratatui_core::terminal::Terminal;
use ratatui_crossterm::CrosstermBackend;
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

pub struct RunOptions<'a> {
    pub path: &'a Path,
    pub mode: Option<Mode>,
    pub proto: Proto,
    pub lang: Lang,
    pub palette: &'a Palette,
    pub initial_toast: Option<String>,
}

struct TerminalGuard {
    uploaded: UploadedImages,
    proto: Proto,
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut out = io::stdout();
        if self.proto == Proto::Kitty {
            for id in self.uploaded.image_ids() {
                let _ = out.write_all(encode_virtual_delete(id).as_bytes());
            }
        }
        let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen);
        let _ = disable_raw_mode();
        let _ = out.flush();
    }
}

pub fn run_interactive(opts: RunOptions<'_>) -> Result<(), String> {
    let mut session = DocSession::open(opts.path, opts.mode).map_err(|e| e.to_string())?;
    enable_raw_mode().map_err(|e| e.to_string())?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture).map_err(|e| e.to_string())?;
    let mut guard = TerminalGuard {
        uploaded: UploadedImages::default(),
        proto: opts.proto,
    };

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend).map_err(|e| e.to_string())?;
    let mut rasterizer = Rasterizer::new();
    let mut switcher = FileSwitcherState::default();
    let mut toast: Option<String> = opts.initial_toast;

    loop {
        let size = terminal.size().map_err(|e| e.to_string())?;
        let area = Rect::new(0, 0, size.width, size.height);
        let (_, content_w, viewport_rows) = content_geometry(area);
        let layout = build_frame_layout(
            &mut session,
            opts.proto,
            opts.lang,
            opts.palette,
            &mut rasterizer,
            content_w as usize,
            viewport_rows as usize,
        );

        let mut overlay = RenderOverlay::default();
        terminal
            .draw(|frame| {
                overlay = render_frame(
                    frame,
                    &session,
                    &layout,
                    opts.palette,
                    opts.lang,
                    opts.proto,
                    toast.as_deref(),
                    &switcher,
                );
            })
            .map_err(|e| e.to_string())?;

        if opts.proto == Proto::Kitty {
            let extra = overlay.encode_protocol_stream(
                &layout,
                opts.proto,
                opts.palette,
                &mut guard.uploaded,
            );
            if !extra.is_empty() {
                let mut out = io::stdout();
                out.write_all(extra.as_bytes()).map_err(|e| e.to_string())?;
                out.flush().map_err(|e| e.to_string())?;
            }
        }
        if session.mode != Mode::Read
            && !switcher.open
            && let Some((cx, cy)) = overlay.cursor_screen
        {
            let _ = terminal.set_cursor_position((cx, cy));
            let _ = terminal.show_cursor();
        } else {
            let _ = terminal.hide_cursor();
        }

        if !event::poll(Duration::from_millis(250)).map_err(|e| e.to_string())? {
            continue;
        }
        match event::read().map_err(|e| e.to_string())? {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if handle_key(
                    key,
                    &mut session,
                    &layout,
                    &mut rasterizer,
                    opts.proto,
                    opts.lang,
                    opts.palette,
                    content_w as usize,
                    viewport_rows as usize,
                    &mut switcher,
                    &mut toast,
                ) {
                    break;
                }
            }
            Event::Mouse(mouse) => {
                handle_mouse(
                    mouse,
                    &mut session,
                    &layout,
                    &overlay,
                    viewport_rows as usize,
                );
            }
            Event::Paste(pasted) if !switcher.open && session.mode != Mode::Read => {
                session.insert_text(&pasted);
                toast = None;
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn build_frame_layout(
    session: &mut DocSession,
    proto: Proto,
    lang: Lang,
    palette: &Palette,
    rasterizer: &mut Rasterizer,
    content_width: usize,
    viewport_rows: usize,
) -> VisualLayout {
    let text = session.text();
    let layout = build_visual_layout(LayoutParams {
        text: &text,
        mode: session.mode,
        proto,
        lang,
        cursor: session.cursor,
        is_mmd: session.is_mmd,
        syntax_lang: session.syntax_lang.as_deref(),
        pending_table_space: session.pending_table_space,
        content_width,
        diagram_drawer_collapsed: session.diagram_drawer_collapsed,
        palette,
        rasterizer,
    });
    sync_scroll_for_mode(&layout, session, viewport_rows);
    layout
}

fn sync_scroll_for_mode(layout: &VisualLayout, session: &mut DocSession, viewport_rows: usize) {
    if session.mode == Mode::Read {
        let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
        session.scroll_row = session.scroll_row.min(max_scroll);
    } else {
        ensure_cursor_visible(
            layout,
            session.cursor,
            &mut session.scroll_row,
            viewport_rows,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub fn handle_key(
    key: KeyEvent,
    session: &mut DocSession,
    layout: &VisualLayout,
    rasterizer: &mut Rasterizer,
    proto: Proto,
    lang: Lang,
    palette: &Palette,
    content_w: usize,
    viewport_rows: usize,
    switcher: &mut FileSwitcherState,
    toast: &mut Option<String>,
) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && matches!(key.code, KeyCode::Char('q') | KeyCode::Char('c')) {
        return true;
    }

    if switcher.open {
        let files = session.folder_files().to_vec();
        match key.code {
            KeyCode::Esc => {
                switcher.open = false;
                switcher.query.clear();
            }
            KeyCode::Up => {
                switcher.selected = switcher.selected.saturating_sub(1);
            }
            KeyCode::Down => {
                let hits = switcher.filtered_indices(&files);
                if switcher.selected + 1 < hits.len() {
                    switcher.selected += 1;
                }
            }
            KeyCode::Backspace => {
                switcher.query.pop();
                switcher.selected = 0;
            }
            KeyCode::Enter => {
                let hits = switcher.filtered_indices(&files);
                if let Some(&idx) = hits.get(switcher.selected)
                    && session.switch_file(idx).is_ok()
                {
                    *toast = Some(format!(
                        "{} {}",
                        tr(lang, Key::StatusSwitchedFile),
                        session.display_name
                    ));
                }
                switcher.open = false;
                switcher.query.clear();
            }
            KeyCode::Char(ch) if !ctrl => {
                switcher.query.push(ch);
                switcher.selected = 0;
            }
            _ => {}
        }
        return false;
    }

    if ctrl {
        match key.code {
            KeyCode::Char('p') if session.is_folder() => {
                switcher.open = true;
                switcher.selected = 0;
                return false;
            }
            KeyCode::Char('e') => {
                let next = if session.mode == Mode::Read {
                    Mode::Edit
                } else {
                    Mode::Read
                };
                switch_mode(
                    session,
                    layout,
                    next,
                    rasterizer,
                    proto,
                    lang,
                    palette,
                    content_w,
                    viewport_rows,
                );
                *toast = None;
                return false;
            }
            KeyCode::Char('/') | KeyCode::Char('_') => {
                let next = if session.mode == Mode::Source {
                    Mode::Edit
                } else {
                    Mode::Source
                };
                switch_mode(
                    session,
                    layout,
                    next,
                    rasterizer,
                    proto,
                    lang,
                    palette,
                    content_w,
                    viewport_rows,
                );
                *toast = None;
                return false;
            }
            KeyCode::Char('s') => {
                *toast = Some(match session.save() {
                    Ok(()) => tr(lang, Key::StatusSaved).to_owned(),
                    Err(SaveError::Changed) => tr(lang, Key::StatusConflict).to_owned(),
                    Err(SaveError::Missing) => tr(lang, Key::StatusMissing).to_owned(),
                    Err(SaveError::Io(e)) => format!("{}: {e}", tr(lang, Key::StatusSaveFailed)),
                });
                return false;
            }
            _ => {}
        }
    }

    match key.code {
        KeyCode::Esc => {
            if session.mode == Mode::Edit
                && let Some(diag_idx) = layout.active_diagram_drawer
            {
                session.diagram_drawer_collapsed = Some(diag_idx);
            }
        }
        KeyCode::Tab if session.mode == Mode::Edit => {
            if session.table_tab(key.modifiers.contains(KeyModifiers::SHIFT)) {
                *toast = None;
            }
        }
        KeyCode::BackTab if session.mode == Mode::Edit => {
            if session.table_tab(true) {
                *toast = None;
            }
        }
        KeyCode::Up => {
            if session.mode == Mode::Read {
                session.scroll_row = session.scroll_row.saturating_sub(1);
            } else if !session.move_table_vertical(-1) {
                let prev_diag = layout.diagram_index_at_line(session.cursor.line);
                let mut pref = session.preferred_col;
                session.cursor = layout.move_vertical(session.cursor, -1, &mut pref);
                session.preferred_col = pref;
                if layout.diagram_index_at_line(session.cursor.line) != prev_diag {
                    session.diagram_drawer_collapsed = None;
                }
            }
        }
        KeyCode::Down => {
            if session.mode == Mode::Read {
                let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
                session.scroll_row = (session.scroll_row + 1).min(max_scroll);
            } else if !session.move_table_vertical(1) {
                let prev_diag = layout.diagram_index_at_line(session.cursor.line);
                let mut pref = session.preferred_col;
                session.cursor = layout.move_vertical(session.cursor, 1, &mut pref);
                session.preferred_col = pref;
                if layout.diagram_index_at_line(session.cursor.line) != prev_diag {
                    session.diagram_drawer_collapsed = None;
                }
            }
        }
        KeyCode::PageUp => {
            let step = viewport_rows.saturating_sub(2).max(1) as isize;
            if session.mode == Mode::Read {
                session.scroll_row = session.scroll_row.saturating_sub(step as usize);
            } else {
                let mut pref = session.preferred_col;
                session.cursor = layout.move_vertical(session.cursor, -step, &mut pref);
                session.preferred_col = pref;
            }
        }
        KeyCode::PageDown => {
            let step = viewport_rows.saturating_sub(2).max(1) as isize;
            if session.mode == Mode::Read {
                let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
                session.scroll_row = (session.scroll_row + step as usize).min(max_scroll);
            } else {
                let mut pref = session.preferred_col;
                session.cursor = layout.move_vertical(session.cursor, step, &mut pref);
                session.preferred_col = pref;
            }
        }
        KeyCode::Left if session.mode != Mode::Read => session.move_left(),
        KeyCode::Right if session.mode != Mode::Read => session.move_right(),
        KeyCode::Home if session.mode != Mode::Read => session.move_home(),
        KeyCode::End if session.mode != Mode::Read => session.move_end(),
        KeyCode::Enter if session.mode != Mode::Read => {
            if session.table_enter() {
                *toast = None;
                return false;
            }
            let reopen_drawer = session.diagram_drawer_collapsed.is_some_and(|diag_idx| {
                layout.diagrams.get(diag_idx).is_some_and(|block| {
                    session.cursor.line >= block.start_line && session.cursor.line <= block.end_line
                })
            });
            session.diagram_drawer_collapsed = None;
            if !reopen_drawer {
                session.insert_newline();
                *toast = None;
            }
        }
        KeyCode::Backspace if session.mode != Mode::Read => {
            session.backspace();
            *toast = None;
        }
        KeyCode::Delete if session.mode != Mode::Read => {
            session.delete_forward();
            *toast = None;
        }
        KeyCode::Char(ch) if session.mode != Mode::Read && !ctrl => {
            let mut buf = [0u8; 4];
            session.insert_text(ch.encode_utf8(&mut buf));
            *toast = None;
        }
        _ => {}
    }
    false
}

fn handle_mouse(
    mouse: MouseEvent,
    session: &mut DocSession,
    layout: &VisualLayout,
    overlay: &RenderOverlay,
    viewport_rows: usize,
) {
    match mouse.kind {
        MouseEventKind::ScrollUp => {
            session.scroll_row = session.scroll_row.saturating_sub(3);
        }
        MouseEventKind::ScrollDown => {
            let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
            session.scroll_row = (session.scroll_row + 3).min(max_scroll);
        }
        MouseEventKind::Down(_) if session.mode != Mode::Read => {
            if mouse.row >= overlay.viewport_rows {
                return;
            }
            let vrow = session.scroll_row + mouse.row as usize;
            let col = mouse.column.saturating_sub(overlay.content_origin_x) as usize;
            let target = layout.visual_to_source(VisualPos { vrow, col });
            session.cursor = target;
            session.preferred_col = None;
            session.pending_table_space = None;
            session.diagram_drawer_collapsed = None;
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn switch_mode(
    session: &mut DocSession,
    old_layout: &VisualLayout,
    next_mode: Mode,
    rasterizer: &mut Rasterizer,
    proto: Proto,
    lang: Lang,
    palette: &Palette,
    content_w: usize,
    viewport_rows: usize,
) {
    let from_read = session.mode == Mode::Read;
    let anchor_line = if from_read {
        old_layout
            .rows
            .get(session.scroll_row)
            .and_then(|r| r.source_line)
            .unwrap_or(session.cursor.line)
    } else {
        session.cursor.line
    };
    if from_read {
        let cursor_vrow = old_layout.source_to_visual(session.cursor).vrow;
        let visible_end = session.scroll_row.saturating_add(viewport_rows);
        if cursor_vrow < session.scroll_row || cursor_vrow >= visible_end {
            session.cursor = SourcePos {
                line: anchor_line,
                byte_col: 0,
            };
            session.preferred_col = None;
        }
    }
    session.mode = next_mode;
    session.diagram_drawer_collapsed = None;
    session.pending_table_space = None;
    let text = session.text();
    let new_layout = build_visual_layout(LayoutParams {
        text: &text,
        mode: next_mode,
        proto,
        lang,
        cursor: session.cursor,
        is_mmd: session.is_mmd,
        syntax_lang: session.syntax_lang.as_deref(),
        pending_table_space: None,
        content_width: content_w,
        diagram_drawer_collapsed: None,
        palette,
        rasterizer,
    });
    session.scroll_row = preserve_anchor_scroll(
        old_layout,
        session.scroll_row,
        anchor_line,
        &new_layout,
        viewport_rows,
    );
    sync_scroll_for_mode(&new_layout, session, viewport_rows);
}
