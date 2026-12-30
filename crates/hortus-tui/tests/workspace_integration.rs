use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use hortus_agent::api::{ApiCancellation, ApiConnectionConfig, ApiError};
use hortus_config::{
    API_KEYS_FILE_NAME, ApiSecretStore, Directories, FileApiSecretStore, InMemoryApiSecretStore,
    Store,
};
use hortus_history::review::ChangeKind;
use hortus_tui::app::{build_workspace_layout, handle_workspace_key, handle_workspace_mouse};
use hortus_tui::dump::dump_workspace_frame;
use hortus_tui::i18n::Lang;
use hortus_tui::layout::VisualLayout;
use hortus_tui::protocol::{Proto, ProtoArg};
use hortus_tui::raster::Rasterizer;
use hortus_tui::render::{
    RenderOverlay, UploadedImages, render_workspace_frame, workspace_geometry,
};
use hortus_tui::session::{Mode, SourcePos};
use hortus_tui::theme::CATPPUCCIN_MOCHA;
use hortus_tui::workspace::{
    AgentField, ApiConnectionTester, LeftTab, LiveApiConnectionTester, OpenOptions, QuickOpenEntry,
    RightTab, SettingsTab, TabKind, Workspace, WorkspaceEnv,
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
        CATPPUCCIN_MOCHA.mantle_bg_color()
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
    assert_eq!(
        sh.buffer().cell((40, 31)).unwrap().bg,
        CATPPUCCIN_MOCHA.mantle_bg_color()
    );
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

fn env_for(dirs: Directories, create_history_snapshot: bool) -> WorkspaceEnv {
    WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(MockTester {
            next: Mutex::new(Ok(1)),
        }),
        create_history_snapshot,
    )
}

fn assert_read_jump_visible(h: &WsHarness, expected_line: usize) {
    let layout = h.last_layout.as_ref().expect("frame layout");
    let geom = workspace_geometry(Rect::new(0, 0, h.cols, h.rows), &h.ws);
    let session = h.ws.active_session();
    assert_eq!(session.mode, Mode::Read);
    assert_eq!(session.cursor.line, expected_line);
    let vrow = layout.source_to_visual(session.cursor).vrow;
    let scroll = session.scroll_row;
    let viewport = geom.viewport_rows as usize;
    assert!(
        scroll <= vrow && vrow < scroll + viewport,
        "target line {expected_line} maps to visual row {vrow}, outside viewport {scroll}..{}",
        scroll + viewport
    );
}

