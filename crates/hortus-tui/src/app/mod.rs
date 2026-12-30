// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Interactive terminal event loop powered by Ratatui and Crossterm.

mod keys;
mod mouse;

pub use keys::handle_workspace_key;
pub use mouse::handle_workspace_mouse;

use crate::doc::Mode;
use crate::doc::layout::{LayoutParams, VisualLayout, build_visual_layout, ensure_cursor_visible};
use crate::doc::session::DocSession;
use crate::graphics::Rasterizer;
use crate::i18n::Lang;
use crate::render::{
    RenderOverlay, UploadedImages, render_workspace_frame, should_show_cursor, workspace_geometry,
};
use crate::tty::{Proto, ProtoArg, encode_virtual_delete};
use crate::workspace::{
    AgentField, FocusPane, LeftTab, OpenOptions, RightTab, Workspace, WorkspaceEnv,
};
use base64::Engine as _;
use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind};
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
        ws.poll_settings_connection();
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
        if should_show_cursor(&ws)
            && let Some((cx, cy)) = overlay.cursor_screen
        {
            let _ = terminal.set_cursor_position((cx, cy));
            let _ = terminal.show_cursor();
        } else {
            let _ = terminal.hide_cursor();
        }

        let poll_timeout = if ws.agent.is_busy() || ws.settings.is_testing_connection() {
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
                        Some(AgentField::BaseUrl) => {
                            ws.settings.base_url_draft.insert_str(&pasted);
                        }
                        Some(AgentField::ApiKey) => {
                            ws.settings.api_key_draft.insert_str(&pasted);
                        }
                        None => {}
                    }
                } else if ws.quick_open.open {
                    ws.quick_open.query.insert_str(&pasted);
                    ws.quick_open.selected = 0;
                    ws.rebuild_quick_open_entries();
                } else if ws.focus == FocusPane::Left && ws.left_tab == LeftTab::Search {
                    ws.search_query.insert_str(&pasted);
                    ws.left_selected = 0;
                    ws.update_search_hits();
                } else if ws.focus == FocusPane::Right && ws.right_tab == RightTab::Agent {
                    ws.agent.draft.insert_str(&pasted);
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

pub(super) fn sync_scroll_for_mode(
    layout: &VisualLayout,
    session: &mut DocSession,
    viewport_rows: usize,
) {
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
