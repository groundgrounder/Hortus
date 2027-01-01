// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

mod common;

use common::{WorkspaceHarness, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_agent::PermissionMode;
use hortus_agent::api::{ApiCancellation, ApiConnectionConfig, ApiError};
use hortus_config::{
    API_PROVIDER_PRESETS, ApiSecretStore, Directories, InMemoryApiSecretStore, Store,
};
use hortus_tui::app::external_editor::resolve_external_editor;
use hortus_tui::doc::Mode;
use hortus_tui::doc::layout::RowKind;
use hortus_tui::graphics::diagram_ascii::render_mermaid_ascii;
use hortus_tui::graphics::math_ascii::latex_to_unicode;
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::render::SettingsClick;
use hortus_tui::tty::frame_writer::Osc66Payload;
use hortus_tui::tty::{
    CellMetrics, FrameCommit, FrameWriter, Proto, ProtoArg, TerminalCaps, TerminalGuard,
    detect_terminal_caps_with,
};
use hortus_tui::ui::grapheme_width;
use hortus_tui::workspace::{
    AgentField, ApiConnectionTester, LeftTab, LiveApiConnectionTester, OpenOptions, RightTab,
    SettingsProfileKind, SettingsTab, Workspace, WorkspaceEnv,
};
use ratatui_core::layout::Rect;
use ratatui_core::widgets::Widget;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

fn caps_for(vars: &[(&str, &str)]) -> TerminalCaps {
    let map: HashMap<_, _> = vars.iter().map(|(k, v)| (*k, (*v).to_owned())).collect();
    detect_terminal_caps_with(|k| map.get(k).cloned())
}

fn accept_sse_request(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "mock SSE request timed out");
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => panic!("accept mock SSE request: {err}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut req = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).expect("read mock SSE request");
        assert!(n > 0, "incomplete mock SSE request");
        req.extend_from_slice(&buf[..n]);
        if let Some(pos) = req.windows(4).position(|w| w == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&req[..pos]);
            assert!(headers.starts_with("POST /v1/chat/completions "));
            let content_len = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .expect("mock SSE request body length");
            if req.len() >= pos + 4 + content_len {
                return stream;
            }
        }
    }
}

fn write_sse_headers(stream: &mut TcpStream, body_len: usize) {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nContent-Length: {body_len}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
}

fn spawn_sse_server(responses: Vec<String>) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        for body in responses {
            let mut stream = accept_sse_request(&listener);
            write_sse_headers(&mut stream, body.len());
            stream.write_all(body.as_bytes()).unwrap();
        }
    });
    (format!("http://{addr}/v1"), handle)
}

fn sse(v: &Value) -> String {
    format!("data: {v}\n\n")
}

struct BlockingTester {
    cancelled: Arc<Mutex<bool>>,
}

impl ApiConnectionTester for BlockingTester {
    fn test_connection(
        &self,
        _connection: ApiConnectionConfig,
        _model: String,
        cancel: ApiCancellation,
    ) -> Result<usize, ApiError> {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if cancel.is_cancelled() {
                *self.cancelled.lock().unwrap() = true;
                return Err(ApiError::Cancelled);
            }
            thread::sleep(Duration::from_millis(5));
        }
        Ok(0)
    }
}

fn open_ws_with_dirs(
    path: &Path,
    dirs: Directories,
    secrets: Arc<dyn ApiSecretStore>,
    tester: Arc<dyn ApiConnectionTester>,
    proto: ProtoArg,
    lang: Lang,
) -> Workspace {
    let env = WorkspaceEnv::for_dirs(dirs, secrets, tester, true);
    Workspace::open(
        path,
        OpenOptions {
            mode: Some(Mode::Read),
            proto_arg: Some(proto),
            theme: None,
            lang,
        },
        env,
    )
    .unwrap()
}

