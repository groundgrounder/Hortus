use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use hortus_agent::api::{ApiCancellation, ApiConnectionConfig, ApiError};
use hortus_agent::{
    Adapter, AgentRuntime, ExitOutcome, PermissionMode, RuntimeResult, SessionConfig, Timeouts,
    Transport, TransportEvent,
};
use hortus_config::{
    API_MODELS_FILE_NAME, ApiModelsStore, ApiSecretStore, Directories, FileApiModelsStore,
    InMemoryApiSecretStore, Store,
};
use hortus_history::SessionState;
use hortus_tui::agent_panel::{
    AgentPicker, ApiModelsFetcher, EffortLevel, build_cli_session_config,
};
use hortus_tui::app::{build_workspace_layout, handle_workspace_key, handle_workspace_mouse};
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::layout::VisualLayout;
use hortus_tui::protocol::ProtoArg;
use hortus_tui::raster::Rasterizer;
use hortus_tui::render::{RenderOverlay, render_workspace_frame, workspace_geometry};
use hortus_tui::session::Mode;
use hortus_tui::workspace::{
    ApiConnectionTester, OpenOptions, SettingsTab, TabKind, Workspace, WorkspaceEnv,
};
use ratatui_core::backend::TestBackend;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::terminal::Terminal;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const FORBIDDEN_BOX_CHARS: [char; 10] = ['│', '┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼'];

struct DummyTester;
impl ApiConnectionTester for DummyTester {
    fn test_connection(
        &self,
        _connection: ApiConnectionConfig,
        _model: String,
        _cancel: ApiCancellation,
    ) -> Result<usize, ApiError> {
        Ok(0)
    }
}

struct MockModelsFetcher {
    models: Vec<String>,
    calls: Arc<AtomicUsize>,
}

impl ApiModelsFetcher for MockModelsFetcher {
    fn fetch_models(
        &self,
        _connection: ApiConnectionConfig,
        _cancel: ApiCancellation,
    ) -> Result<Vec<String>, ApiError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.models.clone())
    }
}

struct Harness {
    ws: Workspace,
    rasterizer: Rasterizer,
    cols: u16,
    rows: u16,
    terminal: Terminal<TestBackend>,
    layout: Option<VisualLayout>,
    overlay: RenderOverlay,
}

impl Harness {
    fn new(ws: Workspace, cols: u16, rows: u16) -> Self {
        Self {
            ws,
            rasterizer: Rasterizer::new(),
            cols,
            rows,
            terminal: Terminal::new(TestBackend::new(cols, rows)).unwrap(),
            layout: None,
            overlay: RenderOverlay::default(),
        }
    }

    fn frame(&mut self) -> String {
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
        self.layout = Some(layout);
        self.overlay = overlay;
        buffer_text(self.terminal.backend().buffer())
    }

    fn key(&mut self, code: KeyCode, mods: KeyModifiers) -> bool {
        let geom = workspace_geometry(Rect::new(0, 0, self.cols, self.rows), &self.ws);
        let layout = self.layout.as_ref().expect("render frame before key");
        handle_workspace_key(
            KeyEvent::new(code, mods),
            &mut self.ws,
            layout,
            &mut self.rasterizer,
            geom.content_width as usize,
            geom.viewport_rows as usize,
            self.cols,
        )
    }

    fn type_text(&mut self, s: &str) {
        for ch in s.chars() {
            self.key(KeyCode::Char(ch), KeyModifiers::NONE);
        }
    }

