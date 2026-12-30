use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use hortus_agent::api::{ApiCancellation, ApiConnectionConfig, ApiError};
use hortus_config::{
    API_KEYS_FILE_NAME, ApiSecretStore, Directories, FileApiSecretStore, InMemoryApiSecretStore,
};
use hortus_tui::app::{build_workspace_layout, handle_workspace_key, handle_workspace_mouse};
use hortus_tui::dump::dump_workspace_frame;
use hortus_tui::i18n::Lang;
use hortus_tui::layout::VisualLayout;
use hortus_tui::protocol::{Proto, ProtoArg};
use hortus_tui::raster::Rasterizer;
use hortus_tui::render::{
    RenderOverlay, UploadedImages, render_workspace_frame, workspace_geometry,
};
use hortus_tui::session::Mode;
use hortus_tui::theme::CATPPUCCIN_MOCHA;
use hortus_tui::workspace::{
    AgentField, ApiConnectionTester, LeftTab, LiveApiConnectionTester, OpenOptions, RightTab,
    SettingsTab, Workspace, WorkspaceEnv,
};
use ratatui_core::backend::TestBackend;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::Modifier;
use ratatui_core::terminal::Terminal;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

const FORBIDDEN_BOX_CHARS: [char; 10] = ['│', '┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼'];

struct MockTester {
    next: Mutex<Result<usize, ApiError>>,
}

impl ApiConnectionTester for MockTester {
    fn test_connection(
        &self,
        _connection: ApiConnectionConfig,
        _model: String,
        _cancel: ApiCancellation,
    ) -> Result<usize, ApiError> {
        *self.next.lock().unwrap()
    }
}

struct WsHarness {
    ws: Workspace,
    rasterizer: Rasterizer,
    cols: u16,
    rows: u16,
    terminal: Terminal<TestBackend>,
    last_layout: Option<VisualLayout>,
    last_overlay: RenderOverlay,
}

impl WsHarness {
    fn new(ws: Workspace, cols: u16, rows: u16) -> Self {
        Self {
            ws,
            rasterizer: Rasterizer::new(),
            cols,
            rows,
            terminal: Terminal::new(TestBackend::new(cols, rows)).unwrap(),
            last_layout: None,
            last_overlay: RenderOverlay::default(),
        }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        self.terminal = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    }

    fn frame(&mut self) {
        self.ws.last_frame_width = self.cols;
        let area = Rect::new(0, 0, self.cols, self.rows);
        let geom = workspace_geometry(area, &self.ws);
        let layout = build_workspace_layout(
            &mut self.ws,
            &mut self.rasterizer,
            geom.content_width as usize,
            geom.viewport_rows as usize,
        );
        let mut overlay = RenderOverlay::default();
        let ws = &self.ws;
        let rasterizer = &mut self.rasterizer;
        self.terminal
            .draw(|f| {
                overlay = render_workspace_frame(f, ws, &layout, rasterizer);
            })
            .unwrap();
        self.last_layout = Some(layout);
        self.last_overlay = overlay;
    }

    fn press(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        let area = Rect::new(0, 0, self.cols, self.rows);
        let geom = workspace_geometry(area, &self.ws);
        let layout = self.last_layout.take().expect("frame before key");
        handle_workspace_key(
            KeyEvent::new(code, modifiers),
            &mut self.ws,
            &layout,
            &mut self.rasterizer,
            geom.content_width as usize,
            geom.viewport_rows as usize,
            self.cols,
        );
        self.last_layout = Some(layout);
    }

