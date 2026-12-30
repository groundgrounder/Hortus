// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Interactive terminal event loop powered by Ratatui and Crossterm.

use crate::agent_panel::{AgentPicker, EffortLevel};
use crate::i18n::{Key, Lang, tr};
use crate::layout::{
    LayoutParams, VisualLayout, VisualPos, build_visual_layout, ensure_cursor_visible,
    preserve_anchor_scroll,
};
use crate::protocol::{Proto, ProtoArg, encode_virtual_delete};
use crate::raster::Rasterizer;
use crate::render::{
    FileSwitcherState, RenderOverlay, SettingsClick, UploadedImages, render_workspace_frame,
    workspace_geometry,
};
use crate::session::{DocSession, Mode, SaveError, SourcePos};
use crate::theme::{Palette, THEME_FAMILIES};
use crate::workspace::{
    AgentField, FocusPane, LeftTab, OpenOptions, RightTab, SettingsProfileKind, SettingsTab,
    Workspace, WorkspaceEnv, current_family_variant,
};
use base64::Engine as _;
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
    pub proto_arg: Option<ProtoArg>,
    pub lang: Lang,
    pub theme: Option<&'a str>,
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
    let mut ws = Workspace::open(
        opts.path,
        OpenOptions {
            mode: opts.mode,
            proto_arg: opts.proto_arg,
            theme: opts.theme.map(str::to_owned),
            lang: opts.lang,
        },
        WorkspaceEnv::from_env(true),
    )
    .map_err(|e| e.to_string())?;

    enable_raw_mode().map_err(|e| e.to_string())?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture).map_err(|e| e.to_string())?;
    let mut guard = TerminalGuard {
        uploaded: UploadedImages::default(),
        proto: ws.proto,
    };

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend).map_err(|e| e.to_string())?;
    let mut rasterizer = Rasterizer::new();

    loop {
        ws.poll_agent_events();
        let size = terminal.size().map_err(|e| e.to_string())?;
        let area = Rect::new(0, 0, size.width, size.height);
        ws.last_frame_width = size.width;
        let geom = workspace_geometry(area, &ws);
        let layout = build_workspace_layout(
            &mut ws,
            &mut rasterizer,
            geom.content_width as usize,
            geom.viewport_rows as usize,
        );

        if ws.pending_raster_clear {
            if guard.proto == Proto::Kitty {
                let mut out = io::stdout();
                for id in guard.uploaded.image_ids() {
                    let _ = out.write_all(encode_virtual_delete(id).as_bytes());
                }
                let _ = out.flush();
            }
            guard.uploaded.clear();
            guard.proto = ws.proto;
            ws.pending_raster_clear = false;
        }

        let mut overlay = RenderOverlay::default();
        terminal
            .draw(|frame| {
                overlay = render_workspace_frame(frame, &ws, &layout, &mut rasterizer);
            })
            .map_err(|e| e.to_string())?;

        if let Some(clip_text) = ws.pending_clipboard_osc52.take() {
            let b64 = base64::engine::general_purpose::STANDARD.encode(clip_text.as_bytes());
            let mut out = io::stdout();
            let _ = write!(out, "\x1b]52;c;{b64}\x07");
            let _ = out.flush();
        }

        if ws.proto == Proto::Kitty {
            let extra =
                overlay.encode_protocol_stream(&layout, ws.proto, &ws.palette, &mut guard.uploaded);
            if !extra.is_empty() {
                let mut out = io::stdout();
                out.write_all(extra.as_bytes()).map_err(|e| e.to_string())?;
                out.flush().map_err(|e| e.to_string())?;
            }
        }
        let show_cursor = (ws.quick_open.open
            || ws.settings.editing_field.is_some()
            || (ws.focus == FocusPane::Left && ws.left_tab == LeftTab::Search)
            || (ws.focus == FocusPane::Right
                && ws.right_tab == RightTab::Agent
                && !ws.settings.open
                && !ws.quick_open.open
                && !ws.diagram_viewer.open)
            || (ws.focus == FocusPane::Center
                && ws.active_session().mode != Mode::Read
                && !ws.settings.open
                && !ws.diagram_viewer.open))
            && overlay.cursor_screen.is_some();
        if show_cursor && let Some((cx, cy)) = overlay.cursor_screen {
            let _ = terminal.set_cursor_position((cx, cy));
            let _ = terminal.show_cursor();
        } else {
            let _ = terminal.hide_cursor();
        }

        let poll_timeout = if ws.agent.is_busy() {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(250)
        };
        if !event::poll(poll_timeout).map_err(|e| e.to_string())? {
            continue;
        }
        match event::read().map_err(|e| e.to_string())? {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if handle_workspace_key(
                    key,
                    &mut ws,
                    &layout,
                    &mut rasterizer,
                    geom.content_width as usize,
                    geom.viewport_rows as usize,
                    size.width,
                ) {
                    break;
                }
            }
            Event::Mouse(mouse) => {
                handle_workspace_mouse(
                    mouse,
                    &mut ws,
                    &layout,
                    &overlay,
                    geom.viewport_rows as usize,
                    size.width,
                );
            }
            Event::Paste(pasted) => {
                if ws.settings.open {
                    match ws.settings.editing_field {
                        Some(AgentField::BaseUrl) => ws.settings.base_url_draft.push_str(&pasted),
                        Some(AgentField::ApiKey) => ws.settings.api_key_draft.push_str(&pasted),
                        None => {}
                    }
                } else if ws.quick_open.open {
                    ws.quick_open.query.push_str(&pasted);
                    ws.rebuild_quick_open_entries();
                } else if ws.focus == FocusPane::Left && ws.left_tab == LeftTab::Search {
                    ws.search_query.push_str(&pasted);
                    ws.update_search_hits();
                } else if ws.focus == FocusPane::Right && ws.right_tab == RightTab::Agent {
                    ws.agent.draft.push_str(&pasted);
                    ws.agent.sync_slash_picker();
                } else if ws.active_session().mode != Mode::Read {
                    ws.active_session_mut().insert_text(&pasted);
                    ws.toast = None;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn build_workspace_layout(
    ws: &mut Workspace,
    rasterizer: &mut Rasterizer,
    content_width: usize,
    viewport_rows: usize,
) -> VisualLayout {
    let proto = ws.proto;
    let lang = ws.lang;
    let osc66 = ws.osc66_enabled;
    let palette = ws.palette.clone();
    let session = ws.active_session_mut();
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
        osc66_heading_scale: osc66,
        palette: &palette,
        rasterizer,
    });
    sync_scroll_for_mode(&layout, session, viewport_rows);
    layout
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
        osc66_heading_scale: true,
        palette,
        rasterizer,
    });
    sync_scroll_for_mode(&layout, session, viewport_rows);
    layout
}