    fn click(&mut self, rect: Rect) {
        let geom = workspace_geometry(Rect::new(0, 0, self.cols, self.rows), &self.ws);
        let layout = self.layout.as_ref().expect("render frame before click");
        let mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        };
        handle_workspace_mouse(
            mouse,
            &mut self.ws,
            layout,
            &self.overlay,
            geom.viewport_rows as usize,
            self.cols,
        );
    }

    fn poll_until(&mut self, timeout: Duration, pred: impl Fn(&Workspace) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            self.ws.poll_agent_events();
            if pred(&self.ws) {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

fn buffer_text(buf: &Buffer) -> String {
    let mut out = String::new();
    for y in buf.area().y..buf.area().bottom() {
        let mut x = buf.area().x;
        while x < buf.area().right() {
            let sym = buf.cell((x, y)).map_or(" ", |c| c.symbol());
            if sym.is_empty() {
                x += 1;
                continue;
            }
            out.push_str(sym);
            x += hortus_tui::layout::grapheme_width(sym).max(1) as u16;
        }
        out.push('\n');
    }
    out
}

fn assert_no_box_chars(text: &str, label: &str) {
    for ch in FORBIDDEN_BOX_CHARS {
        assert!(
            !text.contains(ch),
            "{label} contains forbidden box-drawing char {ch:?}:\n{text}"
        );
    }
}

fn temp_dirs(tmp: &tempfile::TempDir) -> Directories {
    let dirs = Directories {
        config: tmp.path().join("config"),
        cache: tmp.path().join("cache"),
        data: tmp.path().join("data"),
    };
    fs::create_dir_all(&dirs.config).unwrap();
    fs::create_dir_all(&dirs.cache).unwrap();
    fs::create_dir_all(&dirs.data).unwrap();
    dirs
}

fn populate_vault(root: &Path) {
    fs::create_dir_all(root).unwrap();
    fs::write(root.join("alpha.md"), "# Alpha\n\nInitial alpha body.\n").unwrap();
    fs::write(root.join("beta.md"), "# Beta\n\nInitial beta body.\n").unwrap();
}

fn write_api_config(dirs: &Directories, id: &str, base_url: &str, model: &str) {
    let _store = Store::open(dirs.clone()).unwrap();
    let cfg = format!(
        r#"# Top comment
[tui]
theme = "catppuccin_mocha"

[agent]
default_profile = "{id}"

# Provider note
[[agent.api_profiles]]
id = "{id}"
name = "Local Loopback"
format = "openai"
base_url = "{base_url}" # keep endpoint comment
model = "{model}" # keep model comment
reasoning_effort = "low"
temperature = 0.25
max_tokens = 2048
max_steps = 8
custom_unknown = "stay"
"#
    );
    fs::write(dirs.config.join("config.toml"), cfg).unwrap();
}

fn spawn_sse_server(
    responses: Vec<(String, String)>,
) -> (String, Arc<AtomicUsize>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_bg = Arc::clone(&hits);
    let handle = thread::spawn(move || {
        for (_label, body) in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        req.extend_from_slice(&buf[..n]);
                        if let Some(pos) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&req[..pos]);
                            let content_len = headers
                                .lines()
                                .find_map(|line| {
                                    let (k, v) = line.split_once(':')?;
                                    k.eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())?
                                })
                                .unwrap_or(0);
                            if req.len() >= pos + 4 + content_len {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            hits_bg.fetch_add(1, Ordering::SeqCst);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("http://{addr}/v1"), hits, handle)
}

fn sse(value: &Value) -> String {
    format!("data: {value}\n\n")
}

#[test]
fn cold_start_and_browsing_agent_never_reads_api_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    write_api_config(&dirs, "openai", "https://api.example.invalid/v1", "gpt-5.2");

    let secrets = Arc::new(InMemoryApiSecretStore::new());
    secrets
        .save_key("openai", "sk-zero-cold-read-secret")
        .unwrap();
    let env = WorkspaceEnv::for_dirs(dirs, secrets.clone(), Arc::new(DummyTester), true);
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
    assert_eq!(
        secrets.read_count(),
        0,
        "Workspace::open must not read keys"
    );

    let mut h = Harness::new(ws, 140, 40);
    let _ = h.frame();
    assert_eq!(secrets.read_count(), 0);

    // Switch to Agent panel via shortcut `7` and open model picker via `Ctrl+M`.
    h.key(KeyCode::Char('7'), KeyModifiers::NONE);
    let txt_agent = h.frame();
    assert_no_box_chars(&txt_agent, "agent ready");
    assert_eq!(
        secrets.read_count(),
        0,
        "opening Agent tab must not read keys"
    );

    h.key(KeyCode::Char('m'), KeyModifiers::CONTROL);
    let txt_picker = h.frame();
    assert!(txt_picker.contains("选择模型"));
    assert_no_box_chars(&txt_picker, "agent model picker");
    assert_eq!(
        secrets.read_count(),
        0,
        "browsing model picker must not read keys"
    );

    // Opening Settings -> Agent lazily reads the active profile's key.
    h.ws.open_settings(SettingsTab::Agent);
    assert!(secrets.read_count() >= 1);
}

#[test]
fn snapshot_gate_blocks_agent_when_history_unavailable() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    // Place data_dir inside the vault so HistoryStore skips snapshots cleanly.
    let dirs = Directories {
        config: tmp.path().join("config"),
        cache: tmp.path().join("cache"),
        data: vault.join("nested-data"),
    };
    fs::create_dir_all(&dirs.config).unwrap();
    fs::create_dir_all(&dirs.cache).unwrap();
    fs::create_dir_all(&dirs.data).unwrap();
    let (base_url, hits, _srv) = spawn_sse_server(vec![]);
    write_api_config(&dirs, "local", &base_url, "test-model");

    let secrets = Arc::new(InMemoryApiSecretStore::new());
    let env = WorkspaceEnv::for_dirs(dirs, secrets.clone(), Arc::new(DummyTester), true);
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
    let mut h = Harness::new(ws, 140, 40);
    let _ = h.frame();
    h.key(KeyCode::Char('7'), KeyModifiers::NONE);
    let _ = h.frame();
    h.type_text("hello");
    h.key(KeyCode::Enter, KeyModifiers::NONE);
    let rendered = h.frame();
    assert!(rendered.contains("会话快照不可用"));
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "no HTTP request may be sent"
    );
    assert_eq!(
        secrets.read_count(),
        0,
        "secret must not be read when blocked"
    );
}