#[test]
fn terminal_caps_decouple_osc66_for_ghostty_wezterm_and_kitty() {
    assert_eq!(
        caps_for(&[("TERM_PROGRAM", "ghostty")]),
        TerminalCaps {
            proto: Proto::Kitty,
            default_osc66: false,
            kitty_keyboard: true,
        }
    );
    assert_eq!(
        caps_for(&[("WEZTERM_EXECUTABLE", "/usr/bin/wezterm")]),
        TerminalCaps {
            proto: Proto::Kitty,
            default_osc66: false,
            kitty_keyboard: true,
        }
    );
    assert_eq!(
        caps_for(&[("KITTY_WINDOW_ID", "1")]),
        TerminalCaps {
            proto: Proto::Kitty,
            default_osc66: true,
            kitty_keyboard: true,
        }
    );
    assert_eq!(
        caps_for(&[("KITTY_WINDOW_ID", "1"), ("NO_COLOR", "1")]),
        TerminalCaps {
            proto: Proto::Ascii,
            default_osc66: false,
            kitty_keyboard: true,
        }
    );

    // H1 under Proto::Kitty with osc66 disabled stays single compact row.
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("h.md"), "# Title\n\nBody\n").unwrap();
    let dirs = test_dirs(&tmp);
    let mut ws = open_ws_with_dirs(
        &vault,
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        ProtoArg::Kitty,
        Lang::En,
    );
    ws.osc66_enabled = false;
    let mut h = WorkspaceHarness::new(ws, 80, 24);
    h.frame();
    assert!(
        !h.layout()
            .rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::ScaledHeadingContinuation)),
        "osc66 off must not allocate continuation row under H1"
    );

    // With osc66 enabled, ScaledHeading scales slots by 2x and FrameWriter repaints both rows.
    h.ws.osc66_enabled = true;
    h.frame();
    let scaled_row = h
        .layout()
        .rows
        .iter()
        .find(|r| matches!(r.kind, RowKind::ScaledHeading { .. }))
        .expect("scaled heading row");
    let first_visible = scaled_row
        .slots
        .iter()
        .find(|s| s.visible)
        .expect("visible glyph slot on scaled heading");
    assert_eq!(first_visible.width, 2);

    let area = Rect::new(0, 0, 40, 6);
    let mut guard = TerminalGuard::detached(Proto::Kitty, CellMetrics::DEFAULT);
    let mut writer = FrameWriter::new(area).unwrap();
    let mut out1 = Vec::new();
    writer
        .render(area, &mut guard.registry, |frame, _| {
            "H1".render(Rect::new(0, 0, 10, 1), frame.buffer_mut());
            ((), None)
        })
        .unwrap();
    writer
        .flush_frame(
            &mut guard,
            &mut out1,
            FrameCommit {
                proto: Proto::Kitty,
                images: Vec::new(),
                osc66: vec![Osc66Payload {
                    screen_row: 0,
                    screen_col: 0,
                    scale: 2,
                    text: "H1",
                    fg: h.ws.palette.heading_fg,
                    bg: h.ws.palette.doc_bg,
                    ansi: false,
                }],
                clipboard_osc52: None,
                in_tmux: false,
                cursor: None,
                cursor_shape: hortus_tui::tty::CursorShape::Bar,
            },
        )
        .unwrap();
    let mut out2 = Vec::new();
    writer
        .render(area, &mut guard.registry, |frame, _| {
            "plain".render(Rect::new(0, 0, 10, 1), frame.buffer_mut());
            ((), None)
        })
        .unwrap();
    writer
        .flush_frame(
            &mut guard,
            &mut out2,
            FrameCommit {
                proto: Proto::Kitty,
                images: Vec::new(),
                osc66: Vec::new(),
                clipboard_osc52: None,
                in_tmux: false,
                cursor: None,
                cursor_shape: hortus_tui::tty::CursorShape::Bar,
            },
        )
        .unwrap();
    let s2 = String::from_utf8_lossy(&out2);
    assert!(
        s2.contains("\x1b[1;1H\x1b[2K") && s2.contains("\x1b[2;1H\x1b[2K"),
        "leaving OSC 66 heading must erase both rows:\n{s2:?}"
    );

    // Teardown omits CURSOR_RESET_SHAPE when neither alt-screen nor cursor shape changed.
    let mut untouched = TerminalGuard::detached(Proto::Ascii, CellMetrics::DEFAULT);
    let mut td = Vec::new();
    untouched.write_teardown_into(&mut td);
    assert!(
        !String::from_utf8_lossy(&td).contains("\x1b[0 q"),
        "untouched teardown must omit CURSOR_RESET_SHAPE"
    );
}