fn sync_scroll_for_mode(layout: &VisualLayout, session: &mut DocSession, viewport_rows: usize) {
    if session.pending_scroll_to_cursor {
        ensure_cursor_visible(
            layout,
            session.cursor,
            &mut session.scroll_row,
            viewport_rows,
        );
        session.pending_scroll_to_cursor = false;
        return;
    }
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

pub fn handle_workspace_key(
    key: KeyEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    rasterizer: &mut Rasterizer,
    content_w: usize,
    viewport_rows: usize,
    term_width: u16,
) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);

    if ctrl && matches!(key.code, KeyCode::Char('q') | KeyCode::Char('c')) {
        return true;
    }

    // Toggle settings with Ctrl+, from anywhere.
    if ctrl && matches!(key.code, KeyCode::Char(',')) {
        if ws.settings.open {
            ws.settings.open = false;
            ws.settings.editing_field = None;
        } else {
            ws.quick_open.open = false;
            ws.diagram_viewer.open = false;
            ws.open_settings(ws.settings.tab);
        }
        return false;
    }

    // Modal 1: Diagram Viewer
    if ws.diagram_viewer.open {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => ws.diagram_viewer.open = false,
            KeyCode::Char('+') | KeyCode::Char('=') => {
                ws.diagram_viewer.zoom = (ws.diagram_viewer.zoom + 0.15).clamp(0.6, 2.0);
            }
            KeyCode::Char('-') | KeyCode::Char('_') => {
                ws.diagram_viewer.zoom = (ws.diagram_viewer.zoom - 0.15).clamp(0.6, 2.0);
            }
            KeyCode::Left => {
                ws.diagram_viewer.pan_x = ws.diagram_viewer.pan_x.saturating_sub(4).max(0);
            }
            KeyCode::Right => {
                ws.diagram_viewer.pan_x = ws.diagram_viewer.pan_x.saturating_add(4);
            }
            KeyCode::Up => {
                ws.diagram_viewer.pan_y = ws.diagram_viewer.pan_y.saturating_sub(2).max(0);
            }
            KeyCode::Down => {
                ws.diagram_viewer.pan_y = ws.diagram_viewer.pan_y.saturating_add(2);
            }
            _ => {}
        }
        return false;
    }

    // Modal 2: Settings
    if ws.settings.open {
        handle_settings_key(key, ws);
        return false;
    }

    // Modal 3: Quick Open
    if ws.quick_open.open {
        match key.code {
            KeyCode::Esc => {
                ws.quick_open.open = false;
                ws.quick_open.query.clear();
            }
            KeyCode::Up => {
                ws.quick_open.selected = ws.quick_open.selected.saturating_sub(1);
            }
            KeyCode::Down => {
                if ws.quick_open.selected + 1 < ws.quick_open.entries.len() {
                    ws.quick_open.selected += 1;
                }
            }
            KeyCode::Backspace => {
                ws.quick_open.query.pop();
                ws.quick_open.selected = 0;
                ws.rebuild_quick_open_entries();
            }
            KeyCode::Enter => {
                ws.execute_quick_open_selected();
            }
            KeyCode::Char(ch) if !ctrl && !alt => {
                ws.quick_open.query.push(ch);
                ws.quick_open.selected = 0;
                ws.rebuild_quick_open_entries();
            }
            _ => {}
        }
        return false;
    }

    // Global Alt shortcuts
    if alt {
        match key.code {
            KeyCode::Char('r') | KeyCode::Char('R') if ws.is_folder() => {
                ws.toggle_right_rail(term_width);
                return false;
            }
            KeyCode::Char(d @ '1'..='9') if ws.is_folder() => {
                let idx = (d as u8 - b'1') as usize;
                ws.switch_tab(idx);
                return false;
            }
            _ => {}
        }
    }

    // Global Ctrl shortcuts
    if ctrl {
        match key.code {
            KeyCode::Char('p') => {
                ws.open_quick_open("");
                return false;
            }
            KeyCode::Char('m') if ws.is_folder() => {
                let already_agent = ws.focus == FocusPane::Right && ws.right_tab == RightTab::Agent;
                ws.select_right_tab(RightTab::Agent, term_width);
                if already_agent {
                    ws.toggle_agent_picker(AgentPicker::Model);
                } else {
                    ws.agent.picker = Some(AgentPicker::Model);
                    ws.agent.picker_selected = ws
                        .agent
                        .model_options
                        .iter()
                        .position(|o| {
                            o.profile_id == ws.agent.selected_profile_id
                                && o.model_id == ws.agent.selected_model_id
                        })
                        .unwrap_or(0);
                }
                return false;
            }
            KeyCode::Char('b') if ws.is_folder() => {
                ws.toggle_left_rail(term_width);
                return false;
            }
            KeyCode::Char('w') if ws.is_folder() => {
                ws.close_active_tab();
                return false;
            }
            KeyCode::Char('o') if !ws.is_folder() => {
                if ws.upgrade_standalone_to_folder().is_err() {
                    ws.toast = Some(tr(ws.lang, Key::StatusUpgradeFailed).to_owned());
                }
                return false;
            }
            KeyCode::Char('e') => {
                let next = if ws.active_session().mode == Mode::Read {
                    Mode::Edit
                } else {
                    Mode::Read
                };
                switch_workspace_mode(ws, layout, next, rasterizer, content_w, viewport_rows);
                ws.toast = None;
                return false;
            }
            KeyCode::Char('/') | KeyCode::Char('_') => {
                let next = if ws.active_session().mode == Mode::Source {
                    Mode::Edit
                } else {
                    Mode::Source
                };
                switch_workspace_mode(ws, layout, next, rasterizer, content_w, viewport_rows);
                ws.toast = None;
                return false;
            }
            KeyCode::Char('s') => {
                let msg = match ws.save_active_tab() {
                    Ok(()) => ws.toast.clone(),
                    Err(SaveError::Changed) => Some(tr(ws.lang, Key::StatusConflict).to_owned()),
                    Err(SaveError::Missing) => Some(tr(ws.lang, Key::StatusMissing).to_owned()),
                    Err(SaveError::Io(_)) => Some(tr(ws.lang, Key::StatusSaveFailed).to_owned()),
                };
                ws.toast = msg;
                return false;
            }
            _ => {}
        }
    }

    // Rail-switching digits when not actively typing text.
    let typing_in_center = ws.focus == FocusPane::Center && ws.active_session().mode != Mode::Read;
    let typing_in_search = ws.focus == FocusPane::Left && ws.left_tab == LeftTab::Search;
    let typing_in_agent = ws.focus == FocusPane::Right && ws.right_tab == RightTab::Agent;
    if ws.is_folder() && !typing_in_center && !typing_in_search && !typing_in_agent && !ctrl && !alt
    {
        match key.code {
            KeyCode::Char('1') => {
                ws.select_left_tab(LeftTab::Files, term_width);
                return false;
            }
            KeyCode::Char('2') => {
                ws.select_left_tab(LeftTab::Search, term_width);
                return false;
            }
            KeyCode::Char('3') => {
                ws.select_left_tab(LeftTab::Tags, term_width);
                return false;
            }
            KeyCode::Char('4') => {
                ws.select_right_tab(RightTab::Outline, term_width);
                return false;
            }
            KeyCode::Char('5') => {
                ws.select_right_tab(RightTab::Backlinks, term_width);
                return false;
            }
            KeyCode::Char('6') => {
                ws.select_right_tab(RightTab::Changes, term_width);
                return false;
            }
            KeyCode::Char('7') => {
                ws.select_right_tab(RightTab::Agent, term_width);
                return false;
            }
            _ => {}
        }
    }

    // Focused side rail interactions
    if ws.focus == FocusPane::Left {
        handle_left_rail_key(key, ws);
        return false;
    }
    if ws.focus == FocusPane::Right {
        handle_right_rail_key(key, ws);
        return false;
    }

    // Center pane interactions
    if key.code == KeyCode::Enter {
        let byte_off = ws.active_session().byte_offset_of_cursor();
        if ws.follow_wikilink_at(byte_off) {
            return false;
        }
        if ws.active_session().mode == Mode::Read
            && let Some(diag_idx) = layout.diagram_index_at_line(ws.active_session().cursor.line)
            && let Some(block) = layout.diagrams.get(diag_idx)
        {
            ws.open_diagram_viewer(diag_idx, block.source.clone());
            return false;
        }
    }
    if key.code == KeyCode::Esc && ws.narrow_overlay_pane.is_some() {
        ws.narrow_overlay_pane = None;
        return false;
    }

    let proto = ws.proto;
    let lang = ws.lang;
    let palette = ws.palette.clone();
    let mut toast = ws.toast.take();
    let mut dummy_switcher = FileSwitcherState::default();
    let quit = handle_key(
        key,
        ws.active_session_mut(),
        layout,
        rasterizer,
        proto,
        lang,
        &palette,
        content_w,
        viewport_rows,
        &mut dummy_switcher,
        &mut toast,
    );
    ws.toast = toast;
    if !ws.active_session().dirty {
        ws.pending_close_tab = None;
    }
    quit
}