#[test]
fn api_loopback_stream_approval_history_lifecycle_transcript_and_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);

    let secret_token = "sk-loopback-secret-should-redact-12345";
    let step1_write = sse(&json!({
        "choices":[{"delta":{
            "reasoning_content": "先检查 alpha.md 再追加段落。",
            "tool_calls":[{"index":0,"id":"call_w1","function":{"name":"write_note","arguments":"{\"path\":\"alpha.md\",\"content\":\"# Alpha\\n\\nUpdated by Agent.\\n\"}"}}]
        },"finish_reason":"tool_calls"}]
    })) + "data: [DONE]\n\n";
    let step2_reply = sse(&json!({
        "choices":[{"delta":{"content": format!("已完成写入 {secret_token}")},"finish_reason":"stop"}]
    })) + "data: [DONE]\n\n";
    let step3_denied = sse(&json!({
        "choices":[{"delta":{
            "tool_calls":[{"index":0,"id":"call_w2","function":{"name":"write_note","arguments":"{\"path\":\"alpha.md\",\"content\":\"# Alpha\\n\\nShould never land.\\n\"}"}}]
        },"finish_reason":"tool_calls"}]
    })) + "data: [DONE]\n\n";
    let step4_after_deny = sse(&json!({
        "choices":[{"delta":{"content":"收到拒绝，已保持原状。"},"finish_reason":"stop"}]
    })) + "data: [DONE]\n\n";

    let (base_url, hits, srv) = spawn_sse_server(vec![
        ("step1".into(), step1_write),
        ("step2".into(), step2_reply),
        ("step3".into(), step3_denied),
        ("step4".into(), step4_after_deny),
    ]);
    write_api_config(&dirs, "local", &base_url, "loopback-model");

    let secrets = Arc::new(InMemoryApiSecretStore::new());
    secrets.save_key("local", secret_token).unwrap();
    let env = WorkspaceEnv::for_dirs(dirs, secrets, Arc::new(DummyTester), true);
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
    let sid = ws.history_session_id.clone().expect("baseline snapshot id");
    let mut h = Harness::new(ws, 140, 40);
    let _ = h.frame();
    h.key(KeyCode::Char('7'), KeyModifiers::NONE);
    let _ = h.frame();

    // Turn 1: triggers thought + approval prompt in Ask mode.
    h.type_text("update alpha");
    h.key(KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        h.poll_until(Duration::from_secs(5), |w| w
            .agent
            .pending_approval
            .is_some()),
        "expected approval request from write_note tool"
    );
    let state_during =
        h.ws.history_store
            .as_ref()
            .unwrap()
            .record(&sid)
            .unwrap()
            .state;
    assert_eq!(state_during, SessionState::Running);

    let approval_screen = h.frame();
    assert_no_box_chars(&approval_screen, "approval screen");
    assert!(approval_screen.contains("允许一次"));
    assert!(approval_screen.contains("始终允许"));
    assert!(approval_screen.contains("拒绝"));
    assert!(approval_screen.contains("▾ 思考"));
    assert!(approval_screen.contains("▏ "));

    // Collapse thought with Ctrl+T and verify toggle.
    h.key(KeyCode::Char('t'), KeyModifiers::CONTROL);
    let collapsed = h.frame();
    assert!(collapsed.contains("▸ 思考"));
    h.key(KeyCode::Char('t'), KeyModifiers::CONTROL);

    // Approve once using `y`.
    h.key(KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(
        h.poll_until(Duration::from_secs(5), |w| w.agent.active_turn.is_none()),
        "turn 1 must finish after approval"
    );
    let after_turn = h.frame();
    assert!(
        !after_turn.contains(secret_token),
        "API key must be redacted from UI"
    );
    assert!(after_turn.contains("<redacted>"));

    // History state transitioned back to Exited so Changes restore works immediately.
    let rec = h.ws.history_store.as_ref().unwrap().record(&sid).unwrap();
    assert_eq!(rec.state, SessionState::Exited);
    assert_eq!(rec.exit_code, Some(0));

    // Redacted transcript.json saved.
    let transcript =
        h.ws.history_store
            .as_ref()
            .unwrap()
            .load_transcript(&sid)
            .unwrap()
            .expect("transcript saved");
    assert!(transcript.contains("update alpha"));
    assert!(!transcript.contains(secret_token));

    // Open tab, disk, index, and Changes panel refreshed automatically.
    assert!(
        fs::read_to_string(vault.join("alpha.md"))
            .unwrap()
            .contains("Updated by Agent.")
    );
    assert!(h.ws.active_session().text().contains("Updated by Agent."));
    assert!(!h.ws.changes.is_empty());

    // Turn 2: deny write_note with `n` and confirm disk unchanged.
    h.type_text("try overwrite");
    h.key(KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        h.poll_until(Duration::from_secs(5), |w| w
            .agent
            .pending_approval
            .is_some()),
        "expected second approval request"
    );
    h.key(KeyCode::Char('n'), KeyModifiers::NONE);
    assert!(
        h.poll_until(Duration::from_secs(5), |w| w.agent.active_turn.is_none()),
        "turn 2 must finish after deny"
    );
    assert!(
        !fs::read_to_string(vault.join("alpha.md"))
            .unwrap()
            .contains("Should never land.")
    );

    // Restore from right-rail Changes (`6`) reverts both disk and open tab to baseline.
    h.key(KeyCode::Char('6'), KeyModifiers::NONE);
    let _ = h.frame();
    assert!(h.ws.restore_change(0));
    assert_eq!(
        fs::read_to_string(vault.join("alpha.md")).unwrap(),
        "# Alpha\n\nInitial alpha body.\n"
    );
    assert_eq!(
        h.ws.active_session().text(),
        "# Alpha\n\nInitial alpha body.\n"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 4);
    srv.join().unwrap();
}