#[test]
fn read_mode_jumps_align_target_visual_row_and_dump_path() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();

    let mut long_lines: Vec<String> = (0..160)
        .map(|i| format!("Line {i:03} filler text for scrolling"))
        .collect();
    long_lines[0] = "---".into();
    long_lines[1] = "tags: [long]".into();
    long_lines[2] = "updated: 2026-12-30".into();
    long_lines[3] = "---".into();
    long_lines[4] = "# Long Document".into();
    long_lines[10] = "```mermaid".into();
    long_lines[11] = "flowchart LR".into();
    long_lines[12] = "  A[Start] --> B[End]".into();
    long_lines[13] = "```".into();
    long_lines[20] = "$$".into();
    long_lines[21] = "x^2 + y^2 = z^2".into();
    long_lines[22] = "$$".into();
    long_lines[50] = "## Target".into();
    long_lines[80] = "Unique search token find_me_token here".into();
    fs::write(vault.join("long.md"), long_lines.join("\n")).unwrap();

    let mut backlink_lines: Vec<String> =
        (0..80).map(|i| format!("Backlink filler {i:03}")).collect();
    backlink_lines[0] = "---".into();
    backlink_lines[1] = "tags: [links]".into();
    backlink_lines[2] = "updated: 2026-12-30".into();
    backlink_lines[3] = "---".into();
    backlink_lines[4] = "# Backlink Note".into();
    backlink_lines[50] = "See [[long]] for the architecture details".into();
    fs::write(vault.join("backlink.md"), backlink_lines.join("\n")).unwrap();

    let mut linker_lines: Vec<String> = (0..20).map(|i| format!("Linker filler {i:03}")).collect();
    linker_lines[0] = "---".into();
    linker_lines[1] = "tags: [links]".into();
    linker_lines[2] = "updated: 2026-12-30".into();
    linker_lines[3] = "---".into();
    linker_lines[4] = "# Linker".into();
    linker_lines[10] = "Open [[long#Target]] directly".into();
    fs::write(vault.join("linker.md"), linker_lines.join("\n")).unwrap();

    let dirs = make_dirs(&tmp);
    let env = env_for(dirs, false);
    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env,
    )
    .unwrap();
    let mut h = WsHarness::new(ws, 140, 40);
    h.frame();

    // 1. Direct open_note_tab(..., Some(line)) in Read mode.
    h.ws.open_note_tab("long.md", Some(50)).unwrap();
    h.frame();
    assert_read_jump_visible(&h, 50);

    // 2. Full-text search jump.
    h.press(KeyCode::Char('2'), KeyModifiers::empty());
    h.type_str("find_me_token");
    h.frame();
    assert_eq!(h.ws.search_hits.len(), 1);
    let search_line = h.ws.search_hits[0].line;
    assert_eq!(search_line, 80);
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_tab_ref().display_name, "long.md");
    assert_read_jump_visible(&h, search_line);

    // 3a. Outline jump via Enter.
    h.ws.select_right_tab(RightTab::Outline, 140);
    h.frame();
    let target_idx =
        h.ws.outline_items()
            .iter()
            .position(|item| item.title == "Target" && item.line == 50)
            .expect("target heading in outline");
    h.ws.right_selected = target_idx;
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_read_jump_visible(&h, 50);

    // 3b. Outline jump via mouse click on the right-rail row.
    h.ws.active_session_mut().scroll_row = 0;
    h.ws.select_right_tab(RightTab::Outline, 140);
    h.frame();
    let row_rect = h
        .last_overlay
        .right_rows
        .iter()
        .find(|(_, idx)| *idx == target_idx)
        .map(|(rect, _)| *rect)
        .expect("outline row rect");
    h.click(row_rect.x, row_rect.y);
    h.frame();
    assert_read_jump_visible(&h, 50);

    // 4. Backlink jump into a source file that also has frontmatter offset.
    h.ws.active_session_mut().scroll_row = 0;
    h.ws.select_right_tab(RightTab::Backlinks, 140);
    h.frame();
    let backlink_idx =
        h.ws.backlinks()
            .iter()
            .position(|item| item.source == "backlink.md")
            .expect("backlink row");
    h.ws.right_selected = backlink_idx;
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_tab_ref().display_name, "backlink.md");
    assert_read_jump_visible(&h, 50);

    // 5. [[wikilink#heading]] jump into the long document.
    h.ws.open_note_tab("linker.md", None).unwrap();
    let linker_line =
        h.ws.active_session()
            .text()
            .split('\n')
            .nth(10)
            .unwrap()
            .to_owned();
    let link_col = linker_line.find("[[long").unwrap() + 2;
    h.ws.active_session_mut().cursor = SourcePos {
        line: 10,
        byte_col: link_col,
    };
    h.frame();
    h.press(KeyCode::Enter, KeyModifiers::empty());
    h.frame();
    assert_eq!(h.ws.active_tab_ref().display_name, "long.md");
    assert_read_jump_visible(&h, 50);

    // 6. Headless dump path consumes the pending jump marker as well.
    h.ws.open_note_tab("long.md", Some(50)).unwrap();
    h.ws.active_session_mut().scroll_row = 0;
    let dumped = dump_workspace_frame(
        &mut h.ws,
        140,
        40,
        false,
        Some(std::path::Path::new("long.txt")),
    )
    .unwrap();
    let scroll: usize = dumped
        .lines()
        .next()
        .unwrap()
        .split("scroll=")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert_ne!(scroll, 50, "dump used raw source line as visual scroll row");
    assert!(!h.ws.active_session().pending_scroll_to_cursor);
    h.frame();
    assert_read_jump_visible(&h, 50);
}