#[test]
fn narrow_symbols_right_edge_retreat_math_ascii_and_diagram_frontmatter() {
    assert_eq!(grapheme_width("✓"), 1);
    assert_eq!(grapheme_width("✗"), 1);
    assert_eq!(grapheme_width("★"), 1);

    let math = latex_to_unicode(r"\mathbf{\theta} \quad \mathrm{Re}");
    assert!(math.contains("Re") && math.contains("  "), "math={math:?}");

    let ascii = render_mermaid_ascii("---\ntitle: demo\n---\nflowchart LR\n  A --> B\n").unwrap();
    let joined = ascii.join("\n");
    assert!(
        !joined.contains("title: demo") && joined.contains('A') && joined.contains('B'),
        "diagram_ascii failed to strip frontmatter:\n{joined}"
    );

    // Narrow viewport cursor aligns on narrow symbols with zero drift and retreats off wide edge.
    let tmp = tempfile::tempdir().unwrap();
    let note = tmp.path().join("sym.md");
    fs::write(&note, "✓a✗b★c\n你好世界\n").unwrap();
    let mut ws = open_ws_with_dirs(
        &note,
        test_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        ProtoArg::Ascii,
        Lang::En,
    );
    ws.active_session_mut().mode = Mode::Edit;
    let mut h = WorkspaceHarness::new(ws, 80, 20);
    h.frame();
    for (byte_col, ch) in [(0, "✓"), (3, "a"), (4, "✗"), (7, "b"), (8, "★"), (11, "c")] {
        h.ws.active_session_mut().cursor = hortus_tui::doc::SourcePos { line: 0, byte_col };
        h.frame();
        let (cx, cy) = h.last_overlay.cursor_screen.expect("cursor");
        assert_eq!(h.buffer().cell((cx, cy)).unwrap().symbol(), ch);
    }

    // Narrow width forcing double-width right-edge retreat.
    h.resize(24, 10);
    h.ws.active_session_mut().cursor = hortus_tui::doc::SourcePos {
        line: 1,
        byte_col: "你好世界".len(),
    };
    h.frame();
    if let Some((cx, cy)) = h.last_overlay.cursor_screen {
        assert_ne!(
            h.buffer().cell((cx, cy)).unwrap().diff_option,
            ratatui_core::buffer::CellDiffOption::Skip
        );
    }
}