#[test]
fn dirty_open_tab_is_not_overwritten_on_agent_fs_sync() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        true,
    );
    let mut ws = Workspace::open(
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
    ws.active_session_mut().insert_text("LOCAL UNSAVED ");
    assert!(ws.active_session().dirty);
    fs::write(vault.join("alpha.md"), "# Alpha\n\nWritten on disk.\n").unwrap();
    ws.sync_after_agent_fs_change();
    assert!(ws.active_session().text().contains("LOCAL UNSAVED "));
    assert_eq!(
        ws.toast.as_deref(),
        Some(tr(Lang::Zh, Key::AgentStatusDiskUpdatedDirty))
    );
}

#[test]
fn model_picker_refresh_effort_mode_slash_and_comment_preserving_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    write_api_config(&dirs, "openai", "http://127.0.0.1:9/v1", "gpt-5.2");
    let config_path = dirs.config.join("config.toml");

    let fetch_calls = Arc::new(AtomicUsize::new(0));
    let fetcher = Arc::new(MockModelsFetcher {
        models: vec!["gpt-5.2".into(), "deepseek-r1".into(), "gpt-5.2".into()],
        calls: Arc::clone(&fetch_calls),
    });
    let models_path = dirs.data.join(API_MODELS_FILE_NAME);
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        true,
    )
    .with_models_fetcher(fetcher);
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
    let mut h = Harness::new(ws, 140, 40);
    let _ = h.frame();
    h.key(KeyCode::Char('7'), KeyModifiers::NONE);
    let _ = h.frame();

    // Open model picker with Ctrl+M and click Refresh models.
    h.key(KeyCode::Char('m'), KeyModifiers::CONTROL);
    let _ = h.frame();
    let refresh_rect = h
        .overlay
        .agent_refresh_models_trigger
        .expect("refresh button");
    h.click(refresh_rect);
    assert!(
        h.poll_until(Duration::from_secs(3), |w| !w.agent.refreshing_models),
        "refresh must complete"
    );
    assert_eq!(fetch_calls.load(Ordering::SeqCst), 1);
    assert!(models_path.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::symlink_metadata(&models_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let raw_models = fs::read_to_string(&models_path).unwrap();
    assert!(!raw_models.contains("sk-"));
    let parsed: BTreeMap<String, Vec<String>> = serde_json::from_str(&raw_models).unwrap();
    assert_eq!(parsed["openai"], vec!["gpt-5.2", "deepseek-r1"]);

    // Reject symlink target cleanly via FileApiModelsStore.
    #[cfg(unix)]
    {
        let target = tmp.path().join("victim.json");
        fs::write(&target, "{\"keep\":[\"m0\"]}").unwrap();
        let sym = tmp.path().join("sym-models.json");
        std::os::unix::fs::symlink(&target, &sym).unwrap();
        assert!(
            FileApiModelsStore::new(sym)
                .save_models("openai", vec!["bad".into()])
                .is_err()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "{\"keep\":[\"m0\"]}");
    }

    // Select refreshed model `deepseek-r1` and verify comment-preserving write-back.
    let _ = h.frame();
    let ds_idx =
        h.ws.agent
            .model_options
            .iter()
            .position(|o| o.model_id == "deepseek-r1")
            .expect("refreshed model listed");
    assert!(h.ws.select_agent_model_option(ds_idx));
    let saved = fs::read_to_string(&config_path).unwrap();
    assert!(saved.contains("model = \"deepseek-r1\" # keep model comment"));
    assert!(saved.contains("base_url = \"http://127.0.0.1:9/v1\" # keep endpoint comment"));
    assert!(saved.contains("temperature = 0.25"));
    assert!(saved.contains("max_tokens = 2048"));
    assert!(saved.contains("custom_unknown = \"stay\""));

    // Shift+Tab cycles Effort: Low -> Medium -> High -> Default (removes key).
    assert_eq!(h.ws.agent.effort, EffortLevel::Low);
    h.key(KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(h.ws.agent.effort, EffortLevel::Medium);
    h.key(KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(h.ws.agent.effort, EffortLevel::High);
    h.key(KeyCode::BackTab, KeyModifiers::SHIFT);
    assert_eq!(h.ws.agent.effort, EffortLevel::Default);
    let after_default = fs::read_to_string(&config_path).unwrap();
    assert!(!after_default.contains("reasoning_effort"));
    assert!(after_default.contains("custom_unknown = \"stay\""));

    // Permission cycle via meta bar click: Interactive -> ReadOnly -> AutoApprove -> Interactive.
    let _ = h.frame();
    let perm_rect = h.overlay.agent_perm_trigger.expect("perm trigger");
    h.click(perm_rect);
    assert_eq!(h.ws.agent.permission_mode, PermissionMode::ReadOnly);
    h.click(perm_rect);
    assert_eq!(h.ws.agent.permission_mode, PermissionMode::AutoApprove);
    h.click(perm_rect);
    assert_eq!(h.ws.agent.permission_mode, PermissionMode::Interactive);

    // `/` opens slash command picker; `/think` opens effort picker; `/clear` clears; `/settings` opens Settings -> Agent.
    h.type_text("/");
    assert_eq!(h.ws.agent.picker, Some(AgentPicker::Slash));
    h.type_text("think");
    h.key(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(h.ws.agent.picker, Some(AgentPicker::Effort));
    h.key(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h.ws.agent.picker, None);

    h.ws.agent
        .messages
        .push(hortus_tui::agent_panel::AgentMessage::user("hello".into()));
    h.type_text("/clear");
    h.key(KeyCode::Enter, KeyModifiers::NONE);
    assert!(h.ws.agent.messages.is_empty());

    h.type_text("/settings");
    h.key(KeyCode::Enter, KeyModifiers::NONE);
    assert!(h.ws.settings.open);
    assert_eq!(h.ws.settings.tab, SettingsTab::Agent);
}

struct MockAcpTransport {
    inbound: mpsc::Receiver<TransportEvent>,
    inject: mpsc::Sender<TransportEvent>,
    cancelled: Arc<AtomicBool>,
    prompt_id: Option<Value>,
}

impl Transport for MockAcpTransport {
    fn send(&mut self, frame: Vec<u8>) -> RuntimeResult<()> {
        let msg: Value = serde_json::from_slice(&frame).unwrap();
        let method = msg["method"].as_str().unwrap_or_default();
        let id = msg["id"].clone();
        match method {
            "initialize" => {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": 1,
                        "agentCapabilities": {"loadSession": true, "sessionCapabilities": {"close": {}}}
                    }
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
            }
            "session/new" => {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "sessionId": "acp-tui-1",
                        "configOptions": [{
                            "id": "model",
                            "category": "model",
                            "currentValue": "acp-fast",
                            "options": [
                                {"value": "acp-fast", "name": "ACP Fast"},
                                {"value": "acp-deep", "name": "ACP Deep"}
                            ]
                        }]
                    }
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
            }
            "session/prompt" => {
                self.prompt_id = Some(id);
                let sid = "acp-tui-1";
                let thought = json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {"sessionId": sid, "update": {
                        "sessionUpdate": "agent_thought_chunk",
                        "content": {"type": "text", "text": "CLI 思考中"}
                    }}
                });
                let chunk = json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {"sessionId": sid, "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "ACP 回复内容"}
                    }}
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(thought)));
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(chunk)));
            }
            "session/cancel" => {
                self.cancelled.store(true, Ordering::SeqCst);
                let reply_id = self.prompt_id.take().unwrap_or(json!(1));
                let done = json!({
                    "jsonrpc": "2.0",
                    "id": reply_id,
                    "result": {"stopReason": "cancelled"}
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(done)));
            }
            "session/close" => {
                let reply = json!({"jsonrpc": "2.0", "id": id, "result": {}});
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
            }
            _ => {}
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> RuntimeResult<Option<TransportEvent>> {
        match self.inbound.recv_timeout(timeout) {
            Ok(ev) => Ok(Some(ev)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Ok(Some(TransportEvent::Eof)),
        }
    }

    fn shutdown(&mut self, _: &Timeouts) -> RuntimeResult<ExitOutcome> {
        Ok(ExitOutcome {
            code: Some(0),
            group_reaped: true,
            ..ExitOutcome::default()
        })
    }
}