#[test]
fn settings_custom_theme_shows_real_path_and_save_activates_custom_palette() {
    // Before the file exists, settings must display the real config-dir path.
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_sample_vault(&vault);
    let synthetic_config = std::path::PathBuf::from("/hortus-no-config");
    assert!(!synthetic_config.exists());
    let dirs = Directories {
        config: synthetic_config.clone(),
        cache: tmp.path().join("cache"),
        data: tmp.path().join("data"),
    };
    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env_for(dirs, false),
    )
    .unwrap();
    let mut h = WsHarness::new(ws, 140, 40);
    h.frame();
    h.press(KeyCode::Char(','), KeyModifiers::CONTROL);
    h.frame();
    assert!(h.ws.settings.open);
    let text = h.buffer_text();
    assert!(
        text.contains("/hortus-no-config/themes/custom.toml"),
        "{text}"
    );

    // From Settings -> Appearance, open/create themes/custom.toml, edit inherits, and save.
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_sample_vault(&vault);
    let dirs = make_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let cfg_path = dirs.config.join("config.toml");
    fs::write(&cfg_path, "# Keep user comment\nfont_size = 15.0\n").unwrap();
    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env_for(dirs.clone(), false),
    )
    .unwrap();
    let mut h = WsHarness::new(ws, 140, 40);
    h.frame();
    h.press(KeyCode::Char(','), KeyModifiers::CONTROL);
    h.frame();
    let trigger = h
        .last_overlay
        .settings_custom_theme_trigger
        .expect("custom theme action");
    h.click(trigger.x + trigger.width / 2, trigger.y);
    h.frame();
    assert_eq!(h.ws.active_tab_ref().display_name, "themes/custom.toml");
    let theme_path = dirs.config.join("themes/custom.toml");
    assert!(theme_path.is_file());
    let original = fs::read_to_string(&theme_path).unwrap();
    assert!(original.contains("inherits = \"catppuccin_mocha\""));
    let updated = original.replace("catppuccin_mocha", "gruvbox_light_medium");
    let session = h.ws.active_session_mut();
    let len_u16 = session.text().encode_utf16().count();
    session.doc.replace(0, len_u16, &updated).unwrap();
    session.dirty = true;
    h.frame();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.palette.slug, "custom.toml");
    assert!(!h.ws.palette.dark);
    let config = fs::read_to_string(&cfg_path).unwrap();
    assert!(config.contains("# Keep user comment"), "{config}");
    assert!(config.contains("theme = \"custom\""), "{config}");
    let tui = hortus_config::read_tui_config_from_config(&dirs.config).unwrap();
    assert_eq!(tui.theme.as_deref(), Some("custom"));
}