fn handle_left_rail_key(key: KeyEvent, ws: &mut Workspace) {
    match key.code {
        KeyCode::Esc => {
            ws.focus = FocusPane::Center;
            ws.narrow_overlay_pane = None;
        }
        KeyCode::Up => {
            ws.left_selected = ws.left_selected.saturating_sub(1);
        }
        KeyCode::Down => {
            let len = match ws.left_tab {
                LeftTab::Files => ws.filtered_files().len(),
                LeftTab::Search => ws.search_hits.len(),
                LeftTab::Tags => ws.tags().len(),
            };
            if ws.left_selected + 1 < len {
                ws.left_selected += 1;
            }
        }
        KeyCode::Enter => match ws.left_tab {
            LeftTab::Files => {
                let files = ws.filtered_files();
                if let Some(rel) = files.get(ws.left_selected).cloned() {
                    let _ = ws.open_note_tab(&rel, None);
                }
            }
            LeftTab::Search => {
                if let Some(hit) = ws.search_hits.get(ws.left_selected).cloned() {
                    let _ = ws.open_note_tab(&hit.path, Some(hit.line));
                }
            }
            LeftTab::Tags => {
                let tags = ws.tags();
                if let Some(tag) = tags.get(ws.left_selected) {
                    let t = tag.tag.clone();
                    ws.toggle_tag_filter(&t);
                }
            }
        },
        KeyCode::Backspace if ws.left_tab == LeftTab::Search => {
            ws.search_query.pop();
            ws.left_selected = 0;
            ws.update_search_hits();
        }
        KeyCode::Char(ch)
            if ws.left_tab == LeftTab::Search
                && !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT) =>
        {
            ws.search_query.push(ch);
            ws.left_selected = 0;
            ws.update_search_hits();
        }
        _ => {}
    }
}