#[test]
fn modifier_guards_changes_ctrl_r_redo_and_source_toggle() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "hello\n").unwrap();
    let mut ws = open_ws_with_dirs(
        &vault,
        test_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        ProtoArg::Ascii,
        Lang::En,
    );
    ws.active_session_mut().mode = Mode::Edit;
    let mut h = WorkspaceHarness::new(ws, 100, 24);
    h.frame();

    h.press(KeyCode::Char('a'), KeyModifiers::ALT);
    h.press(KeyCode::Char('a'), KeyModifiers::SUPER);
    h.press(KeyCode::Enter, KeyModifiers::ALT);
    h.press(KeyCode::Enter, KeyModifiers::CONTROL);
    h.frame();
    assert_eq!(h.ws.active_session().text().as_ref(), "hello\n");

    // SingleLineInput in QuickOpen also ignores modified keys.
    h.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    h.frame();
    h.press(KeyCode::Char('x'), KeyModifiers::ALT);
    h.press(KeyCode::Char('x'), KeyModifiers::SUPER);
    assert_eq!(h.ws.quick_open.query.as_str(), "");
    h.press(KeyCode::Esc, KeyModifiers::NONE);

    // Char('Z') + CONTROL redo (without SHIFT bit)
    h.press(KeyCode::Char('!'), KeyModifiers::NONE);
    h.press(KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().text().as_ref(), "hello\n");
    h.press(KeyCode::Char('Z'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().text().as_ref(), "!hello\n");

    // Char('7') + CONTROL toggles Source mode
    h.press(KeyCode::Char('7'), KeyModifiers::CONTROL);
    assert_eq!(h.ws.active_session().mode, Mode::Source);

    // Changes rail Ctrl+R must not trigger restore
    h.ws.select_right_tab(RightTab::Changes, 100);
    h.ws.pending_restore_confirm = Some((0, Vec::new()));
    h.press(KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert!(h.ws.pending_restore_confirm.is_none());
}

#[test]
fn confirm_expiry_and_ctrl_c_layering() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "dirty\n").unwrap();
    fs::write(vault.join("b.md"), "second\n").unwrap();
    let mut ws = open_ws_with_dirs(
        &vault,
        test_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        ProtoArg::Ascii,
        Lang::En,
    );
    ws.open_note_tab("b.md", None).unwrap();
    ws.open_note_tab("a.md", None).unwrap();
    ws.active_session_mut().dirty = true;
    let mut h = WorkspaceHarness::new(ws, 100, 24);
    h.frame();

    // Ctrl+Q confirm expires after unrelated key.
    assert!(!h.press_quit(KeyCode::Char('q'), KeyModifiers::CONTROL));
    assert!(h.ws.pending_quit_confirm.is_some());
    h.press(KeyCode::Down, KeyModifiers::NONE);
    assert!(h.ws.pending_quit_confirm.is_none());
    assert!(!h.press_quit(KeyCode::Char('q'), KeyModifiers::CONTROL));

    // Ctrl+W confirm expires after mouse click.
    h.press(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(h.ws.pending_close_tab.is_some());
    h.click(20, 5);
    assert!(h.ws.pending_close_tab.is_none());

    // Ctrl+C closes Settings instead of quitting.
    h.ws.open_settings(SettingsTab::Appearance);
    assert!(!h.press_quit(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(!h.ws.settings.open);

    // Ctrl+C cancels QuickOpen instead of quitting.
    h.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert!(!h.press_quit(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(!h.ws.quick_open.open);
}

fn open_local_api_agent(
    tmp: &tempfile::TempDir,
    base_url: &str,
) -> (WorkspaceHarness, Arc<InMemoryApiSecretStore>) {
    let dirs = test_dirs(tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir(&vault).unwrap();
    fs::write(vault.join("alpha.md"), "# Alpha\n").unwrap();
    Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        format!(
            r#"[agent]
default_profile = "local"

[[agent.api_profiles]]
id = "local"
name = "Local"
format = "openai"
base_url = "{base_url}"
model = "m"
"#
        ),
    )
    .unwrap();
    let secrets = Arc::new(InMemoryApiSecretStore::new());
    secrets.save_key("local", "test-original-key").unwrap();
    let ws = open_ws_with_dirs(
        &vault,
        dirs,
        secrets.clone(),
        Arc::new(LiveApiConnectionTester),
        ProtoArg::Ascii,
        Lang::En,
    );
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();
    h.press(KeyCode::Char('7'), KeyModifiers::NONE);
    assert_eq!(h.ws.right_tab, RightTab::Agent);
    assert_eq!(h.ws.agent.selected_profile_id, "local");
    h.frame();
    (h, secrets)
}

fn poll_agent_until(ws: &mut Workspace, message: &str, done: impl Fn(&Workspace) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(ws) {
        assert!(Instant::now() < deadline, "{message}");
        ws.poll_agent_events();
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn ctrl_c_cancels_a_streaming_agent_turn_without_quitting() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let (release, hold) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut stream = accept_sse_request(&listener);
        let first_chunk = sse(&json!({"choices":[{"delta":{"content":"Still streaming"}}]}));
        let end = "data: [DONE]\n\n";
        write_sse_headers(&mut stream, first_chunk.len() + end.len());
        stream.write_all(first_chunk.as_bytes()).unwrap();
        hold.recv_timeout(Duration::from_secs(15))
            .expect("keep the SSE response open through cancellation");
    });

    let tmp = tempfile::tempdir().unwrap();
    let (mut h, _secrets) = open_local_api_agent(&tmp, &base_url);
    h.type_str("start a turn");
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    poll_agent_until(
        &mut h.ws,
        "first SSE chunk must reach the Agent panel",
        |ws| {
            ws.agent
                .messages
                .last()
                .is_some_and(|m| m.text == "Still streaming")
        },
    );
    let turn =
        h.ws.agent
            .active_turn
            .expect("SSE turn must still be active");
    assert!(!h.press_quit(KeyCode::Char('c'), KeyModifiers::CONTROL));
    poll_agent_until(&mut h.ws, "Ctrl+C must clear the active turn", |ws| {
        ws.agent.active_turn.is_none()
    });
    let message = h.ws.agent.messages.last().expect("cancelled turn message");
    assert_eq!(message.turn_id, Some(turn.0));
    assert_eq!(
        message.error_note.as_deref(),
        Some(tr(Lang::En, Key::AgentTurnCancelled))
    );
    release.send(()).unwrap();
    server.join().unwrap();
}

#[test]
fn saving_agent_url_and_saving_or_deleting_api_key_close_the_active_backend() {
    let reply = |text: &str| {
        sse(&json!({"choices":[{"delta":{"content":text},"finish_reason":"stop"}]}))
            + "data: [DONE]\n\n"
    };
    let (old_url, old_server) = spawn_sse_server(vec![reply("Old endpoint")]);
    let (new_url, new_server) =
        spawn_sse_server(vec![reply("New endpoint"), reply("New key turn")]);
    let tmp = tempfile::tempdir().unwrap();
    let (mut h, secrets) = open_local_api_agent(&tmp, &old_url);
    common::wait_for_snapshot_ready(&mut h.ws);

    for (response, field, value, feedback) in [
        (
            "Old endpoint",
            AgentField::BaseUrl,
            new_url.as_str(),
            Key::SettingsSavedConfig,
        ),
        (
            "New endpoint",
            AgentField::ApiKey,
            "test-replacement-key",
            Key::SettingsSavedKey,
        ),
        (
            "New key turn",
            AgentField::ApiKey,
            "",
            Key::SettingsKeyCleared,
        ),
    ] {
        h.type_str("send a turn");
        h.press(KeyCode::Enter, KeyModifiers::NONE);
        assert!(h.ws.agent.active_turn.is_some());
        poll_agent_until(&mut h.ws, "mock SSE turn must finish", |ws| {
            ws.agent.active_turn.is_none()
        });
        assert_eq!(h.ws.agent.messages.last().unwrap().text, response);
        assert!(h.ws.agent.has_active_backend());
        h.ws.open_settings(SettingsTab::Agent);
        let local_idx =
            h.ws.settings
                .profiles
                .iter()
                .position(|p| p.id == "local")
                .expect("local API profile");
        h.ws.select_settings_profile(local_idx);
        h.ws.agent.models_refreshed = true;
        assert!(
            h.ws.agent.has_active_backend(),
            "backend must still be open before saving"
        );
        match field {
            AgentField::BaseUrl => h.ws.settings.base_url_draft.set(value),
            AgentField::ApiKey => h.ws.settings.api_key_draft.set(value),
        }
        h.ws.settings.editing_field = Some(field);
        h.press(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(
            h.ws.settings.feedback.as_deref(),
            Some(tr(Lang::En, feedback))
        );
        assert!(
            !h.ws.agent.has_active_backend(),
            "{field:?} save must close the backend"
        );
        assert!(
            !h.ws.agent.models_refreshed,
            "{field:?} save must invalidate models"
        );
        h.press(KeyCode::Esc, KeyModifiers::NONE);
        assert!(!h.ws.settings.open);
    }
    assert!(secrets.read_key("local").unwrap().is_none());
    old_server.join().unwrap();
    new_server.join().unwrap();
}

#[test]
fn agent_readonly_auto_deny_chunked_secret_redaction_and_bare_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    fs::create_dir_all(&dirs.cache).unwrap();
    fs::create_dir_all(&dirs.data).unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("alpha.md"), "# Alpha\n").unwrap();

    let secret = "sk-secret-12345";
    let step1_tool = [
        sse(&json!({"choices":[{"delta":{"reasoning_content":"sk-"}}]})),
        sse(&json!({"choices":[{"delta":{"reasoning_content":"secret-"}}]})),
        sse(&json!({"choices":[{"delta":{"reasoning_content":"12345 ok"}}]})),
        sse(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"write_note","arguments":"{\"path\":\"alpha.md\",\"content\":\"x\"}"}}]},"finish_reason":"tool_calls"}]})),
        "data: [DONE]\n\n".into(),
    ]
    .join("");
    let step2_chunked_text = [
        sse(&json!({"choices":[{"delta":{"content":"key sk-"}}]})),
        sse(&json!({"choices":[{"delta":{"content":"secret-"}}]})),
        sse(&json!({"choices":[{"delta":{"content":"12345 done"}}],"finish_reason":"stop"})),
        "data: [DONE]\n\n".into(),
    ]
    .join("");

    let (base_url, srv) = spawn_sse_server(vec![step1_tool, step2_chunked_text]);
    let _store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        format!(
            "[agent]\ndefault_profile = \"local\"\n\n[[agent.api_profiles]]\nid = \"local\"\nname = \"Local\"\nformat = \"openai\"\nbase_url = \"{base_url}\"\nmodel = \"m\"\n"
        ),
    )
    .unwrap();
    let secrets = Arc::new(InMemoryApiSecretStore::new());
    secrets.save_key("local", secret).unwrap();
    let cancelled = Arc::new(Mutex::new(false));
    let mut ws = open_ws_with_dirs(
        &vault,
        dirs.clone(),
        secrets,
        Arc::new(BlockingTester {
            cancelled: Arc::clone(&cancelled),
        }),
        ProtoArg::Ascii,
        Lang::En,
    );
    let sid = common::wait_for_snapshot_ready(&mut ws);
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();
    h.press(KeyCode::Char('7'), KeyModifiers::NONE);
    h.frame();

    // Send turn -> pending approval
    h.type_str("edit");
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && h.ws.agent.pending_approval.is_none() {
        h.ws.poll_agent_events();
        thread::sleep(Duration::from_millis(10));
    }
    assert!(h.ws.agent.pending_approval.is_some());

    // With a non-empty draft, 'a'/'y'/'n' write into draft without approving.
    h.press(KeyCode::Char('x'), KeyModifiers::NONE);
    for ch in ['a', 'y', 'n'] {
        h.press(KeyCode::Char(ch), KeyModifiers::NONE);
    }
    assert_eq!(h.ws.agent.draft.as_str(), "xayn");
    assert!(h.ws.agent.pending_approval.is_some());

    // Switching permission mode to ReadOnly auto-denies without deadlock.
    h.ws.set_agent_permission_mode(PermissionMode::ReadOnly);
    let deadline2 = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline2 && h.ws.agent.active_turn.is_some() {
        h.ws.poll_agent_events();
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        h.ws.agent.active_turn.is_none(),
        "ReadOnly switch must not deadlock"
    );

    let rendered = h.frame_text();
    assert!(!rendered.contains(secret) && rendered.contains("<redacted>"));

    // Switch profile and confirm transcript + UI remain fully redacted.
    h.ws.agent.selected_profile_id = "anthropic".into();
    let transcript =
        h.ws.history_store
            .as_ref()
            .unwrap()
            .load_transcript(&sid)
            .unwrap()
            .unwrap();
    assert!(!transcript.contains(secret) && transcript.contains("<redacted>"));

    // Updating API key/URL invalidates models_refreshed for active profile; closing settings cancels connection test.
    h.ws.agent.selected_profile_id = "local".into();
    h.ws.agent.models_refreshed = true;
    h.ws.open_settings(SettingsTab::Agent);
    let local_idx =
        h.ws.settings
            .profiles
            .iter()
            .position(|p| p.id == "local")
            .unwrap();
    h.ws.select_settings_profile(local_idx);
    h.ws.settings.api_key_draft.set("sk-new-secret-key-999");
    h.ws.settings.editing_field = Some(AgentField::ApiKey);
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert!(!h.ws.agent.models_refreshed);

    h.ws.test_settings_connection();
    assert!(h.ws.settings.is_testing_connection());
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert!(!h.ws.settings.open);
    assert!(!h.ws.settings.is_testing_connection());
    srv.join().unwrap();
}