#[test]
fn settings_agent_base_url_update_preserves_existing_api_profile_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_sample_vault(&vault);
    let dirs = make_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let cfg_path = dirs.config.join("config.toml");
    fs::write(
        &cfg_path,
        r#"# Top comment
font_size = 15.0

[agent]
# Provider entry
[[agent.api_profiles]]
id = "openai"
name = "My OpenAI" # Keep name
format = "openai"
base_url = "https://api.openai.com/v1" # endpoint comment
model = "gpt-5.2"
proxy = { mode = "force_proxy", url = "socks5h://127.0.0.1:1080", extension = "keep-proxy" }
reasoning_effort = "low"
temperature = 0.2
max_tokens = 4096
max_steps = 8
custom_flag = "keep-unknown" # unknown comment
"#,
    )
    .unwrap();
    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env_for(dirs.clone(), false),
    )
    .unwrap();
    let mut h = WsHarness::new(ws, 140, 40);
    h.ws.open_settings(SettingsTab::Agent);
    h.ws.select_settings_profile(1);
    h.ws.settings.base_url_draft = "https://proxy.example.com/v1".into();
    assert!(h.ws.save_settings_base_url());
    let contents = fs::read_to_string(&cfg_path).unwrap();
    for preserved in [
        "# Top comment",
        "# Provider entry",
        "name = \"My OpenAI\"",
        "# Keep name",
        "# endpoint comment",
        "proxy = { mode = \"force_proxy\", url = \"socks5h://127.0.0.1:1080\", extension = \"keep-proxy\" }",
        "reasoning_effort = \"low\"",
        "temperature = 0.2",
        "max_tokens = 4096",
        "max_steps = 8",
        "custom_flag = \"keep-unknown\"",
        "# unknown comment",
    ] {
        assert!(
            contents.contains(preserved),
            "missing {preserved}: {contents}"
        );
    }
    assert!(contents.contains("base_url = \"https://proxy.example.com/v1\""));
    assert!(!contents.contains("https://api.openai.com/v1"));
    let store = Store {
        directories: dirs.clone(),
    };
    let profiles = store.api_agent_profiles().unwrap();
    let openai = profiles.iter().find(|p| p.id == "openai").unwrap();
    assert_eq!(openai.name, "My OpenAI");
    assert_eq!(openai.model, "gpt-5.2");
    assert_eq!(openai.base_url, "https://proxy.example.com/v1");
    assert_eq!(openai.reasoning_effort.as_deref(), Some("low"));
    assert_eq!(openai.temperature, Some(0.2));
    assert_eq!(openai.max_tokens, Some(4096));
    assert_eq!(openai.max_steps, Some(8));
    let proxy = openai.proxy.as_ref().expect("proxy preserved");
    assert_eq!(proxy.mode, "force_proxy");
    assert_eq!(proxy.url.as_deref(), Some("socks5h://127.0.0.1:1080"));
}

#[test]
fn settings_agent_creating_builtin_profiles_uses_canonical_names_and_validates_url() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_sample_vault(&vault);
    let dirs = make_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    let cfg_path = dirs.config.join("config.toml");
    fs::write(&cfg_path, "# Keep user comment\nfont_size = 15.0\n").unwrap();
    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env_for(dirs.clone(), false),
    )
    .unwrap();
    let mut h = WsHarness::new(ws, 140, 40);
    h.ws.open_settings(SettingsTab::Agent);

    h.ws.select_settings_profile(0);
    h.ws.settings.base_url_draft = "https://anthropic.example/v1".into();
    assert!(h.ws.save_settings_base_url());
    h.ws.select_settings_profile(1);
    h.ws.settings.base_url_draft = "https://openai.example/v1".into();
    assert!(h.ws.save_settings_base_url());

    let store = Store {
        directories: dirs.clone(),
    };
    let profiles = store.api_agent_profiles().unwrap();
    let anthropic = profiles.iter().find(|p| p.id == "anthropic").unwrap();
    assert_eq!(anthropic.name, "Anthropic");
    assert_eq!(anthropic.format, "anthropic");
    assert_eq!(anthropic.base_url, "https://anthropic.example/v1");
    assert_eq!(anthropic.model, "claude-sonnet-4-6");
    let openai = profiles.iter().find(|p| p.id == "openai").unwrap();
    assert_eq!(openai.name, "OpenAI");
    assert_eq!(openai.format, "openai");
    assert_eq!(openai.base_url, "https://openai.example/v1");
    assert_eq!(openai.model, "gpt-5.2");

    let contents = fs::read_to_string(&cfg_path).unwrap();
    assert!(contents.contains("# Keep user comment"), "{contents}");
    assert!(contents.contains("name = \"Anthropic\""), "{contents}");
    assert!(contents.contains("name = \"OpenAI\""), "{contents}");
    assert!(!contents.contains("Anthropic API"), "{contents}");
    assert!(!contents.contains("OpenAI 兼容"), "{contents}");

    // Invalid URLs are rejected through normalized validation without rewriting config.
    h.ws.select_settings_profile(0);
    h.ws.settings.base_url_draft = "https://".into();
    assert!(!h.ws.save_settings_base_url());
    assert_eq!(h.ws.settings.feedback.as_deref(), Some("接口地址无效"));
    assert_eq!(fs::read_to_string(&cfg_path).unwrap(), contents);
}