fn line_bytes(v: Value) -> Vec<u8> {
    let mut b = serde_json::to_vec(&v).unwrap();
    b.push(b'\n');
    b
}

#[test]
fn external_cli_acp_pool_streams_handles_controls_and_esc_cancel() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        r#"[agent]
default_profile = "my-acp"

[[agent.profiles]]
id = "my-acp"
name = "My ACP"
command = "mock-acp"
adapter = "acp"
env_unset = ["HORTUS_DROP_ME"]
"#,
    )
    .unwrap();

    // Verify build_environment integration sets NO_PROXY bypass and strips env_unset.
    let cli_profiles = store.editable_config().unwrap().agent_profiles;
    let built_cfg = build_cli_session_config(&cli_profiles[0], vault.clone());
    assert_eq!(built_cfg.adapter, Adapter::Acp);
    let no_proxy = built_cfg
        .env
        .get(std::ffi::OsStr::new("NO_PROXY"))
        .and_then(|v| v.as_ref())
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    assert!(no_proxy.contains("127.0.0.1") && no_proxy.contains("localhost"));

    let cancelled = Arc::new(AtomicBool::new(false));
    let cancelled_bg = Arc::clone(&cancelled);
    let factory: Arc<dyn Fn() -> AgentRuntime + Send + Sync> = Arc::new(move || {
        let flag = Arc::clone(&cancelled_bg);
        AgentRuntime::with_transport_factory(move |_cfg: &SessionConfig| {
            let (tx, rx) = mpsc::channel();
            Ok(Box::new(MockAcpTransport {
                inbound: rx,
                inject: tx,
                cancelled: Arc::clone(&flag),
                prompt_id: None,
            }) as Box<dyn Transport>)
        })
    });

    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        true,
    )
    .with_cli_runtime_factory(factory);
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
    let sid = ws.history_session_id.clone().unwrap();
    let mut h = Harness::new(ws, 140, 40);
    let _ = h.frame();
    h.key(KeyCode::Char('7'), KeyModifiers::NONE);
    let _ = h.frame();
    h.type_text("run acp");
    h.key(KeyCode::Enter, KeyModifiers::NONE);

    // Wait for ControlsUpdated + thought + text delta.
    assert!(
        h.poll_until(Duration::from_secs(5), |w| {
            w.agent
                .messages
                .iter()
                .any(|m| m.text.contains("ACP 回复内容"))
        }),
        "expected ACP streaming text delta"
    );
    let screen = h.frame();
    assert!(screen.contains("CLI 思考中"));
    assert!(screen.contains("ACP 回复内容"));
    // No thought levels declared -> shows Built-in label.
    assert!(screen.contains("工具内置"));

    // Esc cancels the turn without exiting the app.
    let should_quit = h.key(KeyCode::Esc, KeyModifiers::NONE);
    assert!(!should_quit);
    assert!(
        cancelled.load(Ordering::SeqCst),
        "Esc must send session/cancel"
    );
    assert!(
        h.poll_until(Duration::from_secs(5), |w| w.agent.active_turn.is_none()),
        "turn should stop after cancel"
    );
    assert_eq!(
        h.ws.history_store
            .as_ref()
            .unwrap()
            .record(&sid)
            .unwrap()
            .state,
        SessionState::Exited
    );
}