#[test]
fn corrupt_config_preserves_profiles_and_settings_render_at_80x24() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    fs::create_dir_all(&dirs.config).unwrap();
    fs::create_dir_all(&dirs.cache).unwrap();
    fs::create_dir_all(&dirs.data).unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(
        vault.join("a.md"),
        "# A\n\nline1\nline2\nline3\nline4\nline5\n",
    )
    .unwrap();
    let cli = tmp.path().join("mock-agent");
    fs::write(&cli, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        format!(
            r#"[[agent.profiles]]
id = "mock-cli"
name = "Mock CLI"
command = {cli:?}
adapter = "acp"

[[agent.api_profiles]]
id = "custom1"
name = "Custom One"
format = "openai"
base_url = "https://example.com/v1"
model = "m1"
"#
        ),
    )
    .unwrap();
    let ws = open_ws_with_dirs(
        &vault,
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        ProtoArg::Ascii,
        Lang::En,
    );
    let mut h = WorkspaceHarness::new(ws, 80, 24);
    h.frame();
    h.ws.open_settings(SettingsTab::Agent);
    assert!(h.ws.settings.profiles.iter().any(|p| p.id == "custom1"));
    for preset in API_PROVIDER_PRESETS {
        let idx =
            h.ws.settings
                .profiles
                .iter()
                .position(|p| p.id == preset.id)
                .expect(preset.display_name);
        h.ws.select_settings_profile(idx);
        let rendered = h.frame_text();
        let (rect, _) = h
            .last_overlay
            .settings_controls
            .iter()
            .find(|(_, click)| matches!(click, SettingsClick::SelectProfile(i) if *i == idx))
            .expect("selected preset must be in the profile window");
        let label: String = (rect.x..rect.right())
            .map(|x| h.buffer().cell((x, rect.y)).unwrap().symbol())
            .collect();
        let expected = match preset.id {
            "anthropic" => tr(Lang::En, Key::SettingsProfileAnthropic),
            "openai" => tr(Lang::En, Key::SettingsProfileOpenAi),
            _ => preset.display_name,
        };
        assert_eq!(label, expected, "80x24 frame:\n{rendered}");
    }

    // Corrupt config.toml via live save preserves custom profile & reports StatusConfigInvalid.
    h.ws.open_config_toml_tab().unwrap();
    h.ws.active_session_mut().mode = Mode::Edit;
    h.ws.active_session_mut().insert_text("not = [valid toml\n");
    h.ws.save_active_tab().unwrap();
    assert!(h.ws.settings.profiles.iter().any(|p| p.id == "custom1"));
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusConfigInvalid))
    );
    // Saving themes/custom.toml while config.toml is corrupt still previews custom theme.
    h.ws.open_custom_theme_tab().unwrap();
    h.ws.active_session_mut().mode = Mode::Edit;
    let theme_path = dirs.config.join("themes/custom.toml");
    fs::create_dir_all(theme_path.parent().unwrap()).unwrap();
    let updated_theme =
        h.ws.active_session()
            .text()
            .replace(
                "# \"ui.background\" = { bg = \"bg\" }",
                "\"ui.background\" = { bg = \"bg\" }",
            )
            .replace("# [palette]", "[palette]")
            .replace("# bg = \"#1e1e2e\"", "bg = \"#123456\"")
            .replace("# bg = \"#1E1E2E\"", "bg = \"#123456\"");
    assert!(
        updated_theme.contains("#123456"),
        "expected default mocha bg in custom.toml:\n{updated_theme}"
    );
    let len_u16 = h.ws.active_session().text().encode_utf16().count();
    h.ws.active_session_mut()
        .doc
        .replace(0, len_u16, &updated_theme)
        .unwrap();
    h.ws.active_session_mut().dirty = true;
    h.ws.save_active_tab().unwrap();
    assert_eq!(
        h.ws.palette.doc_bg,
        hortus_tui::theme::Rgb::new(0x12, 0x34, 0x56),
        "slug={} toast={:?} theme={updated_theme:?} saved={:?}",
        h.ws.palette.slug,
        h.ws.toast,
        fs::read_to_string(&theme_path)
    );
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::SettingsConfigSaveFailed))
    );
    h.ws.open_settings(SettingsTab::Agent);
    let api_idx =
        h.ws.settings
            .profiles
            .iter()
            .position(|p| matches!(p.kind, SettingsProfileKind::Api { .. }))
            .expect("api profile");
    h.ws.select_settings_profile(api_idx);

    // 80x24 English Settings: "Test connection" and "Edit theme file" zero truncation.
    let agent_view = h.frame_text();
    assert!(
        agent_view.contains("Test connection"),
        "truncated Test connection:\n{agent_view}"
    );
    h.ws.switch_settings_tab(SettingsTab::Appearance);
    let appearance_view = h.frame_text();
    assert!(
        appearance_view.contains("Edit theme file"),
        "truncated Edit theme file:\n{appearance_view}"
    );

    // ansi dark/light toggle shows hint while staying ansi.
    h.ws.apply_theme_slug("ansi");
    h.ws.toggle_theme_dark_light(false);
    assert_eq!(h.ws.tui_config.theme.as_deref(), Some("ansi"));
    assert_eq!(
        h.ws.settings.feedback.as_deref(),
        Some(tr(Lang::En, Key::SettingsAnsiColorModeHint))
    );

    // Down moves from Profile directly to MCP server for CLI profiles.
    h.ws.switch_settings_tab(SettingsTab::Agent);
    let cli_idx =
        h.ws.settings
            .profiles
            .iter()
            .position(|p| p.id == "mock-cli" && matches!(p.kind, SettingsProfileKind::Cli { .. }))
            .expect("cli profile");
    h.ws.select_settings_profile(cli_idx);
    let cli_view = h.frame_text();
    assert!(cli_view.contains("Mock CLI") && cli_view.contains("MCP server"));
    assert_eq!(h.ws.settings.selected_row, 0, "Profile");
    h.press(KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(h.ws.settings.selected_row, 3, "MCP server");

    // Narrow < 52 col viewport clamps modal cleanly.
    h.resize(44, 16);
    let _ = h.frame_text();
    h.press(KeyCode::Esc, KeyModifiers::NONE);
}