fn handle_right_rail_key(key: KeyEvent, ws: &mut Workspace) {
    if ws.right_tab == RightTab::Agent {
        handle_agent_rail_key(key, ws);
        return;
    }
    match key.code {
        KeyCode::Esc => {
            ws.focus = FocusPane::Center;
            ws.narrow_overlay_pane = None;
        }
        KeyCode::Up => {
            ws.right_selected = ws.right_selected.saturating_sub(1);
        }
        KeyCode::Down => {
            let len = match ws.right_tab {
                RightTab::Outline => ws.outline_items().len(),
                RightTab::Backlinks => ws.backlinks().len(),
                RightTab::Changes => ws.changes.len(),
                RightTab::Agent => 0,
            };
            if ws.right_selected + 1 < len {
                ws.right_selected += 1;
            }
        }
        KeyCode::Enter => match ws.right_tab {
            RightTab::Outline => {
                let items = ws.outline_items();
                if let Some(item) = items.get(ws.right_selected) {
                    let target_line = item.line;
                    let title = item.title.clone();
                    let session = ws.active_session_mut();
                    session.cursor = SourcePos {
                        line: target_line,
                        byte_col: 0,
                    };
                    session.preferred_col = None;
                    session.pending_scroll_to_cursor = true;
                    ws.focus = FocusPane::Center;
                    ws.narrow_overlay_pane = None;
                    ws.toast = Some(format!("{} {title}", tr(ws.lang, Key::StatusJumpedHeading)));
                }
            }
            RightTab::Backlinks => {
                let items = ws.backlinks();
                if let Some(item) = items.get(ws.right_selected).cloned() {
                    let _ = ws.open_note_tab(&item.source, Some(item.line));
                }
            }
            RightTab::Changes => {
                ws.restore_change(ws.right_selected);
            }
            RightTab::Agent => {
                ws.open_settings(SettingsTab::Agent);
            }
        },
        KeyCode::Char('r') if ws.right_tab == RightTab::Changes => {
            ws.restore_change(ws.right_selected);
        }
        _ => {}
    }
}

