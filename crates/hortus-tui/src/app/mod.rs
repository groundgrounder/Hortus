// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Dirty-gated interactive event loop delegating all terminal output to `FrameWriter`.

pub(crate) mod doc_keys;
pub mod external_editor;
mod folder_dialog_keys;
mod keys;
mod mouse;
mod rail_keys;
mod settings_keys;
mod signals;
pub mod vim;

pub use keys::handle_workspace_key;
pub use mouse::handle_workspace_mouse;

use crate::doc::Mode;
use crate::doc::layout::{
    LayoutParams, VisualLayout, VisualLayoutCache, build_visual_layout, ensure_visual_pos_visible,
};
use crate::doc::session::DocSession;
use crate::graphics::Rasterizer;
use crate::i18n::Lang;
use crate::render::{
    RenderOverlay, desired_cursor_shape, is_viewport_too_small, render_workspace_frame,
    should_show_cursor, workspace_geometry,
};
use crate::tty::frame_writer::Osc66Payload;
use crate::tty::{
    CellMetrics, FrameCommit, FrameWriter, ImageRegistry, Proto, ProtoArg, TerminalGuard,
};
use crate::workspace::index::INDEX_IDLE_CHUNK;
use crate::workspace::startup::{record_last_opened_folder, resolve_startup_target};
use crate::workspace::{
    AgentField, CliOpenOptions, FocusPane, Keymap, LeftTab, RightTab, Workspace, WorkspaceEnv,
};
use crossterm::event::{self, Event, KeyEventKind, MouseEventKind};
use ratatui_core::layout::Rect;
use std::io::IsTerminal as _;
use std::path::Path;
use std::time::Duration;

pub struct RunOptions<'a> {
    pub path: &'a Path,
    pub explicit_path: bool,
    pub mode: Option<Mode>,
    pub proto_arg: Option<ProtoArg>,
    pub lang: Option<Lang>,
    pub theme: Option<&'a str>,
    pub keymap: Option<Keymap>,
}