#[test]
fn restore_rename_remaps_open_tab_and_refreshes_folder_indexes() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_sample_vault(&vault);
    let dirs = make_dirs(&tmp);
    let original_beta = fs::read_to_string(vault.join("beta.md")).unwrap();
    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env_for(dirs.clone(), true),
    )
    .unwrap();
    let mut ws = ws;
    fs::rename(vault.join("beta.md"), vault.join("renamed.md")).unwrap();
    ws.refresh_changes();
    let idx = ws
        .changes
        .iter()
        .position(|item| {
            item.entry.change == ChangeKind::Renamed
                && item.entry.new_path.as_deref() == Some("renamed.md")
                && item.entry.old_path.as_deref() == Some("beta.md")
        })
        .expect("renamed change entry");
    ws.open_note_tab("renamed.md", None).unwrap();
    assert_eq!(ws.active_tab_ref().display_name, "renamed.md");
    assert_eq!(ws.active_session().text(), original_beta);
    assert!(ws.restore_change(idx));

    assert!(vault.join("beta.md").is_file());
    assert!(!vault.join("renamed.md").exists());
    assert_eq!(ws.folder_files().len(), 2);
    assert!(ws.folder_files().contains(&"beta.md".to_string()));
    assert!(ws.folder_files().contains(&"alpha.md".to_string()));
    let TabKind::VaultNote { rel_path } = &ws.active_tab_ref().kind else {
        panic!("active tab must be a vault note");
    };
    assert_eq!(rel_path, "beta.md");
    assert_eq!(ws.active_tab_ref().display_name, "beta.md");
    let root = ws.folder_root().unwrap().to_path_buf();
    assert_eq!(
        ws.active_session().open_path.as_deref(),
        Some(root.join("beta.md").as_path())
    );
    assert_eq!(ws.active_session().text(), original_beta);
    assert!(!ws.active_session().dirty);
    let hits = ws.search_index.search("unikernel_token", 8);
    assert!(hits.iter().any(|hit| hit.path == "beta.md"));
    assert!(!hits.iter().any(|hit| hit.path == "renamed.md"));
    let quick_open: Vec<String> = ws
        .quick_open
        .entries
        .iter()
        .filter_map(|entry| match entry {
            QuickOpenEntry::Note { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    assert!(quick_open.contains(&"beta.md".to_string()));
    assert!(!quick_open.contains(&"renamed.md".to_string()));
}

#[test]
fn restore_delete_reloads_open_tab_and_folder_listing() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_sample_vault(&vault);
    let dirs = make_dirs(&tmp);
    let original_beta = fs::read_to_string(vault.join("beta.md")).unwrap();
    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env_for(dirs.clone(), true),
    )
    .unwrap();
    let mut ws = ws;
    ws.open_note_tab("beta.md", None).unwrap();
    fs::remove_file(vault.join("beta.md")).unwrap();
    ws.refresh_changes();
    let idx = ws
        .changes
        .iter()
        .position(|item| item.entry.change == ChangeKind::Deleted && item.entry.id == "beta.md")
        .expect("deleted change entry");
    assert!(ws.restore_change(idx));
    assert!(vault.join("beta.md").is_file());
    assert_eq!(
        fs::read_to_string(vault.join("beta.md")).unwrap(),
        original_beta
    );
    assert_eq!(ws.folder_files().len(), 2);
    assert!(ws.folder_files().contains(&"beta.md".to_string()));
    assert_eq!(ws.active_tab_ref().display_name, "beta.md");
    assert_eq!(ws.active_session().text(), original_beta);
    assert!(!ws.active_session().dirty);
    assert!(!ws.search_index.search("unikernel_token", 8).is_empty());
}