fn handle_agent_rail_key(key: KeyEvent, ws: &mut Workspace) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);

    if ctrl {
        match key.code {
            KeyCode::Char('t') => {
                ws.agent.toggle_latest_thought();
                return;
            }
            KeyCode::Char('u') => {
                ws.agent.draft.clear();
                ws.agent.sync_slash_picker();
                return;
            }
            _ => return,
        }
    }

    if key.code == KeyCode::BackTab || (key.code == KeyCode::Tab && shift) {
        ws.cycle_agent_effort();
        return;
    }

    match key.code {
        KeyCode::Esc => {
            if ws.agent.picker.is_some() {
                ws.agent.picker = None;
            } else if ws.agent.active_turn.is_some() {
                ws.cancel_agent_turn();
            } else {
                ws.focus = FocusPane::Center;
                ws.narrow_overlay_pane = None;
            }
        }
        KeyCode::Up => {
            if ws.agent.picker.is_some() {
                ws.agent.picker_selected = ws.agent.picker_selected.saturating_sub(1);
            } else {
                ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_add(1);
            }
        }
        KeyCode::Down => {
            if let Some(picker) = ws.agent.picker {
                let len = match picker {
                    AgentPicker::Model => ws.agent.model_options.len(),
                    AgentPicker::Effort => EffortLevel::ALL.len(),
                    AgentPicker::Slash => ws.agent.filtered_slash_commands().len(),
                };
                if ws.agent.picker_selected + 1 < len {
                    ws.agent.picker_selected += 1;
                }
            } else {
                ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_sub(1);
            }
        }
        KeyCode::PageUp => {
            ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_add(8);
        }
        KeyCode::PageDown => {
            ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_sub(8);
        }
        KeyCode::Left if ws.agent.draft.is_empty() && ws.agent.pending_approval.is_some() => {
            if let Some(approval) = ws.agent.pending_approval.as_mut() {
                approval.selected = (approval.selected + 2) % 3;
            }
        }
        KeyCode::Right if ws.agent.draft.is_empty() && ws.agent.pending_approval.is_some() => {
            if let Some(approval) = ws.agent.pending_approval.as_mut() {
                approval.selected = (approval.selected + 1) % 3;
            }
        }
        KeyCode::Enter => {
            if let Some(picker) = ws.agent.picker {
                let sel = ws.agent.picker_selected;
                match picker {
                    AgentPicker::Model => {
                        ws.select_agent_model_option(sel);
                    }
                    AgentPicker::Effort => {
                        if let Some(&level) = EffortLevel::ALL.get(sel) {
                            ws.set_agent_effort(level);
                        }
                    }
                    AgentPicker::Slash => {
                        let cmds = ws.agent.filtered_slash_commands();
                        if let Some(spec) = cmds.get(sel) {
                            ws.execute_agent_slash_spec(spec.cmd);
                        } else if ws.agent.draft.trim().starts_with('/') {
                            let draft = ws.agent.draft.clone();
                            ws.execute_agent_slash_command(&draft);
                        }
                    }
                }
            } else if ws.agent.draft.trim().starts_with('/') {
                let draft = ws.agent.draft.clone();
                if !ws.execute_agent_slash_command(&draft) {
                    ws.send_agent_message(draft);
                }
            } else if !ws.agent.draft.trim().is_empty() {
                let draft = ws.agent.draft.clone();
                ws.send_agent_message(draft);
            } else if let Some(approval) = ws.agent.pending_approval.as_ref() {
                let decision = match approval.selected {
                    0 => hortus_agent::ApprovalDecision::AllowOnce,
                    1 => hortus_agent::ApprovalDecision::AllowAlways,
                    _ => hortus_agent::ApprovalDecision::Deny,
                };
                ws.resolve_agent_approval(decision);
            }
        }
        KeyCode::Backspace => {
            ws.agent.draft.pop();
            ws.agent.sync_slash_picker();
        }
        KeyCode::Char(ch) if !alt => {
            if ws.agent.draft.is_empty() && ws.agent.pending_approval.is_some() {
                match ch {
                    'y' | 'Y' => {
                        ws.resolve_agent_approval(hortus_agent::ApprovalDecision::AllowOnce);
                        return;
                    }
                    'a' | 'A' => {
                        ws.resolve_agent_approval(hortus_agent::ApprovalDecision::AllowAlways);
                        return;
                    }
                    'n' | 'N' => {
                        ws.resolve_agent_approval(hortus_agent::ApprovalDecision::Deny);
                        return;
                    }
                    _ => {}
                }
            }
            ws.agent.draft.push(ch);
            ws.agent.sync_slash_picker();
        }
        _ => {}
    }
}