#[test]
fn mouse_wheel_moves_each_rail_independently_and_quick_open_click_opens_note() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    fs::create_dir(&vault).unwrap();
    let body: String = (0..40).map(|i| format!("## Section {i:02}\n\n")).collect();
    fs::write(vault.join("outline.md"), body).unwrap();
    for i in 0..40 {
        fs::write(vault.join(format!("wheel-note-{i:02}.md")), "note\n").unwrap();
    }
    let mut ws = open_ws_with_dirs(
        &vault,
        test_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        ProtoArg::Ascii,
        Lang::En,
    );
    ws.open_note_tab("outline.md", None).unwrap();
    ws.select_left_tab(LeftTab::Files, 120);
    ws.select_right_tab(RightTab::Outline, 120);
    assert!(ws.filtered_files().len() > 24);
    assert!(ws.outline_items().len() > 24);
    let mut h = WorkspaceHarness::new(ws, 120, 24);
    h.frame();
    let left = h.last_overlay.left_rail_rect.expect("visible Files rail");
    let right = h
        .last_overlay
        .right_rail_rect
        .expect("visible Outline rail");
    h.scroll(
        h.last_overlay.content_origin_x,
        h.last_overlay.content_origin_y,
        false,
    );
    let center_row = h.ws.active_session().scroll_row;
    assert!(center_row > 0, "the document itself must be scrollable");

    // Start past the first page so wheel events also move the visible windows.
    let left_selected = h.last_overlay.left_rows.last().expect("Files rows").1 + 1;
    let right_selected = h.last_overlay.right_rows.last().expect("Outline rows").1 + 1;
    h.ws.left_selected = left_selected;
    h.ws.right_selected = right_selected;
    h.frame();
    let left_first = h.last_overlay.left_rows[0].1;
    let right_first = h.last_overlay.right_rows[0].1;
    assert!(left_first > 0 && right_first > 0);
    for (up, offset) in [(false, 1), (true, 0)] {
        h.scroll(left.x, left.y + 2, up);
        h.frame();
        assert_eq!(h.ws.left_selected, left_selected + offset);
        assert_eq!(h.last_overlay.left_rows[0].1, left_first + offset);
        assert_eq!(h.ws.active_session().scroll_row, center_row);
        assert_eq!(h.ws.right_selected, right_selected);
        assert_eq!(h.last_overlay.right_rows[0].1, right_first);
    }
    for (up, offset) in [(false, 1), (true, 0)] {
        h.scroll(right.x, right.y + 2, up);
        h.frame();
        assert_eq!(h.ws.right_selected, right_selected + offset);
        assert_eq!(h.last_overlay.right_rows[0].1, right_first + offset);
        assert_eq!(h.ws.active_session().scroll_row, center_row);
        assert_eq!(h.ws.left_selected, left_selected);
        assert_eq!(h.last_overlay.left_rows[0].1, left_first);
    }

    h.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert!(h.ws.quick_open.open);
    h.type_str("wheel-note");
    h.frame();
    assert!(h.last_overlay.quick_open_rows.len() >= 2);
    let (second_row, index) = h.last_overlay.quick_open_rows[1];
    assert_eq!(index, 1);
    assert_eq!(h.ws.quick_open.selected, 0);
    h.scroll(second_row.x, second_row.y, false);
    assert_eq!(h.ws.quick_open.selected, 1);
    h.scroll(second_row.x, second_row.y, true);
    assert_eq!(h.ws.quick_open.selected, 0);
    h.frame();
    h.click_rect(second_row);
    assert!(!h.ws.quick_open.open);
    let target = vault.join("wheel-note-01.md").canonicalize().unwrap();
    assert_eq!(
        h.ws.active_session().open_path.as_deref(),
        Some(target.as_path())
    );
}