    fn click(&mut self, x: u16, y: u16) {
        let area = Rect::new(0, 0, self.cols, self.rows);
        let geom = workspace_geometry(area, &self.ws);
        let layout = self.last_layout.take().expect("frame before click");
        handle_workspace_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: x,
                row: y,
                modifiers: KeyModifiers::empty(),
            },
            &mut self.ws,
            &layout,
            &self.last_overlay,
            geom.viewport_rows as usize,
            self.cols,
        );
        self.last_layout = Some(layout);
    }

    fn type_str(&mut self, text: &str) {
        for ch in text.chars() {
            self.press(KeyCode::Char(ch), KeyModifiers::empty());
        }
    }

    fn buffer(&self) -> &Buffer {
        self.terminal.backend().buffer()
    }

    fn buffer_text(&self) -> String {
        let buf = self.buffer();
        let area = buf.area();
        let mut out = String::new();
        for y in area.y..area.bottom() {
            let mut x = area.x;
            while x < area.right() {
                let sym = buf.cell((x, y)).map_or(" ", |c| c.symbol());
                out.push_str(sym);
                x += hortus_tui::layout::grapheme_width(sym).max(1) as u16;
            }
            out.push('\n');
        }
        out
    }

    fn assert_no_box_chars(&self) {
        let txt = self.buffer_text();
        for ch in FORBIDDEN_BOX_CHARS {
            assert!(
                !txt.contains(ch),
                "found forbidden box-drawing char {ch:?} in:\n{txt}"
            );
        }
    }
}

fn make_dirs(tmp: &tempfile::TempDir) -> Directories {
    Directories {
        config: tmp.path().join("cfg"),
        cache: tmp.path().join("cache"),
        data: tmp.path().join("data"),
    }
}