fn handle_settings_key(key: KeyEvent, ws: &mut Workspace) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if let Some(field) = ws.settings.editing_field {
        match key.code {
            KeyCode::Esc => {
                match field {
                    AgentField::BaseUrl => {
                        ws.save_settings_base_url();
                    }
                    AgentField::ApiKey => {
                        ws.save_settings_api_key();
                    }
                }
                ws.settings.editing_field = None;
            }
            KeyCode::Enter => {
                match field {
                    AgentField::BaseUrl => {
                        ws.save_settings_base_url();
                    }
                    AgentField::ApiKey => {
                        ws.save_settings_api_key();
                    }
                }
                ws.settings.editing_field = None;
            }
            KeyCode::Backspace => match field {
                AgentField::BaseUrl => {
                    ws.settings.base_url_draft.pop();
                }
                AgentField::ApiKey => {
                    ws.settings.api_key_draft.pop();
                }
            },
            KeyCode::Char('u') if ctrl => match field {
                AgentField::BaseUrl => ws.settings.base_url_draft.clear(),
                AgentField::ApiKey => ws.settings.api_key_draft.clear(),
            },
            KeyCode::Char(ch) if !ctrl => match field {
                AgentField::BaseUrl => ws.settings.base_url_draft.push(ch),
                AgentField::ApiKey => ws.settings.api_key_draft.push(ch),
            },
            _ => {}
        }
        return;
    }

    match key.code {
        KeyCode::Esc => {
            ws.settings.open = false;
            ws.settings.feedback = None;
        }
        KeyCode::Tab => {
            let next = match ws.settings.tab {
                SettingsTab::Appearance => SettingsTab::Editor,
                SettingsTab::Editor => SettingsTab::Agent,
                SettingsTab::Agent => SettingsTab::Appearance,
            };
            ws.switch_settings_tab(next);
        }
        KeyCode::BackTab => {
            let next = match ws.settings.tab {
                SettingsTab::Appearance => SettingsTab::Agent,
                SettingsTab::Editor => SettingsTab::Appearance,
                SettingsTab::Agent => SettingsTab::Editor,
            };
            ws.switch_settings_tab(next);
        }
        KeyCode::Char('1') => ws.switch_settings_tab(SettingsTab::Appearance),
        KeyCode::Char('2') => ws.switch_settings_tab(SettingsTab::Editor),
        KeyCode::Char('3') => ws.switch_settings_tab(SettingsTab::Agent),
        KeyCode::Up => {
            ws.settings.selected_row = ws.settings.selected_row.saturating_sub(1);
        }
        KeyCode::Down => {
            let max_row = match ws.settings.tab {
                SettingsTab::Appearance => 2,
                SettingsTab::Editor => 2,
                SettingsTab::Agent => 3,
            };
            ws.settings.selected_row = (ws.settings.selected_row + 1).min(max_row);
        }
        KeyCode::Left => cycle_settings_row(ws, -1),
        KeyCode::Right => cycle_settings_row(ws, 1),
        KeyCode::Enter => match (ws.settings.tab, ws.settings.selected_row) {
            (SettingsTab::Appearance, 2) => {
                ws.settings.open = false;
                if ws.open_custom_theme_tab().is_err() {
                    ws.toast = Some(tr(ws.lang, Key::SettingsOpenCustomFailed).to_owned());
                }
            }
            (SettingsTab::Agent, 1) => {
                if matches!(
                    ws.settings
                        .profiles
                        .get(ws.settings.active_profile_idx)
                        .map(|p| &p.kind),
                    Some(SettingsProfileKind::Api { .. })
                ) {
                    ws.settings.editing_field = Some(AgentField::BaseUrl);
                }
            }
            (SettingsTab::Agent, 2) => {
                if matches!(
                    ws.settings
                        .profiles
                        .get(ws.settings.active_profile_idx)
                        .map(|p| &p.kind),
                    Some(SettingsProfileKind::Api { .. })
                ) {
                    ws.settings.editing_field = Some(AgentField::ApiKey);
                }
            }
            (SettingsTab::Agent, 3) => ws.copy_mcp_config(),
            _ => cycle_settings_row(ws, 1),
        },
        _ => {}
    }
}

fn cycle_settings_row(ws: &mut Workspace, dir: isize) {
    match (ws.settings.tab, ws.settings.selected_row) {
        (SettingsTab::Appearance, 0) => {
            let total = THEME_FAMILIES.len() + 1;
            let cur = if ws.palette.ansi {
                THEME_FAMILIES.len()
            } else {
                THEME_FAMILIES
                    .iter()
                    .position(|(_, _, d, l)| ws.palette.slug == *d || ws.palette.slug == *l)
                    .unwrap_or(0)
            };
            let next = ((cur as isize + dir).rem_euclid(total as isize)) as usize;
            if next == THEME_FAMILIES.len() {
                ws.apply_theme_slug("ansi");
            } else {
                let (_, _, d, l) = THEME_FAMILIES[next];
                let slug = if ws.palette.dark { d } else { l };
                ws.apply_theme_slug(slug);
            }
        }
        (SettingsTab::Appearance, 1) => {
            ws.toggle_theme_dark_light(!ws.palette.dark);
        }
        (SettingsTab::Editor, 0) => {
            let modes = [Mode::Read, Mode::Edit, Mode::Source];
            let cur = modes
                .iter()
                .position(|&m| m == ws.active_session().mode)
                .unwrap_or(0);
            let next = ((cur as isize + dir).rem_euclid(modes.len() as isize)) as usize;
            ws.apply_default_mode(modes[next]);
        }
        (SettingsTab::Editor, 1) => {
            let next = match ws.proto {
                Proto::Kitty => Proto::Ascii,
                Proto::Ascii => Proto::Kitty,
            };
            ws.apply_graphics_protocol(next);
        }
        (SettingsTab::Editor, 2) => {
            ws.apply_osc66_scale(!ws.osc66_enabled);
        }
        (SettingsTab::Agent, 0) if !ws.settings.profiles.is_empty() => {
            let len = ws.settings.profiles.len() as isize;
            let next = ((ws.settings.active_profile_idx as isize + dir).rem_euclid(len)) as usize;
            ws.select_settings_profile(next);
        }
        _ => {}
    }
}