pub fn run_interactive(opts: RunOptions<'_>) -> Result<(), String> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(
            "hortus tui requires an interactive terminal (stdin and stdout must be TTYs)".into(),
        );
    }

    let env = WorkspaceEnv::from_env(true);
    let save_last_folder = env.create_history_snapshot;
    let (resolved_path, startup_toast_key) =
        resolve_startup_target(opts.path, opts.explicit_path, env.dirs.as_ref())?;

    let mut ws = Workspace::open_with_cli_options(
        &resolved_path,
        CliOpenOptions {
            mode: opts.mode,
            proto_arg: opts.proto_arg,
            theme: opts.theme.map(str::to_owned),
            lang: opts.lang,
            keymap: opts.keymap,
        },
        env,
    )
    .map_err(|e| e.to_string())?;
    if save_last_folder
        && ws.is_folder()
        && let Some(root) = ws.folder_root()
    {
        record_last_opened_folder(ws.cache_dir.as_deref(), root);
    }
    if ws.toast.is_none()
        && let Some(key) = startup_toast_key
    {
        ws.toast = Some(crate::i18n::tr(ws.lang, key).to_owned());
    }

    let _panic_guard = signals::PanicHookGuard::install();
    let exit_signals = signals::SignalExitGuard::install()?;
    let in_tmux = crate::tty::is_in_tmux_from_env();
    let mut guard = TerminalGuard::enter_with_options(
        ws.proto,
        ws.mouse_enabled,
        crate::tty::supports_kitty_keyboard_from_env(),
    )?;
    let (init_w, init_h) = crossterm::terminal::size().map_err(|e| e.to_string())?;
    let mut current_area = Rect::new(0, 0, init_w, init_h);
    ws.last_frame_width = init_w;
    ws.last_frame_height = init_h;
    let mut writer = FrameWriter::new(current_area)?;
    if ws.proto.supports_images() && !ws.palette.ansi {
        Rasterizer::warm_fonts_async();
    }
    let mut rasterizer = Rasterizer::new();
    let mut last_thought_tick: Option<u64> = None;

    let mut dirty = true;
    let mut layout_cache = VisualLayoutCache::new();
    let mut last_layout: Option<std::sync::Arc<VisualLayout>> = None;
    let mut last_overlay = RenderOverlay::default();
    let mut last_geom = workspace_geometry(current_area, &ws);

    loop {
        if exit_signals.should_exit() {
            break;
        }
        if ws.poll_fs_events() {
            dirty = true;
        }
        if ws.poll_config_and_theme_changes_throttled() {
            dirty = true;
        }
        if ws.poll_agent_events() {
            dirty = true;
        }
        if ws.poll_settings_connection() {
            dirty = true;
        }
        let thought_tick = ws.agent.active_thought_tenth_sec();
        if thought_tick != last_thought_tick {
            last_thought_tick = thought_tick;
            if thought_tick.is_some() {
                dirty = true;
            }
        }

        if dirty {
            let (cols, rows) = crossterm::terminal::size().map_err(|e| e.to_string())?;
            current_area = Rect::new(0, 0, cols, rows);
            guard.refresh_cell_metrics();
            ws.last_frame_width = cols;
            ws.last_frame_height = rows;
            ws.clamp_focus_for_width(cols);
            if is_viewport_too_small(current_area) {
                ws.pending_ctrl_w = false;
                ws.pending_rail_g = false;
                ws.clear_pending_confirms();
            }

            if ws.pending_raster_clear {
                guard.registry.queue_clear_all();
                guard.proto = ws.proto;
                ws.pending_raster_clear = false;
            }

            if let Some(mouse_on) = ws.pending_mouse_toggle.take() {
                let mut stdout = std::io::stdout();
                guard.set_mouse_capture(&mut stdout, mouse_on)?;
            }

            let geom = workspace_geometry(current_area, &ws);
            let layout = build_workspace_layout_cached(
                &mut ws,
                &mut layout_cache,
                &mut rasterizer,
                &mut guard.registry,
                guard.cell_metrics,
                geom.content_width as usize,
                geom.viewport_rows as usize,
            );
            let mut clip_text = ws.pending_clipboard_osc52.take();
            if let Some(ref text) = clip_text {
                let fb = crate::tty::try_linux_clipboard_fallback(text);
                if crate::tty::terminal_likely_lacks_osc52() {
                    clip_text = None;
                    if fb != crate::tty::ClipboardFallbackResult::Copied {
                        ws.toast = Some(
                            crate::i18n::tr(ws.lang, crate::i18n::Key::StatusClipboardFailed)
                                .to_owned(),
                        );
                    }
                }
            }
            if (ws.left_tab == LeftTab::Tags || ws.right_tab == RightTab::Backlinks)
                && !ws.pending_index_files.is_empty()
            {
                ws.flush_pending_index();
            }
            let proto = ws.proto;
            let palette = ws.palette.clone();
            let show_cursor = should_show_cursor(&ws);
            let cursor_shape = desired_cursor_shape(&ws);
            let cell_metrics = guard.cell_metrics;
            let (frame_overlay, cursor) =
                writer.render(current_area, &mut guard.registry, |frame, reg| {
                    let ov = render_workspace_frame(
                        frame,
                        &ws,
                        &layout,
                        &mut rasterizer,
                        reg,
                        cell_metrics,
                    );
                    let cur = show_cursor.then_some(ov.cursor_screen).flatten();
                    (ov, cur)
                })?;
            let images = frame_overlay.collect_frame_images(&layout);
            let osc66: Vec<Osc66Payload<'_>> = frame_overlay
                .osc66_runs
                .iter()
                .map(|run| Osc66Payload {
                    screen_row: run.screen_row,
                    screen_col: run.screen_col,
                    scale: run.scale,
                    text: run.text.as_str(),
                    fg: palette.heading_fg,
                    bg: palette.doc_bg,
                    ansi: palette.ansi,
                })
                .collect();
            writer.flush_stdout(
                &mut guard,
                FrameCommit {
                    proto,
                    images,
                    osc66,
                    clipboard_osc52: clip_text.as_deref(),
                    in_tmux,
                    cursor,
                    cursor_shape,
                },
            )?;
            ws.diagram_viewer.set_pan_bounds(
                frame_overlay.diagram_viewer_max_pan.0,
                frame_overlay.diagram_viewer_max_pan.1,
            );
            last_geom = geom;
            last_layout = Some(layout);
            last_overlay = frame_overlay;
            dirty = false;
        }

        let poll_timeout = if !ws.pending_index_files.is_empty() {
            Duration::from_millis(8)
        } else if ws.agent.is_busy()
            || ws.settings.is_testing_connection()
            || ws.history_snapshot_pending()
            || ws.changes_refresh_pending()
        {
            Duration::from_millis(32)
        } else if ws.agent.active_thought_tenth_sec().is_some() {
            Duration::from_millis(100)
        } else {
            Duration::from_millis(120)
        };
        let poll_ready = match event::poll(poll_timeout) {
            Ok(ready) => ready,
            Err(_) if exit_signals.should_exit() => break,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        };
        if exit_signals.should_exit() {
            break;
        }
        if !poll_ready {
            if !ws.pending_index_files.is_empty() {
                let indexed = ws.index_next_batch(INDEX_IDLE_CHUNK);
                if indexed > 0 {
                    if ws.left_tab == LeftTab::Search && !ws.search_query.as_str().trim().is_empty()
                    {
                        ws.update_search_hits();
                        dirty = true;
                    } else if ws.left_tab == LeftTab::Tags
                        || ws.right_tab == RightTab::Backlinks
                        || (ws.left_tab == LeftTab::Files && ws.active_tag_filter.is_some())
                    {
                        dirty = true;
                    } else if ws.quick_open.open && !ws.quick_open.query.as_str().trim().is_empty()
                    {
                        ws.rebuild_quick_open_entries();
                        dirty = true;
                    }
                }
            }
            continue;
        }

        let mut should_quit = false;
        let first_event = match event::read() {
            Ok(ev) => ev,
            Err(_) if exit_signals.should_exit() => break,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        };
        let mut first = Some(first_event);

        while let Some(ev) = first.take().or_else(|| {
            event::poll(Duration::ZERO)
                .ok()
                .filter(|&ready| ready)
                .and_then(|_| event::read().ok())
        }) {
            match ev {
                Event::Resize(w, h) => {
                    let next_area = Rect::new(0, 0, w, h);
                    let metrics_changed = guard.refresh_cell_metrics();
                    if next_area != current_area || metrics_changed {
                        current_area = next_area;
                        ws.last_frame_width = w;
                        ws.last_frame_height = h;
                        ws.clamp_focus_for_width(w);
                        if is_viewport_too_small(next_area) {
                            ws.pending_ctrl_w = false;
                            ws.pending_rail_g = false;
                            ws.clear_pending_confirms();
                        }
                        last_geom = workspace_geometry(current_area, &ws);
                        dirty = true;
                        break;
                    }
                }
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    if let Some(layout) = last_layout.as_ref() {
                        if let Some(first_ch) = plain_doc_insert_char(&ws, key) {
                            let mut batch = String::new();
                            batch.push(first_ch);
                            while event::poll(Duration::ZERO).ok().unwrap_or(false) {
                                let Ok(next_ev) = event::read() else {
                                    break;
                                };
                                if let Event::Key(next_key) = next_ev
                                    && let Some(ch) = plain_doc_insert_char(&ws, next_key)
                                {
                                    batch.push(ch);
                                } else {
                                    first = Some(next_ev);
                                    break;
                                }
                            }
                            ws.active_session_mut().insert_text(&batch);
                            ws.toast = None;
                            dirty = true;
                            if first.is_none() {
                                break;
                            }
                            continue;
                        }
                        if handle_workspace_key(
                            key,
                            &mut ws,
                            layout,
                            &mut rasterizer,
                            &mut guard.registry,
                            guard.cell_metrics,
                            last_geom.content_width as usize,
                            last_geom.viewport_rows as usize,
                            current_area.width,
                        ) {
                            should_quit = true;
                            break;
                        }
                        dirty = true;
                        break;
                    }
                }
                Event::Key(_) | Event::FocusGained | Event::FocusLost => {}
                Event::Mouse(mouse) => {
                    if is_viewport_too_small(current_area) {
                        continue;
                    }
                    match mouse.kind {
                        MouseEventKind::Moved
                        | MouseEventKind::Up(_)
                        | MouseEventKind::Drag(_)
                        | MouseEventKind::ScrollLeft
                        | MouseEventKind::ScrollRight => {}
                        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                            if let Some(layout) = last_layout.as_ref()
                                && handle_workspace_mouse(
                                    mouse,
                                    &mut ws,
                                    layout,
                                    &last_overlay,
                                    last_geom.viewport_rows as usize,
                                    current_area.width,
                                )
                            {
                                dirty = true;
                                break;
                            }
                        }
                        MouseEventKind::Down(
                            crossterm::event::MouseButton::Left
                            | crossterm::event::MouseButton::Middle,
                        ) => {
                            if let Some(layout) = last_layout.as_ref()
                                && handle_workspace_mouse(
                                    mouse,
                                    &mut ws,
                                    layout,
                                    &last_overlay,
                                    last_geom.viewport_rows as usize,
                                    current_area.width,
                                )
                            {
                                dirty = true;
                                break;
                            }
                        }
                        MouseEventKind::Down(_) => {}
                    }
                }
                Event::Paste(pasted) => {
                    if apply_paste_event(&mut ws, &pasted) {
                        dirty = true;
                        break;
                    }
                }
            }
        }

        if should_quit || exit_signals.should_exit() {
            break;
        }
        if let Some(req) = ws.pending_external_editor.take() {
            let (cols, rows) =
                crossterm::terminal::size().unwrap_or((current_area.width, current_area.height));
            current_area = Rect::new(0, 0, cols, rows);
            if let Err(err) = external_editor::launch_external_editor_on_tty(
                &mut guard,
                &mut writer,
                &mut ws,
                &req,
                current_area,
            ) {
                ws.toast = Some(err);
            }
            if exit_signals.should_exit() {
                break;
            }
            let (cols, rows) =
                crossterm::terminal::size().unwrap_or((current_area.width, current_area.height));
            current_area = Rect::new(0, 0, cols, rows);
            dirty = true;
        }
    }
    Ok(())
}

