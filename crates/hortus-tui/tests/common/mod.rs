// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Shared Workspace test harness and snapshot hygiene assertions.

#![allow(dead_code)]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use hortus_config::Directories;
use hortus_tui::app::{build_workspace_layout, handle_workspace_key, handle_workspace_mouse};
use hortus_tui::doc::Mode;
use hortus_tui::doc::layout::VisualLayout;
use hortus_tui::graphics::Rasterizer;
use hortus_tui::i18n::Lang;
use hortus_tui::render::{RenderOverlay, render_workspace_frame, workspace_geometry};
use hortus_tui::tty::{CellMetrics, ImageRegistry, ProtoArg};
use hortus_tui::ui::grapheme_width;
use hortus_tui::workspace::{OpenOptions, Workspace};
use ratatui_core::backend::TestBackend;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::terminal::Terminal;

pub const FORBIDDEN_BOX_CHARS: [char; 10] = ['│', '┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼'];

pub fn test_dirs(tmp: &tempfile::TempDir) -> Directories {
    Directories {
        config: tmp.path().join("config"),
        cache: tmp.path().join("cache"),
        data: tmp.path().join("data"),
    }
}

pub fn wait_for_snapshot_ready(ws: &mut Workspace) -> String {
    if ws.history_session_id.is_none() {
        assert!(
            ws.start_history_tracking(),
            "failed to start async snapshot: {:?} ({:?})",
            ws.toast,
            ws.history_note
        );
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while ws.history_snapshot_pending() && std::time::Instant::now() < deadline {
        ws.poll_history_events();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    ws.history_session_id
        .clone()
        .expect("async snapshot must produce history_session_id")
}

pub fn wait_for_changes_ready(ws: &mut Workspace) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while ws.changes_refresh_pending() && std::time::Instant::now() < deadline {
        ws.poll_history_events();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

pub fn open_ws_options(mode: Option<Mode>, proto_arg: ProtoArg, lang: Lang) -> OpenOptions {
    OpenOptions {
        mode,
        proto_arg: Some(proto_arg),
        theme: None,
        lang,
    }
}

pub fn buffer_text(buf: &Buffer) -> String {
    let area = buf.area();
    let mut out = String::new();
    for y in area.y..area.bottom() {
        let mut x = area.x;
        while x < area.right() {
            let sym = buf.cell((x, y)).map_or(" ", |c| c.symbol());
            out.push_str(sym);
            x += grapheme_width(sym).max(1) as u16;
        }
        out.push('\n');
    }
    out
}

pub fn assert_clean_snapshot(content: &str, label: &str, secret: &str) {
    for ch in FORBIDDEN_BOX_CHARS {
        assert!(
            !content.contains(ch),
            "{label} contains forbidden box-drawing char {ch:?}"
        );
    }
    assert!(
        !content.contains(secret),
        "{label} leaked a plaintext secret"
    );
    assert!(
        !content.contains("sk-"),
        "{label} contains a key-like plaintext token"
    );
}

pub struct WorkspaceHarness {
    pub ws: Workspace,
    pub rasterizer: Rasterizer,
    pub image_registry: ImageRegistry,
    pub cell_metrics: CellMetrics,
    pub cols: u16,
    pub rows: u16,
    pub terminal: Terminal<TestBackend>,
    pub last_layout: Option<VisualLayout>,
    pub last_overlay: RenderOverlay,
}

impl WorkspaceHarness {
    pub fn new(ws: Workspace, cols: u16, rows: u16) -> Self {
        Self {
            ws,
            rasterizer: Rasterizer::new(),
            image_registry: ImageRegistry::default(),
            cell_metrics: CellMetrics::DEFAULT,
            cols,
            rows,
            terminal: Terminal::new(TestBackend::new(cols, rows)).unwrap(),
            last_layout: None,
            last_overlay: RenderOverlay::default(),
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        self.ws.last_frame_width = cols;
        self.ws.last_frame_height = rows;
        self.ws.clamp_focus_for_width(cols);
        self.terminal = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    }

    pub fn frame(&mut self) {
        self.ws.last_frame_width = self.cols;
        self.ws.last_frame_height = self.rows;
        self.ws.clamp_focus_for_width(self.cols);
        let area = Rect::new(0, 0, self.cols, self.rows);
        let geom = workspace_geometry(area, &self.ws);
        let layout = build_workspace_layout(
            &mut self.ws,
            &mut self.rasterizer,
            &mut self.image_registry,
            self.cell_metrics,
            geom.content_width as usize,
            geom.viewport_rows as usize,
        );
        let mut overlay = RenderOverlay::default();
        let ws = &self.ws;
        let rasterizer = &mut self.rasterizer;
        let image_registry = &mut self.image_registry;
        let cell_metrics = self.cell_metrics;
        self.terminal
            .draw(|f| {
                overlay = render_workspace_frame(
                    f,
                    ws,
                    &layout,
                    rasterizer,
                    image_registry,
                    cell_metrics,
                );
            })
            .unwrap();
        self.ws.diagram_viewer.set_pan_bounds(
            overlay.diagram_viewer_max_pan.0,
            overlay.diagram_viewer_max_pan.1,
        );
        self.last_layout = Some(layout);
        self.last_overlay = overlay;
    }

    pub fn frame_text(&mut self) -> String {
        self.frame();
        self.buffer_text()
    }

    pub fn layout(&self) -> &VisualLayout {
        self.last_layout.as_ref().expect("frame before layout")
    }

    pub fn press_quit(&mut self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        let area = Rect::new(0, 0, self.cols, self.rows);
        let geom = workspace_geometry(area, &self.ws);
        let layout = self.last_layout.take().expect("frame before press");
        let quit = handle_workspace_key(
            KeyEvent::new(code, modifiers),
            &mut self.ws,
            &layout,
            &mut self.rasterizer,
            &mut self.image_registry,
            self.cell_metrics,
            geom.content_width as usize,
            geom.viewport_rows as usize,
            self.cols,
        );
        self.last_layout = Some(layout);
        quit
    }

    pub fn press(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        let _ = self.press_quit(code, modifiers);
    }

    pub fn click(&mut self, x: u16, y: u16) {
        let area = Rect::new(0, 0, self.cols, self.rows);
        let geom = workspace_geometry(area, &self.ws);
        let layout = self.last_layout.as_ref().expect("frame before click");
        handle_workspace_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: x,
                row: y,
                modifiers: KeyModifiers::empty(),
            },
            &mut self.ws,
            layout,
            &self.last_overlay,
            geom.viewport_rows as usize,
            self.cols,
        );
    }

    pub fn click_rect(&mut self, rect: Rect) {
        self.click(rect.x, rect.y);
    }

    pub fn scroll(&mut self, x: u16, y: u16, up: bool) {
        let area = Rect::new(0, 0, self.cols, self.rows);
        let geom = workspace_geometry(area, &self.ws);
        let layout = self.last_layout.as_ref().expect("frame before scroll");
        handle_workspace_mouse(
            MouseEvent {
                kind: if up {
                    MouseEventKind::ScrollUp
                } else {
                    MouseEventKind::ScrollDown
                },
                column: x,
                row: y,
                modifiers: KeyModifiers::empty(),
            },
            &mut self.ws,
            layout,
            &self.last_overlay,
            geom.viewport_rows as usize,
            self.cols,
        );
    }

    pub fn buffer(&self) -> &Buffer {
        self.terminal.backend().buffer()
    }

    pub fn buffer_text(&self) -> String {
        buffer_text(self.buffer())
    }

    pub fn type_str(&mut self, s: &str) {
        for ch in s.chars() {
            self.press(KeyCode::Char(ch), KeyModifiers::empty());
        }
    }
}