pub fn handle_workspace_mouse(
    mouse: MouseEvent,
    ws: &mut Workspace,
    layout: &VisualLayout,
    overlay: &RenderOverlay,
    viewport_rows: usize,
    term_width: u16,
) {
    let contains = |rect: Rect| {
        mouse.column >= rect.x
            && mouse.column < rect.right()
            && mouse.row >= rect.y
            && mouse.row < rect.bottom()
    };

    if matches!(mouse.kind, MouseEventKind::Down(_)) {
        if ws.settings.open {
            for &(rect, tab) in &overlay.settings_tabs {
                if contains(rect) {
                    ws.switch_settings_tab(tab);
                    return;
                }
            }
            if overlay.settings_close_trigger.is_some_and(contains) {
                ws.settings.open = false;
                ws.settings.editing_field = None;
                return;
            }
            for &(rect, action) in &overlay.settings_controls {
                if contains(rect) {
                    apply_settings_click(ws, action);
                    return;
                }
            }
            return;
        }
        if ws.diagram_viewer.open || ws.quick_open.open {
            return;
        }
        if overlay.status_theme_trigger.is_some_and(contains) {
            ws.open_settings(SettingsTab::Appearance);
            return;
        }
        if overlay.status_settings_trigger.is_some_and(contains) {
            ws.open_settings(ws.settings.tab);
            return;
        }
        if overlay.upgrade_folder_trigger.is_some_and(contains) {
            let _ = ws.upgrade_standalone_to_folder();
            return;
        }
        if overlay.quick_open_trigger.is_some_and(contains) {
            ws.open_quick_open("");
            return;
        }
        for &(rect, idx) in &overlay.doc_tabs {
            if contains(rect) {
                ws.switch_tab(idx);
                return;
            }
        }
        for &(rect, tab) in &overlay.left_tabs {
            if contains(rect) {
                ws.select_left_tab(tab, term_width);
                return;
            }
        }
        if overlay.clear_tag_rect.is_some_and(contains) {
            ws.active_tag_filter = None;
            return;
        }
        for &(rect, idx) in &overlay.left_rows {
            if contains(rect) {
                ws.left_selected = idx;
                ws.focus = FocusPane::Left;
                match ws.left_tab {
                    LeftTab::Files => {
                        if let Some(rel) = ws.filtered_files().get(idx).cloned() {
                            let _ = ws.open_note_tab(&rel, None);
                        }
                    }
                    LeftTab::Search => {
                        if let Some(hit) = ws.search_hits.get(idx).cloned() {
                            let _ = ws.open_note_tab(&hit.path, Some(hit.line));
                        }
                    }
                    LeftTab::Tags => {
                        if let Some(tag) = ws.tags().get(idx) {
                            let t = tag.tag.clone();
                            ws.toggle_tag_filter(&t);
                        }
                    }
                }
                return;
            }
        }
        for &(rect, tab) in &overlay.right_tabs {
            if contains(rect) {
                ws.select_right_tab(tab, term_width);
                return;
            }
        }
        if overlay.agent_open_settings_trigger.is_some_and(contains) {
            ws.open_settings(SettingsTab::Agent);
            return;
        }
        if ws.right_tab == RightTab::Agent {
            if overlay.agent_refresh_models_trigger.is_some_and(contains) {
                ws.refresh_agent_models();
                ws.focus = FocusPane::Right;
                return;
            }
            if overlay.agent_model_trigger.is_some_and(contains) {
                ws.toggle_agent_picker(AgentPicker::Model);
                ws.focus = FocusPane::Right;
                return;
            }
            if overlay.agent_effort_trigger.is_some_and(contains) {
                ws.toggle_agent_picker(AgentPicker::Effort);
                ws.focus = FocusPane::Right;
                return;
            }
            if overlay.agent_perm_trigger.is_some_and(contains) {
                ws.cycle_agent_permission_mode();
                ws.focus = FocusPane::Right;
                return;
            }
            if overlay.agent_input_rect.is_some_and(contains) {
                ws.focus = FocusPane::Right;
                return;
            }
            for &(rect, idx) in &overlay.agent_picker_rows {
                if contains(rect) {
                    match ws.agent.picker {
                        Some(AgentPicker::Model) => {
                            ws.select_agent_model_option(idx);
                        }
                        Some(AgentPicker::Effort) => {
                            if let Some(&level) = EffortLevel::ALL.get(idx) {
                                ws.set_agent_effort(level);
                            }
                        }
                        Some(AgentPicker::Slash) => {
                            let cmds = ws.agent.filtered_slash_commands();
                            if let Some(spec) = cmds.get(idx) {
                                ws.execute_agent_slash_spec(spec.cmd);
                            }
                        }
                        None => {}
                    }
                    ws.focus = FocusPane::Right;
                    return;
                }
            }
            for &(rect, msg_idx) in &overlay.agent_thought_toggles {
                if contains(rect) {
                    ws.agent.toggle_thought_at(msg_idx);
                    ws.focus = FocusPane::Right;
                    return;
                }
            }
            for &(rect, decision) in &overlay.agent_approval_buttons {
                if contains(rect) {
                    ws.resolve_agent_approval(decision);
                    ws.focus = FocusPane::Right;
                    return;
                }
            }
        }
        for &(rect, idx) in &overlay.restore_buttons {
            if contains(rect) {
                ws.restore_change(idx);
                return;
            }
        }
        for &(rect, idx) in &overlay.right_rows {
            if contains(rect) {
                ws.right_selected = idx;
                ws.focus = FocusPane::Right;
                match ws.right_tab {
                    RightTab::Outline => {
                        if let Some(item) = ws.outline_items().get(idx) {
                            let line = item.line;
                            let session = ws.active_session_mut();
                            session.cursor = SourcePos { line, byte_col: 0 };
                            session.preferred_col = None;
                            session.pending_scroll_to_cursor = true;
                            ws.focus = FocusPane::Center;
                        }
                    }
                    RightTab::Backlinks => {
                        if let Some(bl) = ws.backlinks().get(idx).cloned() {
                            let _ = ws.open_note_tab(&bl.source, Some(bl.line));
                        }
                    }
                    _ => {}
                }
                return;
            }
        }
        if ws.active_session().mode == Mode::Read {
            for &(rect, placement_idx) in &overlay.image_slice_rects {
                if contains(rect)
                    && let Some(p) = layout.placements.get(placement_idx)
                    && let Some(diag_idx) = layout.diagram_index_at_line(p.source_line)
                    && let Some(block) = layout.diagrams.get(diag_idx)
                {
                    ws.open_diagram_viewer(diag_idx, block.source.clone());
                    return;
                }
            }
        }
    }

    // Forward document scrolling and clicks inside center viewport (or right rail Agent scroll).
    if matches!(
        mouse.kind,
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
    ) && ws.right_tab == RightTab::Agent
        && ws.right_rail_visible(term_width)
        && mouse.column >= overlay.content_origin_x + overlay.content_width
    {
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_add(3);
            }
            MouseEventKind::ScrollDown => {
                ws.agent.scroll_from_bottom = ws.agent.scroll_from_bottom.saturating_sub(3);
            }
            _ => {}
        }
        return;
    }
    let session = ws.active_session_mut();
    match mouse.kind {
        MouseEventKind::ScrollUp => {
            session.scroll_row = session.scroll_row.saturating_sub(3);
        }
        MouseEventKind::ScrollDown => {
            let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
            session.scroll_row = (session.scroll_row + 3).min(max_scroll);
        }
        MouseEventKind::Down(_) => {
            if mouse.row < overlay.content_origin_y
                || mouse.row >= overlay.content_origin_y + overlay.viewport_rows
                || mouse.column < overlay.content_origin_x
                || mouse.column >= overlay.content_origin_x + overlay.content_width
            {
                return;
            }
            let rel_row = mouse.row - overlay.content_origin_y;
            let vrow = session.scroll_row + rel_row as usize;
            let col = (mouse.column - overlay.content_origin_x) as usize;
            let target = layout.visual_to_source(VisualPos { vrow, col });
            session.cursor = target;
            session.preferred_col = None;
            session.pending_table_space = None;
            session.diagram_drawer_collapsed = None;
            ws.focus = FocusPane::Center;
            let off = ws.active_session().byte_offset_of_cursor();
            let _ = ws.follow_wikilink_at(off);
        }
        _ => {}
    }
}