pub fn apply_paste_event(ws: &mut Workspace, pasted: &str) -> bool {
    if is_viewport_too_small(Rect::new(0, 0, ws.last_frame_width, ws.last_frame_height)) {
        ws.pending_ctrl_w = false;
        ws.pending_rail_g = false;
        ws.clear_pending_confirms();
        return false;
    }
    if pasted.is_empty() || ws.diagram_viewer.open {
        return false;
    }
    if ws.settings.open {
        return match ws.settings.editing_field {
            Some(AgentField::BaseUrl) => ws.settings.base_url_draft.insert_str(pasted),
            Some(AgentField::ApiKey) => ws.settings.api_key_draft.insert_str(pasted),
            None => false,
        };
    }
    if ws.folder_dialog.open {
        if ws.folder_dialog.input.insert_str(pasted) {
            ws.folder_dialog.feedback = None;
            ws.pending_switch_folder_confirm = None;
            return true;
        }
        return false;
    }
    if ws.quick_open.open {
        if ws.quick_open.query.insert_str(pasted) {
            ws.quick_open.selected = 0;
            ws.rebuild_quick_open_entries();
            return true;
        }
        return false;
    }
    if ws.focus == FocusPane::Left && ws.left_tab == LeftTab::Search {
        if ws.search_query.insert_str(pasted) {
            ws.left_selected = 0;
            ws.update_search_hits();
            return true;
        }
        return false;
    }
    if ws.focus == FocusPane::Right && ws.right_tab == RightTab::Agent {
        if ws.agent.draft.insert_str(pasted) {
            ws.agent.sync_slash_picker();
            return true;
        }
        return false;
    }
    if ws.keymap == Keymap::Vim && ws.focus == FocusPane::Center {
        if let Some(prompt) = ws.vim.prompt.as_mut() {
            return prompt.input.insert_str(pasted);
        }
        if ws.active_session().mode != Mode::Read && ws.vim.mode != vim::VimMode::Insert {
            return false;
        }
    }
    if ws.focus == FocusPane::Center && ws.active_session().mode != Mode::Read {
        ws.active_session_mut().insert_text(pasted);
        ws.toast = None;
        return true;
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_session_layout(
    session: &mut DocSession,
    proto: Proto,
    lang: Lang,
    osc66_heading_scale: bool,
    vim_drawer_opt_in: bool,
    palette: &crate::theme::Palette,
    cell_metrics: CellMetrics,
    image_registry: &mut ImageRegistry,
    rasterizer: &mut Rasterizer,
    content_width: usize,
) -> VisualLayout {
    if vim_drawer_opt_in {
        session.sync_expanded_drawer_for_cursor();
    } else {
        session.expanded_drawer = None;
    }
    let parsed = session.ensure_parsed_mut();
    build_visual_layout(LayoutParams {
        text: &parsed.text,
        mode: session.mode,
        proto,
        lang,
        cursor: session.cursor,
        kind: session.kind,
        syntax_lang: session.syntax_lang.as_deref(),
        active_table_cell: session.active_table_cell,
        pending_table_space: session.pending_table_space,
        content_width,
        collapsed_drawer: session.collapsed_drawer,
        vim_drawer_opt_in,
        expanded_drawer: session.expanded_drawer,
        osc66_heading_scale,
        cell_metrics,
        image_registry,
        palette,
        rasterizer,
        parsed: Some(&parsed),
    })
}

#[allow(clippy::too_many_arguments)]
pub fn build_workspace_layout_cached(
    ws: &mut Workspace,
    cache: &mut VisualLayoutCache,
    rasterizer: &mut Rasterizer,
    image_registry: &mut ImageRegistry,
    cell_metrics: CellMetrics,
    content_width: usize,
    viewport_rows: usize,
) -> std::sync::Arc<VisualLayout> {
    if (ws.left_tab == LeftTab::Tags || ws.right_tab == RightTab::Backlinks)
        && !ws.pending_index_files.is_empty()
    {
        ws.flush_pending_index();
    }
    let tab_id = ws.active_tab_ref().id;
    let proto = ws.proto;
    let lang = ws.lang;
    let osc66 = ws.osc66_enabled;
    let vim_drawer_opt_in = ws.keymap == Keymap::Vim;
    let palette = ws.palette.clone();
    let (layout, hit) = {
        let session = ws.active_session_mut();
        let (layout, hit) = cache.get_or_build(
            tab_id,
            session,
            proto,
            lang,
            osc66,
            vim_drawer_opt_in,
            &palette,
            cell_metrics,
            image_registry,
            rasterizer,
            content_width,
            build_session_layout,
        );
        sync_scroll_for_mode(&layout, session, viewport_rows);
        (layout, hit)
    };
    if hit {
        ws.layout_cache_hits = ws.layout_cache_hits.saturating_add(1);
    } else {
        ws.layout_build_count = ws.layout_build_count.saturating_add(1);
    }
    layout
}

fn plain_doc_insert_char(ws: &Workspace, key: crossterm::event::KeyEvent) -> Option<char> {
    if key.kind != KeyEventKind::Press
        || ws.settings.open
        || ws.quick_open.open
        || ws.folder_dialog.open
        || ws.diagram_viewer.open
        || ws.pending_ctrl_w
        || ws.pending_rail_g
        || ws.focus != FocusPane::Center
        || ws.active_session().mode == Mode::Read
        || crate::ui::text_input::has_shortcut_modifier(key.modifiers)
    {
        return None;
    }
    if ws.keymap == Keymap::Vim && (ws.vim.mode != vim::VimMode::Insert || ws.vim.prompt.is_some())
    {
        return None;
    }
    match key.code {
        crossterm::event::KeyCode::Char(ch) if !ch.is_control() => Some(ch),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_workspace_layout(
    ws: &mut Workspace,
    rasterizer: &mut Rasterizer,
    image_registry: &mut ImageRegistry,
    cell_metrics: CellMetrics,
    content_width: usize,
    viewport_rows: usize,
) -> VisualLayout {
    if (ws.left_tab == LeftTab::Tags || ws.right_tab == RightTab::Backlinks)
        && !ws.pending_index_files.is_empty()
    {
        ws.flush_pending_index();
    }
    let proto = ws.proto;
    let lang = ws.lang;
    let osc66 = ws.osc66_enabled;
    let vim_drawer_opt_in = ws.keymap == Keymap::Vim;
    let palette = ws.palette.clone();
    let session = ws.active_session_mut();
    let layout = build_session_layout(
        session,
        proto,
        lang,
        osc66,
        vim_drawer_opt_in,
        &palette,
        cell_metrics,
        image_registry,
        rasterizer,
        content_width,
    );
    sync_scroll_for_mode(&layout, session, viewport_rows);
    layout
}

pub(crate) fn sync_scroll_for_mode(
    layout: &VisualLayout,
    session: &mut DocSession,
    viewport_rows: usize,
) {
    let cv = layout.cursor_visual_pos(
        session.cursor,
        session.cursor_affinity,
        session.active_table_cell,
        session.pending_table_space,
    );
    if session.pending_scroll_to_cursor {
        ensure_visual_pos_visible(layout, cv, &mut session.scroll_row, viewport_rows);
        session.pending_scroll_to_cursor = false;
        session.free_scroll = false;
    } else if session.mode == Mode::Read || session.free_scroll {
        let max_scroll = layout.total_rows().saturating_sub(viewport_rows);
        session.scroll_row = session.scroll_row.min(max_scroll);
    } else {
        ensure_visual_pos_visible(layout, cv, &mut session.scroll_row, viewport_rows);
    }
    let cursor_vrow = cv.vrow;
    let anchor_line = layout
        .rows
        .iter()
        .skip(session.scroll_row)
        .take(viewport_rows.max(1))
        .filter_map(|r| r.source_line)
        .find(|&l| layout.line_to_first_vrow.get(l).copied().unwrap_or(0) >= session.scroll_row)
        .or_else(|| {
            layout
                .rows
                .get(session.scroll_row)
                .and_then(|r| r.source_line)
        })
        .unwrap_or(session.cursor.line);
    session.last_viewport_rows = viewport_rows;
    session.last_scroll_row = session.scroll_row;
    session.last_scroll_anchor_line = anchor_line;
    session.last_cursor_in_viewport = cursor_vrow >= session.scroll_row
        && cursor_vrow < session.scroll_row.saturating_add(viewport_rows);
}