#[test]
fn switching_to_readonly_during_pending_approval_denies_write() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);

    let step1_write = sse(&json!({
        "choices":[{"delta":{
            "tool_calls":[{"index":0,"id":"call_ro","function":{"name":"write_note","arguments":"{\"path\":\"beta.md\",\"content\":\"# Beta\\n\\nBlocked by read-only.\\n\"}"}}]
        },"finish_reason":"tool_calls"}]
    })) + "data: [DONE]\n\n";
    let step2_reply = sse(&json!({
        "choices":[{"delta":{"content":"只读模式已阻断写入。"},"finish_reason":"stop"}]
    })) + "data: [DONE]\n\n";
    let (base_url, hits, srv) = spawn_sse_server(vec![
        ("step1".into(), step1_write),
        ("step2".into(), step2_reply),
    ]);
    write_api_config(&dirs, "local", &base_url, "loopback-model");

    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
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
        env,
    )
    .unwrap();
    let mut h = Harness::new(ws, 140, 40);
    let _ = h.frame();
    h.key(KeyCode::Char('7'), KeyModifiers::NONE);
    let _ = h.frame();
    h.type_text("edit beta");
    h.key(KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        h.poll_until(Duration::from_secs(5), |w| w
            .agent
            .pending_approval
            .is_some()),
        "expected pending approval"
    );
    // Switch to ReadOnly via /mode readonly.
    h.type_text("/mode readonly");
    h.key(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(h.ws.agent.permission_mode, PermissionMode::ReadOnly);
    assert!(
        h.poll_until(Duration::from_secs(5), |w| w.agent.active_turn.is_none()),
        "turn must complete after ReadOnly denies approval"
    );
    assert_eq!(
        fs::read_to_string(vault.join("beta.md")).unwrap(),
        "# Beta\n\nInitial beta body.\n"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    srv.join().unwrap();
}

#[test]
fn restore_renamed_deduplicates_when_both_old_and_new_tabs_open() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        true,
    );
    let mut ws = Workspace::open(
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
    // Open alpha.md first, then rename alpha.md -> renamed.md and open renamed.md too.
    ws.open_note_tab("alpha.md", None).unwrap();
    fs::rename(vault.join("alpha.md"), vault.join("renamed.md")).unwrap();
    ws.refresh_changes();
    ws.open_note_tab("renamed.md", None).unwrap();
    assert_eq!(ws.tabs.len(), 2);
    let idx = ws
        .changes
        .iter()
        .position(|c| c.entry.old_path.as_deref() == Some("alpha.md"))
        .expect("rename change entry");
    assert!(ws.restore_change(idx));
    let alpha_tabs = ws
        .tabs
        .iter()
        .filter(|t| matches!(&t.kind, TabKind::VaultNote { rel_path } if rel_path == "alpha.md"))
        .count();
    assert_eq!(
        alpha_tabs, 1,
        "rename restore must not leave duplicate alpha.md tabs"
    );
}

#[test]
fn saving_custom_theme_with_warning_preserves_theme_warning_toast() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        true,
    );
    let mut ws = Workspace::open(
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
    ws.open_custom_theme_tab().unwrap();
    let len = ws.active_session().text().len();
    for _ in 0..len {
        ws.active_session_mut().backspace();
    }
    ws.active_session_mut()
        .insert_text("inherits = \"nonexistent_preset\"\n");
    ws.save_active_tab().unwrap();
    assert_eq!(
        ws.toast.as_deref(),
        Some(tr(Lang::Zh, Key::StatusThemeWarning))
    );
}