fn apply_settings_click(ws: &mut Workspace, action: SettingsClick) {
    match action {
        SettingsClick::SelectTheme(slug) => ws.apply_theme_slug(slug),
        SettingsClick::SetDarkLight(dark) => {
            let next = current_family_variant(&ws.palette.slug, dark);
            ws.apply_theme_slug(next);
        }
        SettingsClick::OpenCustomTheme => {
            ws.settings.open = false;
            if ws.open_custom_theme_tab().is_err() {
                ws.toast = Some(tr(ws.lang, Key::SettingsOpenCustomFailed).to_owned());
            }
        }
        SettingsClick::SetDefaultMode(mode) => ws.apply_default_mode(mode),
        SettingsClick::SetGraphics(proto) => ws.apply_graphics_protocol(proto),
        SettingsClick::SetOsc66(enabled) => ws.apply_osc66_scale(enabled),
        SettingsClick::SelectProfile(idx) => ws.select_settings_profile(idx),
        SettingsClick::EditField(field) => {
            ws.settings.editing_field = Some(field);
            ws.settings.selected_row = match field {
                AgentField::BaseUrl => 1,
                AgentField::ApiKey => 2,
            };
        }
        SettingsClick::ToggleShowKey => ws.settings.show_api_key = !ws.settings.show_api_key,
        SettingsClick::TestConnection => ws.test_settings_connection(),
        SettingsClick::CopyMcp => ws.copy_mcp_config(),
        SettingsClick::OpenConfigToml => {
            ws.settings.open = false;
            if ws.open_config_toml_tab().is_err() {
                ws.toast = Some(tr(ws.lang, Key::StatusOpenConfigFailed).to_owned());
            }
        }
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
                    Err(SaveError::Io(_)) => tr(lang, Key::StatusSaveFailed).to_owned(),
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

fn switch_workspace_mode(
    ws: &mut Workspace,
    old_layout: &VisualLayout,
    next_mode: Mode,
    rasterizer: &mut Rasterizer,
    content_w: usize,
    viewport_rows: usize,
) {
    let proto = ws.proto;
    let lang = ws.lang;
    let osc66 = ws.osc66_enabled;
    let palette = ws.palette.clone();
    switch_mode_with_osc66(
        ws.active_session_mut(),
        old_layout,
        next_mode,
        rasterizer,
        proto,
        lang,
        osc66,
        &palette,
        content_w,
        viewport_rows,
    );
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
    switch_mode_with_osc66(
        session,
        old_layout,
        next_mode,
        rasterizer,
        proto,
        lang,
        true,
        palette,
        content_w,
        viewport_rows,
    );
}

#[allow(clippy::too_many_arguments)]
fn switch_mode_with_osc66(
    session: &mut DocSession,
    old_layout: &VisualLayout,
    next_mode: Mode,
    rasterizer: &mut Rasterizer,
    proto: Proto,
    lang: Lang,
    osc66_heading_scale: bool,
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
        osc66_heading_scale,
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