fn populate_sample_vault(root: &std::path::Path) {
    fs::create_dir_all(root).unwrap();
    fs::write(
        root.join("alpha.md"),
        "\
---
tags: [arch, tui]
---
# 终端架构总览

本文记录工作区结构，详见 [[beta#核心接口]] 与 #arch。

```mermaid
flowchart LR
  A[本地文件夹] --> B[文档会话]
  B --> C[终端内联]
```

| 项目 | 行为 |
| :--- | :--- |
| 搜索 | 实时命中正文 |
",
    )
    .unwrap();
    fs::write(
        root.join("beta.md"),
        "\
---
tags: [notes]
---
# 设计说明

第一段普通文字。

## 核心接口

这里是 unikernel_token 检索关键词，反向引用 [[alpha]]。
",
    )
    .unwrap();
}

#[test]
fn three_pane_layout_narrow_collapse_and_standalone_upgrade() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_sample_vault(&vault);
    let dirs = make_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(MockTester {
            next: Mutex::new(Ok(3)),
        }),
        true,
    );

    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env.clone(),
    )
    .unwrap();
    let mut h = WsHarness::new(ws, 140, 40);
    h.frame();
    h.assert_no_box_chars();

    let text = h.buffer_text();
    assert!(text.contains("文件"), "{text}");
    assert!(text.contains("搜索"), "{text}");
    assert!(text.contains("标签"), "{text}");
    assert!(text.contains("大纲"), "{text}");
    assert!(text.contains("反链"), "{text}");
    assert!(text.contains("改动"), "{text}");
    assert!(text.contains("Agent"), "{text}");
    assert!(text.contains("快速打开"), "{text}");
    assert!(text.contains("设置"), "{text}");

    // Verify surface hierarchy: left/right/tabline use mantle_bg, active left row uses active_row_bg, active tab/doc use doc_bg.
    let geom = workspace_geometry(Rect::new(0, 0, 140, 40), &h.ws);
    let left_rect = geom.left_rect.expect("left rail visible at 140 cols");
    let right_rect = geom.right_rect.expect("right rail visible at 140 cols");
    assert_eq!(
        h.buffer().cell((left_rect.x + 1, 2)).unwrap().bg,
        CATPPUCCIN_MOCHA.active_row_bg_color()
    );
    assert_eq!(
        h.buffer().cell((left_rect.x + 1, 3)).unwrap().bg,
        CATPPUCCIN_MOCHA.mantle_bg_color()
    );
    assert_eq!(
        h.buffer().cell((right_rect.x + 1, 2)).unwrap().bg,
        CATPPUCCIN_MOCHA.mantle_bg_color()
    );
    assert_eq!(
        h.buffer().cell((geom.center_rect.x + 1, 0)).unwrap().bg,
        CATPPUCCIN_MOCHA.doc_bg_color()
    );
    assert_eq!(
        h.buffer().cell((geom.center_rect.x + 1, 10)).unwrap().bg,
        CATPPUCCIN_MOCHA.doc_bg_color()
    );
    assert_eq!(
        h.buffer().cell((1, 39)).unwrap().bg,
        CATPPUCCIN_MOCHA.accent_fill_color()
    );
    assert_eq!(
        h.buffer().cell((40, 39)).unwrap().bg,
        CATPPUCCIN_MOCHA.bar_bg_color()
    );

    // Narrow viewport (84x32) collapses both rails automatically.
    h.resize(84, 32);
    h.frame();
    let narrow_geom = workspace_geometry(Rect::new(0, 0, 84, 32), &h.ws);
    assert!(narrow_geom.left_rect.is_none());
    assert!(narrow_geom.right_rect.is_none());

    // Digit key temporarily opens rail in narrow viewport; Esc closes it.
    h.press(KeyCode::Char('1'), KeyModifiers::empty());
    h.frame();
    assert!(
        workspace_geometry(Rect::new(0, 0, 84, 32), &h.ws)
            .left_rect
            .is_some()
    );
    h.press(KeyCode::Esc, KeyModifiers::empty());
    h.frame();
    assert!(
        workspace_geometry(Rect::new(0, 0, 84, 32), &h.ws)
            .left_rect
            .is_none()
    );

    // Manual rail toggles at 140x40.
    h.resize(140, 40);
    h.press(KeyCode::Char('b'), KeyModifiers::CONTROL);
    h.frame();
    assert!(
        workspace_geometry(Rect::new(0, 0, 140, 40), &h.ws)
            .left_rect
            .is_none()
    );
    h.press(KeyCode::Char('r'), KeyModifiers::ALT);
    h.frame();
    assert!(
        workspace_geometry(Rect::new(0, 0, 140, 40), &h.ws)
            .right_rect
            .is_none()
    );

    // Standalone file mode at 100x32: no rails, no tabline, banner + Ctrl+O upgrade keeps edits & cursor.
    let solo_path = vault.join("beta.md");
    let solo_ws = Workspace::open(
        &solo_path,
        OpenOptions {
            mode: None,
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env,
    )
    .unwrap();
    assert_eq!(solo_ws.active_session().mode, Mode::Edit);
    let mut sh = WsHarness::new(solo_ws, 100, 32);
    sh.frame();
    sh.assert_no_box_chars();
    let solo_geom = workspace_geometry(Rect::new(0, 0, 100, 32), &sh.ws);
    assert!(solo_geom.left_rect.is_none());
    assert!(solo_geom.right_rect.is_none());
    assert!(solo_geom.tabline_rect.is_none());
    assert!(solo_geom.standalone_banner_rect.is_some());
    let solo_text = sh.buffer_text();
    assert!(
        solo_text.contains("单文件模式 · 不记录文件夹会话"),
        "{solo_text}"
    );
    assert!(solo_text.contains("打开所在文件夹"), "{solo_text}");

    sh.type_str("UNSAVED_");
    let cursor_before = sh.ws.active_session().cursor;
    let text_before = sh.ws.active_session().text();
    sh.press(KeyCode::Char('o'), KeyModifiers::CONTROL);
    sh.frame();
    assert!(sh.ws.is_folder());
    assert!(sh.ws.active_session().dirty);
    assert_eq!(sh.ws.active_session().cursor, cursor_before);
    assert_eq!(sh.ws.active_session().text(), text_before);
    let upgraded_geom = workspace_geometry(Rect::new(0, 0, 100, 32), &sh.ws);
    assert!(upgraded_geom.left_rect.is_some());
    assert!(upgraded_geom.right_rect.is_some());
    assert!(upgraded_geom.tabline_rect.is_some());
}