#[test]
fn external_editor_quotes_reloads_other_unmodified_tabs_and_error_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let file = Path::new("/tmp/my note.md");
    let quoted_dir = tmp.path().join("My Editor").join("bin");
    fs::create_dir_all(&quoted_dir).unwrap();
    let quoted_bin = quoted_dir.join("ed");
    fs::write(&quoted_bin, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&quoted_bin).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&quoted_bin, perms).unwrap();
    }
    let quoted_spec = format!("\"{}\" --wait", quoted_bin.display());
    let cmd = resolve_external_editor(Some(&quoted_spec), None, None, file, 3, 1)
        .expect("parsed quoted editor");
    assert_eq!(cmd.program, quoted_bin.to_str().unwrap());
    assert_eq!(cmd.args[0], "--wait");
    assert!(cmd.args[1].ends_with("my note.md"));

    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let a = vault.join("a.md");
    let b = vault.join("b.md");
    fs::write(&a, "a1\n").unwrap();
    fs::write(&b, "b1\n").unwrap();
    let mut ws = open_ws_with_dirs(
        &vault,
        test_dirs(&tmp),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        ProtoArg::Ascii,
        Lang::En,
    );
    ws.open_note_tab("b.md", None).unwrap();
    ws.open_note_tab("a.md", None).unwrap();
    fs::write(&a, "a2\n").unwrap();
    fs::write(&b, "b2\n").unwrap();
    ws.reload_after_external_editor(true);
    assert_eq!(ws.active_session().text().as_ref(), "a2\n");
    ws.open_note_tab("b.md", None).unwrap();
    assert_eq!(ws.active_session().text().as_ref(), "b2\n");

    // Removing file triggers StatusExternalReloadFailed (not StatusReloadFailed).
    fs::remove_file(&b).unwrap();
    ws.reload_after_external_editor(true);
    assert_eq!(
        ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusExternalReloadFailed))
    );
}