#[test]
fn restore_added_closes_unique_tab_and_selects_remaining_or_empty_placeholder() {
    // Non-empty folder with one existing note: Added restore replaces the sole added tab with keep.md.
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let keep_text = "# Keep\n\nkeep_only_token\n";
    fs::write(vault.join("keep.md"), keep_text).unwrap();
    let dirs = make_dirs(&tmp);
    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env_for(dirs.clone(), true),
    )
    .unwrap();
    let mut ws = ws;
    let extra_text = "# Extra\n\nextra_only_token\n";
    fs::write(vault.join("extra.md"), extra_text).unwrap();
    ws.refresh_changes();
    let idx = ws
        .changes
        .iter()
        .position(|item| item.entry.change == ChangeKind::Added && item.entry.id == "extra.md")
        .expect("added change entry");
    ws.open_note_tab("extra.md", None).unwrap();
    assert_eq!(ws.tabs.len(), 2);
    ws.switch_tab(0);
    assert!(ws.close_active_tab());
    assert_eq!(ws.tabs.len(), 1);
    let TabKind::VaultNote { rel_path } = &ws.active_tab_ref().kind else {
        panic!("active tab must be a vault note");
    };
    assert_eq!(rel_path, "extra.md");
    assert!(ws.restore_change(idx));
    assert!(!vault.join("extra.md").exists());
    assert_eq!(ws.tabs.len(), 1);
    let TabKind::VaultNote { rel_path } = &ws.active_tab_ref().kind else {
        panic!("active tab must be a vault note");
    };
    assert_eq!(rel_path, "keep.md");
    assert_eq!(ws.active_tab_ref().display_name, "keep.md");
    assert_eq!(ws.active_session().text(), keep_text);
    assert!(!ws.active_session().dirty);
    assert!(ws.folder_files().iter().any(|f| f == "keep.md"));
    assert!(!ws.folder_files().iter().any(|f| f == "extra.md"));
    assert!(ws.search_index.search("extra_only_token", 4).is_empty());
    assert!(!ws.search_index.search("keep_only_token", 4).is_empty());

    // Empty folder after Added restore resets to the empty-folder placeholder session.
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let dirs = make_dirs(&tmp);
    let ws = Workspace::open(
        &vault,
        OpenOptions {
            mode: Some(Mode::Edit),
            proto_arg: Some(ProtoArg::Ascii),
            theme: None,
            lang: Lang::Zh,
        },
        env_for(dirs.clone(), true),
    )
    .unwrap();
    let mut ws = ws;
    assert_eq!(ws.tabs.len(), 1);
    assert!(ws.active_session().open_path.is_none());
    fs::write(vault.join("only.md"), "# Only\n\nonly_token\n").unwrap();
    ws.refresh_changes();
    let idx = ws
        .changes
        .iter()
        .position(|item| item.entry.change == ChangeKind::Added && item.entry.id == "only.md")
        .expect("added change entry in empty vault");
    ws.open_note_tab("only.md", None).unwrap();
    assert_eq!(ws.tabs.len(), 2);
    ws.switch_tab(0);
    assert!(ws.close_active_tab());
    assert_eq!(ws.tabs.len(), 1);
    let TabKind::VaultNote { rel_path } = &ws.active_tab_ref().kind else {
        panic!("active tab must be a vault note");
    };
    assert_eq!(rel_path, "only.md");
    assert!(ws.restore_change(idx));
    assert!(!vault.join("only.md").exists());
    assert_eq!(ws.tabs.len(), 1);
    let TabKind::VaultNote { rel_path } = &ws.active_tab_ref().kind else {
        panic!("active tab must be a vault note");
    };
    assert!(rel_path.is_empty());
    assert!(ws.active_tab_ref().display_name.is_empty());
    assert!(ws.active_session().open_path.is_none());
    assert!(!ws.active_session().dirty);
    assert!(ws.folder_files().is_empty());
    assert!(ws.search_index.search("only_token", 4).is_empty());
}