#[test]
fn search_tags_wikilinks_outline_backlinks_quick_open_and_diagram_viewer() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_sample_vault(&vault);
    let env = WorkspaceEnv::for_dirs(
        make_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(MockTester {
            next: Mutex::new(Ok(2)),
        }),
        true,
    );

    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Kitty),
            theme: None,
            lang: Lang::Zh,
        },
        env,
    )
    .unwrap();
    let mut h = WsHarness::new(ws, 140, 40);
    h.frame();

    // 1. Search rail hits beta.md and jumps to matching line.
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    h.type_str("unikernel_token");
    h.frame();
    assert_eq!(h.ws.left_tab, LeftTab::Search);
    assert_eq!(h.ws.search_hits.len(), 1);
    assert_eq!(h.ws.search_hits[0].path, "beta.md");
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_tab_ref().display_name, "beta.md");
    assert_eq!(h.ws.active_session().cursor.line, 9);

    // 2. Backlinks rail on beta.md shows alpha.md and jumps back.
    h.press(KeyCode::Char('5'), KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.right_tab, RightTab::Backlinks);
    let bl_text = h.buffer_text();
    assert!(bl_text.contains("alpha.md"), "{bl_text}");
    assert!(bl_text.contains(":6"), "{bl_text}");
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_tab_ref().display_name, "alpha.md");

    // 3. Outline rail jumps to heading line.
    h.press(KeyCode::Char('4'), KeyModifiers::empty());
    h.frame();
    assert!(!h.ws.outline_items().is_empty());
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_session().cursor.line, 3);

    // 4. Tags rail filters Files list.
    h.press(KeyCode::Char('3'), KeyModifiers::empty());
    h.frame();
    let notes_idx = h.ws.tags().iter().position(|t| t.tag == "notes").unwrap();
    for _ in 0..notes_idx {
        h.press(KeyCode::Down, KeyModifiers::empty());
    }
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.left_tab, LeftTab::Files);
    assert_eq!(h.ws.filtered_files(), vec!["beta.md"]);
    if let Some(clear_rect) = h.last_overlay.clear_tag_rect {
        h.click(clear_rect.x, clear_rect.y);
        h.frame();
        assert_eq!(h.ws.filtered_files().len(), 2);
    }

    // 5. Wikilink [[beta#核心接口]] opens beta.md at heading line.
    h.ws.open_note_tab("alpha.md", Some(5)).unwrap();
    let line5 =
        h.ws.active_session()
            .text()
            .split('\n')
            .nth(5)
            .unwrap()
            .to_owned();
    let link_byte = line5.find("[[beta").unwrap() + 2;
    h.ws.active_session_mut().cursor.line = 5;
    h.ws.active_session_mut().cursor.byte_col = link_byte;
    h.frame();
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_tab_ref().display_name, "beta.md");
    assert_eq!(h.ws.active_session().cursor.line, 7);

    // 6. Diagram viewer opens in Read mode on Mermaid block, zooms, pans, closes with Esc.
    h.ws.open_note_tab("alpha.md", Some(9)).unwrap();
    h.frame();
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert!(h.ws.diagram_viewer.open);
    let viewer_txt = h.buffer_text();
    assert!(viewer_txt.contains("查看图表"), "{viewer_txt}");
    let z0 = h.ws.diagram_viewer.zoom;
    h.press(KeyCode::Char('+'), KeyModifiers::empty());
    assert!(h.ws.diagram_viewer.zoom > z0);
    h.press(KeyCode::Char('-'), KeyModifiers::empty());
    assert!((h.ws.diagram_viewer.zoom - z0).abs() < 1e-6);
    h.press(KeyCode::Esc, KeyModifiers::empty());
    assert!(!h.ws.diagram_viewer.open);

    // 7. Quick open (Ctrl+P) supports fuzzy note open and command triggering.
    h.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    h.type_str(">settings");
    h.frame();
    assert!(h.ws.quick_open.open);
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert!(h.ws.settings.open);
}

#[test]
fn session_snapshot_tracks_changes_outside_vault_and_restores_atomically() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_sample_vault(&vault);
    let dirs = make_dirs(&tmp);
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(MockTester {
            next: Mutex::new(Ok(1)),
        }),
        true,
    );
    let beta_path = vault.join("beta.md");
    let baseline = fs::read_to_string(&beta_path).unwrap();

    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env,
    )
    .unwrap();
    // Vault must remain completely free of hidden files or snapshot directories.
    let vault_entries: Vec<String> = fs::read_dir(&vault)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        vault_entries.iter().all(|n| !n.starts_with('.')),
        "{vault_entries:?}"
    );
    assert!(dirs.data.join("agent-sessions").is_dir());

    let mut h = WsHarness::new(ws, 140, 40);
    h.ws.open_note_tab("beta.md", Some(5)).unwrap();
    h.frame();
    h.type_str("RESTORE_ME_TOKEN ");
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.frame();
    assert!(
        fs::read_to_string(&beta_path)
            .unwrap()
            .contains("RESTORE_ME_TOKEN")
    );
    assert!(!h.ws.search_index.search("RESTORE_ME_TOKEN", 1).is_empty());

    h.ws.select_right_tab(RightTab::Changes, 140);
    h.frame();
    h.assert_no_box_chars();
    assert_eq!(h.ws.changes.len(), 1);
    let chg_txt = h.buffer_text();
    assert!(chg_txt.contains("beta.md"), "{chg_txt}");
    assert!(chg_txt.contains("恢复"), "{chg_txt}");

    // Restore from Changes rail; disk, open tab, search index, and changes list all sync.
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(fs::read_to_string(&beta_path).unwrap(), baseline);
    assert_eq!(h.ws.active_session().text(), baseline);
    assert!(h.ws.search_index.search("RESTORE_ME_TOKEN", 1).is_empty());
    assert!(h.ws.changes.is_empty());
    assert!(h.buffer_text().contains("暂无未审阅改动"));
}

#[test]
fn settings_panel_persists_theme_osc66_secret_tests_api_and_hot_reloads_config() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_sample_vault(&vault);
    let dirs = make_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let cfg_path = dirs.config.join("config.toml");
    fs::write(
        &cfg_path,
        "# Keep user comment\nfont_size = 15.0\ndefault_view = \"reading\"\ncustom_flag = \"stay\"\n",
    )
    .unwrap();

    // Real loopback HTTP server serving /v1/models for LiveApiConnectionTester.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req = [0u8; 2048];
            let _ = stream.read(&mut req);
            let body = r#"{"data":[{"id":"model-a"},{"id":"model-b"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let key_store = Arc::new(FileApiSecretStore::in_data_dir(&dirs.data));
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        key_store.clone(),
        Arc::new(LiveApiConnectionTester),
        true,
    );

    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Kitty),
            theme: None,
            lang: Lang::Zh,
        },
        env,
    )
    .unwrap();
    let mut h = WsHarness::new(ws, 140, 40);
    h.frame();

    // Open Settings -> Appearance and switch theme.
    h.press(KeyCode::Char(','), KeyModifiers::CONTROL);
    h.frame();
    h.assert_no_box_chars();
    assert!(h.ws.settings.open);
    h.ws.apply_theme_slug("tokyonight_night");
    assert_eq!(h.ws.palette.slug, "tokyonight_night");
    assert!(h.ws.pending_raster_clear);
    let after_theme = fs::read_to_string(&cfg_path).unwrap();
    assert!(after_theme.contains("# Keep user comment"));
    assert!(after_theme.contains("custom_flag = \"stay\""));
    assert!(after_theme.contains("theme = \"tokyonight_night\""));

    // Switch Editor -> Heading size to Uniform (osc66_heading_scale = false).
    h.ws.settings.tab = SettingsTab::Editor;
    h.ws.apply_osc66_scale(false);
    h.ws.settings.open = false;
    h.frame();
    assert!(h.last_overlay.osc66_runs.is_empty());
    let mut uploaded = UploadedImages::default();
    let layout = h.last_layout.as_ref().unwrap();
    let stream =
        h.last_overlay
            .encode_protocol_stream(layout, Proto::Kitty, &h.ws.palette, &mut uploaded);
    assert!(
        !stream.contains("\x1b]66;"),
        "osc66 disabled must emit 0 sequences"
    );
    // H1 heading remains bold with heading_fg.
    let found_bold_heading = (0..h.rows)
        .flat_map(|y| (0..h.cols).map(move |x| (x, y)))
        .any(|(x, y)| {
            h.buffer().cell((x, y)).is_some_and(|c| {
                c.fg == h.ws.palette.heading_fg_color() && c.modifier.contains(Modifier::BOLD)
            })
        });
    assert!(found_bold_heading);

    // Settings -> Agent: enter endpoint & secret key, confirm masked rendering + 0600 file + live test.
    h.ws.open_settings(SettingsTab::Agent);
    h.ws.select_settings_profile(1); // OpenAI compatible
    let secret = "sk-test-secret-do-not-leak-98765";
    h.ws.settings.base_url_draft = format!("http://127.0.0.1:{port}/v1");
    assert!(h.ws.save_settings_base_url());
    h.ws.settings.editing_field = Some(AgentField::ApiKey);
    h.ws.settings.api_key_draft = secret.into();
    assert!(h.ws.save_settings_api_key());
    h.ws.settings.editing_field = None;
    h.frame();
    let agent_txt = h.buffer_text();
    assert!(
        !agent_txt.contains(secret),
        "API key leaked into terminal frame:\n{agent_txt}"
    );
    assert!(agent_txt.contains('•'));
    let agent_svg = dump_workspace_frame(
        &mut h.ws,
        140,
        40,
        false,
        Some(std::path::Path::new("a.svg")),
    )
    .unwrap();
    assert!(!agent_svg.contains(secret), "API key leaked into SVG");

    let cfg_text = fs::read_to_string(&cfg_path).unwrap();
    assert!(!cfg_text.contains(secret));
    assert!(!cfg_text.contains("api_key"));
    let keys_path = dirs.data.join(API_KEYS_FILE_NAME);
    assert!(keys_path.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::symlink_metadata(&keys_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::symlink_metadata(&dirs.data)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }

    h.ws.test_settings_connection();
    server.join().unwrap();
    assert_eq!(
        h.ws.settings.feedback.as_deref(),
        Some("连接正常 · 2 个模型")
    );

    // Open config.toml in center tab, update theme, save -> hot reload palette immediately.
    h.ws.settings.open = false;
    h.ws.open_config_toml_tab().unwrap();
    let updated_cfg = fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("tokyonight_night", "gruvbox_light_medium");
    let session = h.ws.active_session_mut();
    let len_u16 = session.text().encode_utf16().count();
    session.doc.replace(0, len_u16, &updated_cfg).unwrap();
    session.dirty = true;
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.palette.slug, "gruvbox_light_medium");

    // Injected mock error maps cleanly to localized message.
    assert_eq!(
        key_store.read_key("openai").unwrap().as_deref(),
        Some(secret)
    );
    let err_tester = Arc::new(MockTester {
        next: Mutex::new(Err(ApiError::AuthRequired)),
    });
    h.ws.api_tester = err_tester;
    h.ws.test_settings_connection();
    assert_eq!(h.ws.settings.feedback.as_deref(), Some("请检查 API 密钥"));
}
