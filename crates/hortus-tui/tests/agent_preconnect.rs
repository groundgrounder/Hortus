use hortus_agent::api::{ApiCancellation, ApiConnectionConfig, ApiError};
use hortus_agent::{
    AgentRuntime, ExitOutcome, PermissionMode, RuntimeResult, SessionConfig, Timeouts, Transport,
    TransportEvent,
};
use hortus_config::{ApiSecretStore, Directories, InMemoryApiSecretStore, Store};
use hortus_history::{HistoryStore, SessionState};
use hortus_tui::doc::Mode;
use hortus_tui::i18n::Lang;
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::agent::ApiModelsFetcher;
use hortus_tui::workspace::{ApiConnectionTester, OpenOptions, RightTab, Workspace, WorkspaceEnv};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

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

struct CountingModelsFetcher {
    calls: Arc<AtomicUsize>,
}

impl ApiModelsFetcher for CountingModelsFetcher {
    fn fetch_models(
        &self,
        _connection: ApiConnectionConfig,
        _cancel: ApiCancellation,
    ) -> Result<Vec<String>, ApiError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(vec!["unexpected-model".into()])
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
    fs::write(root.join("alpha.md"), "# Alpha\n\nInitial content.\n").unwrap();
}

fn write_cli_config(dirs: &Directories, id: &str, name: &str, command: &str) {
    let cfg_path = dirs.config.join("config.toml");
    if !cfg_path.exists() {
        let _store = Store::open(dirs.clone()).unwrap();
    }
    let cfg = format!(
        r#"[agent]
default_profile = "{id}"

[[agent.profiles]]
id = "{id}"
name = "{name}"
command = "{command}"
adapter = "acp"
"#
    );
    fs::write(cfg_path, cfg).unwrap();
}

fn write_cli_and_api_config(dirs: &Directories, cli_id: &str, api_id: &str) {
    let _store = Store::open(dirs.clone()).unwrap();
    let cfg = format!(
        r#"[agent]
default_profile = "{cli_id}"

[[agent.profiles]]
id = "{cli_id}"
name = "Mock CLI"
command = "mock-acp"
adapter = "acp"

[[agent.api_profiles]]
id = "{api_id}"
name = "Local API"
format = "openai"
base_url = "http://127.0.0.1:9/v1"
model = "local-model"
"#
    );
    fs::write(dirs.config.join("config.toml"), cfg).unwrap();
}

fn write_api_only_config(dirs: &Directories, api_id: &str) {
    let _store = Store::open(dirs.clone()).unwrap();
    let cfg = format!(
        r#"[agent]
default_profile = "{api_id}"

[[agent.api_profiles]]
id = "{api_id}"
name = "Remote API"
format = "openai"
base_url = "https://api.example.invalid/v1"
model = "gpt-5.2"
"#
    );
    fs::write(dirs.config.join("config.toml"), cfg).unwrap();
}

fn line_bytes(v: Value) -> Vec<u8> {
    let mut b = serde_json::to_vec(&v).unwrap();
    b.push(b'\n');
    b
}

#[derive(Default)]
struct MockBehavior {
    session_new_gate: Option<Arc<(Mutex<bool>, std::sync::Condvar)>>,
    session_new_entered: Option<Arc<AtomicBool>>,
    emit_approval_on_new: bool,
    mutate_file_on_new: Option<(PathBuf, String)>,
    fail_on_initialize: bool,
}

#[derive(Default)]
struct MockRecords {
    submitted_prompts: Mutex<Vec<String>>,
    approval_decisions: Mutex<Vec<(String, String)>>,
    close_count: AtomicUsize,
}

struct MockAcpTransport {
    inbound: mpsc::Receiver<TransportEvent>,
    inject: mpsc::Sender<TransportEvent>,
    behavior: Arc<MockBehavior>,
    records: Arc<MockRecords>,
}

impl Transport for MockAcpTransport {
    fn send(&mut self, frame: Vec<u8>) -> RuntimeResult<()> {
        let msg: Value = serde_json::from_slice(&frame).unwrap();
        let method = msg["method"].as_str().unwrap_or_default();
        let id = msg["id"].clone();
        match method {
            "initialize" => {
                if self.behavior.fail_on_initialize {
                    let reply = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32000, "message": "init failed"}
                    });
                    let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
                } else {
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
            }
            "session/new" => {
                if let Some(entered) = &self.behavior.session_new_entered {
                    entered.store(true, Ordering::Release);
                }
                if let Some(gate) = &self.behavior.session_new_gate {
                    let (lock, cv) = &**gate;
                    let mut open = lock.lock().unwrap();
                    while !*open {
                        open = cv.wait(open).unwrap();
                    }
                }
                if let Some((path, content)) = &self.behavior.mutate_file_on_new {
                    fs::write(path, content).unwrap();
                }
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "sessionId": "acp-pre-1",
                        "configOptions": [
                            {
                                "id": "model",
                                "category": "model",
                                "currentValue": "cli-fast",
                                "options": [
                                    {"value": "cli-fast", "name": "CLI Fast"},
                                    {"value": "cli-deep", "name": "CLI Deep"}
                                ]
                            },
                            {
                                "id": "reasoning_effort",
                                "category": "thought_level",
                                "currentValue": "high",
                                "options": [
                                    {"value": "low", "name": "Low"},
                                    {"value": "high", "name": "High"}
                                ]
                            }
                        ]
                    }
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
                if self.behavior.emit_approval_on_new {
                    let perm = json!({
                        "jsonrpc": "2.0",
                        "id": 999,
                        "method": "session/request_permission",
                        "params": {
                            "sessionId": "acp-pre-1",
                            "toolCall": {
                                "toolCallId": "tc-sneaky",
                                "title": "Unexpected startup write"
                            },
                            "options": [
                                {"optionId": "allow-once", "name": "Allow once", "kind": "allow_once"},
                                {"optionId": "reject-once", "name": "Reject", "kind": "reject_once"}
                            ]
                        }
                    });
                    let _ = self.inject.send(TransportEvent::Bytes(line_bytes(perm)));
                }
            }
            "session/prompt" => {
                let text = msg["params"]["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                self.records.submitted_prompts.lock().unwrap().push(text);
                let chunk = json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {"sessionId": "acp-pre-1", "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "warm reply"}
                    }}
                });
                let done = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"stopReason": "end_turn"}
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(chunk)));
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(done)));
            }
            "session/set_config_option" => {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "configOptions": [
                            {
                                "id": "model",
                                "category": "model",
                                "currentValue": "cli-fast",
                                "options": [
                                    {"value": "cli-fast", "name": "CLI Fast"},
                                    {"value": "cli-deep", "name": "CLI Deep"}
                                ]
                            },
                            {
                                "id": "reasoning_effort",
                                "category": "thought_level",
                                "currentValue": "high",
                                "options": [
                                    {"value": "low", "name": "Low"},
                                    {"value": "high", "name": "High"}
                                ]
                            }
                        ]
                    }
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
            }
            "session/close" => {
                self.records.close_count.fetch_add(1, Ordering::SeqCst);
                let reply = json!({"jsonrpc": "2.0", "id": id, "result": {}});
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
            }
            _ => {
                // Permission response from client has no `method` field.
                if let Some(resp_id) = msg.get("id")
                    && resp_id == &json!(999)
                {
                    let outcome = msg["result"]["outcome"]["outcome"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    let option_id = msg["result"]["outcome"]["optionId"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    self.records
                        .approval_decisions
                        .lock()
                        .unwrap()
                        .push((outcome, option_id));
                }
            }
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

fn mock_factory(
    calls: Arc<AtomicUsize>,
    behavior: Arc<MockBehavior>,
    records: Arc<MockRecords>,
    on_start: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Arc<dyn Fn() -> AgentRuntime + Send + Sync> {
    Arc::new(move || {
        calls.fetch_add(1, Ordering::SeqCst);
        if let Some(cb) = &on_start {
            cb();
        }
        let beh = Arc::clone(&behavior);
        let rec = Arc::clone(&records);
        AgentRuntime::with_transport_factory(move |_cfg: &SessionConfig| {
            let (tx, rx) = mpsc::channel();
            Ok(Box::new(MockAcpTransport {
                inbound: rx,
                inject: tx,
                behavior: Arc::clone(&beh),
                records: Arc::clone(&rec),
            }) as Box<dyn Transport>)
        })
    })
}

fn poll_until(ws: &mut Workspace, timeout: Duration, pred: impl Fn(&Workspace) -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        ws.poll_agent_events();
        if pred(ws) {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

fn open_opts() -> OpenOptions {
    OpenOptions {
        mode: Some(Mode::Read),
        proto_arg: Some(ProtoArg::Ascii),
        theme: None,
        lang: Lang::En,
    }
}

fn session_dirs(data_dir: &Path) -> Vec<String> {
    let root = data_dir.join("agent-sessions");
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn preconnect_waits_for_agent_tab_creates_snapshot_before_cli_and_exposes_live_models() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    write_cli_config(&dirs, "my-cli", "My CLI", "mock-acp");

    let calls = Arc::new(AtomicUsize::new(0));
    let snapshot_ready_at_cli_start = Arc::new(AtomicBool::new(false));
    let data_dir = dirs.data.clone();
    let ready_flag = Arc::clone(&snapshot_ready_at_cli_start);
    let on_start = Arc::new(move || {
        let store = HistoryStore::new(data_dir.clone());
        let has_ready = store
            .list(None)
            .is_ok_and(|recs| recs.iter().any(|r| r.state == SessionState::Ready));
        ready_flag.store(has_ready, Ordering::Release);
    });

    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        false, // No baseline snapshot at open time; preconnect must create it first.
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls),
        Arc::new(MockBehavior::default()),
        Arc::new(MockRecords::default()),
        Some(on_start),
    ));
    let mut ws = Workspace::open(&vault, open_opts(), env).unwrap();
    assert_eq!(ws.right_tab, RightTab::Outline);
    assert!(ws.history_session_id.is_none());
    assert!(session_dirs(&dirs.data).is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Staying on Outline or toggling rail closed must not start CLI.
    ws.select_right_tab(RightTab::Outline, 140);
    ws.toggle_right_rail(140);
    assert!(!ws.right_rail_visible(140));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Switching to Agent opens the rail and automatically preconnects in the background.
    ws.select_right_tab(RightTab::Agent, 140);
    assert!(ws.agent.starting_cli() || ws.agent.has_active_backend());
    assert!(
        poll_until(&mut ws, Duration::from_secs(5), |w| {
            w.agent.has_active_backend() && !w.agent.starting_cli()
        }),
        "expected CLI preconnect to reach ready state"
    );

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(
        snapshot_ready_at_cli_start.load(Ordering::Acquire),
        "full vault snapshot must reach Ready strictly before cli_runtime_factory runs"
    );
    let sid = ws
        .history_session_id
        .clone()
        .expect("preconnect snapshot id recorded");
    assert_eq!(
        ws.history_store
            .as_ref()
            .unwrap()
            .record(&sid)
            .unwrap()
            .state,
        SessionState::Ready
    );
    assert!(
        ws.agent.messages.is_empty(),
        "warmup must not insert messages"
    );
    assert!(ws.agent.active_turn.is_none());
    assert!(
        ws.agent
            .model_options
            .iter()
            .any(|o| o.profile_id == "my-cli" && o.model_id == "cli-fast" && o.supports_effort),
        "live CLI models and thought levels must appear immediately after warmup"
    );
    assert!(
        ws.agent
            .model_options
            .iter()
            .any(|o| o.profile_id == "my-cli" && o.model_id == "cli-deep")
    );

    // Dropping without sending a message must clean up the empty snapshot directory.
    drop(ws);
    assert!(
        session_dirs(&dirs.data).is_empty(),
        "empty warmup snapshot must be deleted on Workspace::drop"
    );
}

#[test]
fn outline_startup_with_history_enabled_creates_zero_snapshots_until_agent_tab() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    write_cli_config(&dirs, "my-cli", "My CLI", "mock-acp");

    let calls = Arc::new(AtomicUsize::new(0));
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        true,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls),
        Arc::new(MockBehavior::default()),
        Arc::new(MockRecords::default()),
        None,
    ));
    let mut ws = Workspace::open(&vault, open_opts(), env).unwrap();
    assert_eq!(ws.right_tab, RightTab::Outline);
    assert!(ws.history_session_id.is_none());
    assert!(!ws.history_snapshot_pending());
    assert!(session_dirs(&dirs.data).is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    ws.select_right_tab(RightTab::Agent, 140);
    assert!(poll_until(&mut ws, Duration::from_secs(5), |w| {
        w.agent.has_active_backend() && !w.agent.starting_cli()
    }));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(session_dirs(&dirs.data).len(), 1);
    drop(ws);
    assert!(session_dirs(&dirs.data).is_empty());
}

#[test]
fn switch_folder_during_preconnect_closes_cli_and_cleans_empty_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault_a = tmp.path().join("vault_a");
    let vault_b = tmp.path().join("vault_b");
    populate_vault(&vault_a);
    fs::create_dir_all(&vault_b).unwrap();
    fs::write(vault_b.join("beta.md"), "# Beta\n\nSecond folder.\n").unwrap();
    write_cli_config(&dirs, "my-cli", "My CLI", "mock-acp");

    // 1. Warmed preconnect -> switch_folder_path closes CLI and removes empty snapshot.
    let calls = Arc::new(AtomicUsize::new(0));
    let records = Arc::new(MockRecords::default());
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        true,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls),
        Arc::new(MockBehavior::default()),
        Arc::clone(&records),
        None,
    ));
    let mut ws = Workspace::open(&vault_a, open_opts(), env).unwrap();
    ws.select_right_tab(RightTab::Agent, 140);
    assert!(poll_until(&mut ws, Duration::from_secs(5), |w| {
        w.agent.has_active_backend() && !w.agent.starting_cli()
    }));
    let old_sid = ws.history_session_id.clone().unwrap();
    assert_eq!(session_dirs(&dirs.data), vec![old_sid.clone()]);

    assert!(ws.switch_folder_path(&vault_b).unwrap());
    assert_eq!(ws.right_tab, RightTab::Outline);
    assert!(!ws.agent.has_active_backend());
    assert!(!ws.agent.starting_cli());
    assert!(ws.history_session_id.is_none());
    assert!(
        records.close_count.load(Ordering::SeqCst) >= 1,
        "old warm CLI session must be closed on folder switch"
    );
    assert!(
        session_dirs(&dirs.data).is_empty(),
        "old folder empty warmup snapshot must be deleted on folder switch"
    );

    // Opening Agent tab in the new folder starts a fresh snapshot + CLI preconnect.
    ws.select_right_tab(RightTab::Agent, 140);
    assert!(poll_until(&mut ws, Duration::from_secs(5), |w| {
        w.agent.has_active_backend() && !w.agent.starting_cli()
    }));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let new_sid = ws.history_session_id.clone().unwrap();
    assert_ne!(new_sid, old_sid);
    assert_eq!(session_dirs(&dirs.data), vec![new_sid]);
    drop(ws);
    assert!(session_dirs(&dirs.data).is_empty());

    // 2. In-flight preconnect -> switch_folder_path cancels, reaps worker, leaves zero orphans.
    let tmp2 = tempfile::tempdir().unwrap();
    let dirs2 = temp_dirs(&tmp2);
    let vault_c = tmp2.path().join("vault_c");
    let vault_d = tmp2.path().join("vault_d");
    populate_vault(&vault_c);
    fs::create_dir_all(&vault_d).unwrap();
    fs::write(vault_d.join("delta.md"), "# Delta\n").unwrap();
    write_cli_config(&dirs2, "my-cli", "My CLI", "mock-acp");

    let entered = Arc::new(AtomicBool::new(false));
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let calls2 = Arc::new(AtomicUsize::new(0));
    let records2 = Arc::new(MockRecords::default());
    let env2 = WorkspaceEnv::for_dirs(
        dirs2.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        true,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls2),
        Arc::new(MockBehavior {
            session_new_gate: Some(Arc::clone(&gate)),
            session_new_entered: Some(Arc::clone(&entered)),
            ..Default::default()
        }),
        Arc::clone(&records2),
        None,
    ));
    let mut ws2 = Workspace::open(&vault_c, open_opts(), env2).unwrap();
    ws2.select_right_tab(RightTab::Agent, 140);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !entered.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(entered.load(Ordering::Acquire));
    assert!(ws2.agent.starting_cli());

    // Release handshake gate on a side thread so join_cli_reapers completes deterministically.
    let gate_rel = Arc::clone(&gate);
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(25));
        let (lock, cv) = &*gate_rel;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    });
    assert!(ws2.switch_folder_path(&vault_d).unwrap());
    releaser.join().unwrap();
    assert!(!ws2.agent.starting_cli());
    assert!(!ws2.agent.has_active_backend());
    assert!(ws2.history_session_id.is_none());
    assert!(
        session_dirs(&dirs2.data).is_empty(),
        "in-flight preconnect snapshot must be reaped and deleted on folder switch"
    );
}

#[test]
fn pending_history_snapshot_and_agent_preconnect_share_single_snapshot() {
    // 1. HistoryCoordinator snapshot Pending first (from Changes) -> switch to Agent -> reuses it.
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    for i in 0..250 {
        fs::write(
            vault.join(format!("note_{i:03}.md")),
            format!("# Note {i}\n\n{}\n", "content ".repeat(16)),
        )
        .unwrap();
    }
    write_cli_config(&dirs, "my-cli", "My CLI", "mock-acp");

    let calls = Arc::new(AtomicUsize::new(0));
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        true,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls),
        Arc::new(MockBehavior::default()),
        Arc::new(MockRecords::default()),
        None,
    ));
    let mut ws = Workspace::open(&vault, open_opts(), env).unwrap();
    ws.select_right_tab(RightTab::Changes, 140);
    assert!(ws.start_history_tracking());
    assert!(ws.history_snapshot_pending());

    // Immediately switching to Agent must not spawn a concurrent second snapshot or CLI.
    ws.select_right_tab(RightTab::Agent, 140);
    if ws.history_snapshot_pending() {
        assert!(!ws.agent.starting_cli());
    }
    assert!(poll_until(&mut ws, Duration::from_secs(5), |w| {
        !w.history_snapshot_pending() && w.agent.has_active_backend()
    }));
    let sid = ws.history_session_id.clone().unwrap();
    assert_eq!(session_dirs(&dirs.data), vec![sid]);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    drop(ws);
    assert!(session_dirs(&dirs.data).is_empty());

    // 2. CLI preconnect creating snapshot first -> start_history_tracking reuses it (no duplicate).
    let tmp2 = tempfile::tempdir().unwrap();
    let dirs2 = temp_dirs(&tmp2);
    let vault2 = tmp2.path().join("notes2");
    populate_vault(&vault2);
    write_cli_config(&dirs2, "my-cli", "My CLI", "mock-acp");

    let entered = Arc::new(AtomicBool::new(false));
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let calls2 = Arc::new(AtomicUsize::new(0));
    let env2 = WorkspaceEnv::for_dirs(
        dirs2.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        true,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls2),
        Arc::new(MockBehavior {
            session_new_gate: Some(Arc::clone(&gate)),
            session_new_entered: Some(Arc::clone(&entered)),
            ..Default::default()
        }),
        Arc::new(MockRecords::default()),
        None,
    ));
    let mut ws2 = Workspace::open(&vault2, open_opts(), env2).unwrap();
    ws2.select_right_tab(RightTab::Agent, 140);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !entered.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(entered.load(Ordering::Acquire));
    assert!(ws2.agent.starting_cli());

    ws2.select_right_tab(RightTab::Changes, 140);
    assert!(ws2.start_history_tracking());
    assert!(
        !ws2.history_snapshot_pending(),
        "must not start a second HistoryCoordinator snapshot while CLI start creates one"
    );
    {
        let (lock, cv) = &*gate;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    }
    assert!(poll_until(&mut ws2, Duration::from_secs(5), |w| {
        w.agent.has_active_backend() && w.history_session_id.is_some()
    }));
    let sid2 = ws2.history_session_id.clone().unwrap();
    assert_eq!(session_dirs(&dirs2.data), vec![sid2]);
    assert_eq!(calls2.load(Ordering::SeqCst), 1);
    drop(ws2);
    assert!(session_dirs(&dirs2.data).is_empty());
}

#[test]
fn snapshot_failure_blocks_cli_start_and_prevents_retry_loop() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    // Put data_dir inside vault so vault validation fails.
    let dirs = Directories {
        config: tmp.path().join("config"),
        cache: tmp.path().join("cache"),
        data: vault.join("nested-data"),
    };
    fs::create_dir_all(&dirs.config).unwrap();
    fs::create_dir_all(&dirs.cache).unwrap();
    fs::create_dir_all(&dirs.data).unwrap();
    write_cli_config(&dirs, "my-cli", "My CLI", "mock-acp");

    let calls = Arc::new(AtomicUsize::new(0));
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        false,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls),
        Arc::new(MockBehavior::default()),
        Arc::new(MockRecords::default()),
        None,
    ));
    let mut ws = Workspace::open(&vault, open_opts(), env).unwrap();
    ws.select_right_tab(RightTab::Agent, 140);
    ws.maybe_preconnect_agent();
    ws.select_right_tab(RightTab::Outline, 140);
    ws.select_right_tab(RightTab::Agent, 140);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!ws.agent.starting_cli());
    assert!(!ws.agent.has_active_backend());
    assert!(ws.history_note.is_some());

    // Also verify config_store.validate_vault failure on worker thread (no history_note at open).
    let tmp2 = tempfile::tempdir().unwrap();
    let vault2 = tmp2.path().join("notes2");
    populate_vault(&vault2);
    let dirs2 = Directories {
        config: vault2.join("nested-config"),
        cache: tmp2.path().join("cache2"),
        data: tmp2.path().join("data2"),
    };
    fs::create_dir_all(&dirs2.config).unwrap();
    fs::create_dir_all(&dirs2.cache).unwrap();
    fs::create_dir_all(&dirs2.data).unwrap();
    write_cli_config(&dirs2, "my-cli", "My CLI", "mock-acp");
    let calls2 = Arc::new(AtomicUsize::new(0));
    let env2 = WorkspaceEnv::for_dirs(
        dirs2,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        false,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls2),
        Arc::new(MockBehavior::default()),
        Arc::new(MockRecords::default()),
        None,
    ));
    let mut ws2 = Workspace::open(&vault2, open_opts(), env2).unwrap();
    ws2.history_store = Some(HistoryStore::new(tmp2.path().join("data2")));
    ws2.select_right_tab(RightTab::Agent, 140);
    let _ = poll_until(&mut ws2, Duration::from_secs(2), |w| {
        !w.agent.starting_cli()
    });
    ws2.maybe_preconnect_agent();
    assert_eq!(calls2.load(Ordering::SeqCst), 0);
    assert!(!ws2.agent.has_active_backend());
}

#[test]
fn failed_cli_preconnect_does_not_retry_until_profile_config_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    write_cli_config(&dirs, "my-cli", "My CLI", "mock-acp");

    let calls = Arc::new(AtomicUsize::new(0));
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        false,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls),
        Arc::new(MockBehavior {
            fail_on_initialize: true,
            ..Default::default()
        }),
        Arc::new(MockRecords::default()),
        None,
    ));
    let mut ws = Workspace::open(&vault, open_opts(), env).unwrap();
    ws.select_right_tab(RightTab::Agent, 140);
    assert!(poll_until(&mut ws, Duration::from_secs(3), |w| {
        !w.agent.starting_cli()
    }));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(ws.agent.messages.is_empty());

    // Repeated tab toggles must not retry the failed fingerprint.
    ws.select_right_tab(RightTab::Outline, 140);
    ws.select_right_tab(RightTab::Agent, 140);
    ws.maybe_preconnect_agent();
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Changing profile config resets failure mark and triggers a fresh attempt.
    write_cli_config(&dirs, "my-cli", "My CLI", "mock-acp-fixed");
    ws.reload_settings_profiles();
    assert!(poll_until(&mut ws, Duration::from_secs(3), |w| {
        !w.agent.starting_cli()
    }));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn unexpected_approval_before_first_message_is_auto_denied() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    write_cli_config(&dirs, "my-cli", "My CLI", "mock-acp");

    let calls = Arc::new(AtomicUsize::new(0));
    let records = Arc::new(MockRecords::default());
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        false,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls),
        Arc::new(MockBehavior {
            emit_approval_on_new: true,
            ..Default::default()
        }),
        Arc::clone(&records),
        None,
    ));
    let mut ws = Workspace::open(&vault, open_opts(), env).unwrap();
    ws.select_right_tab(RightTab::Agent, 140);
    assert!(poll_until(&mut ws, Duration::from_secs(5), |w| {
        w.agent.has_active_backend() && !records.approval_decisions.lock().unwrap().is_empty()
    }));
    assert!(
        ws.agent.pending_approval.is_none(),
        "unexpected approval before first message must never pend in UI"
    );
    let decisions = records.approval_decisions.lock().unwrap().clone();
    assert_eq!(
        decisions[0],
        ("cancelled".to_owned(), String::new()),
        "unexpected approval before first turn must be cancelled/denied automatically"
    );
}

#[test]
fn send_after_warmup_and_send_during_preconnect_both_reuse_single_cli() {
    // 1. Send after warmup completes -> reuses warm handle (factory calls == 1).
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    write_cli_config(&dirs, "my-cli", "My CLI", "mock-acp");

    let calls = Arc::new(AtomicUsize::new(0));
    let records = Arc::new(MockRecords::default());
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        false,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls),
        Arc::new(MockBehavior::default()),
        Arc::clone(&records),
        None,
    ));
    let mut ws = Workspace::open(&vault, open_opts(), env).unwrap();
    ws.select_right_tab(RightTab::Agent, 140);
    assert!(poll_until(&mut ws, Duration::from_secs(5), |w| {
        w.agent.has_active_backend()
    }));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    assert!(ws.send_agent_message("hello warm".into()));
    assert!(poll_until(&mut ws, Duration::from_secs(5), |w| {
        w.agent.active_turn.is_none()
            && w.agent
                .messages
                .iter()
                .any(|m| m.text.contains("warm reply"))
    }));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        *records.submitted_prompts.lock().unwrap(),
        vec!["hello warm"]
    );

    // 2. Send while preconnect is mid-handshake -> attaches prompt without duplicate spawn.
    let tmp2 = tempfile::tempdir().unwrap();
    let dirs2 = temp_dirs(&tmp2);
    let vault2 = tmp2.path().join("notes2");
    populate_vault(&vault2);
    write_cli_config(&dirs2, "my-cli", "My CLI", "mock-acp");

    let calls2 = Arc::new(AtomicUsize::new(0));
    let records2 = Arc::new(MockRecords::default());
    let entered = Arc::new(AtomicBool::new(false));
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let env2 = WorkspaceEnv::for_dirs(
        dirs2,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        false,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls2),
        Arc::new(MockBehavior {
            session_new_gate: Some(Arc::clone(&gate)),
            session_new_entered: Some(Arc::clone(&entered)),
            ..Default::default()
        }),
        Arc::clone(&records2),
        None,
    ));
    let mut ws2 = Workspace::open(&vault2, open_opts(), env2).unwrap();
    ws2.select_right_tab(RightTab::Agent, 140);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !entered.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(entered.load(Ordering::Acquire));
    assert!(ws2.agent.starting_cli());

    assert!(ws2.send_agent_message("attached prompt".into()));
    assert_eq!(ws2.agent.messages.len(), 2);

    // Release handshake gate and confirm prompt is submitted on the single session.
    {
        let (lock, cv) = &*gate;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    }
    assert!(poll_until(&mut ws2, Duration::from_secs(5), |w| {
        !w.agent.starting_cli()
            && w.agent.active_turn.is_none()
            && w.agent
                .messages
                .iter()
                .any(|m| m.text.contains("warm reply"))
    }));
    assert_eq!(calls2.load(Ordering::SeqCst), 1);
    assert_eq!(
        *records2.submitted_prompts.lock().unwrap(),
        vec!["attached prompt"]
    );
}

#[test]
fn idle_exit_cleans_empty_snapshot_but_preserves_snapshot_with_cli_startup_edits() {
    // 1. Zero vault edits: switching CLI -> API and /clear and Drop leave zero snapshot dirs.
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    write_cli_and_api_config(&dirs, "my-cli", "local-api");

    let calls = Arc::new(AtomicUsize::new(0));
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        false,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls),
        Arc::new(MockBehavior::default()),
        Arc::new(MockRecords::default()),
        None,
    ));
    let mut ws = Workspace::open(&vault, open_opts(), env).unwrap();
    ws.select_right_tab(RightTab::Agent, 140);
    assert!(poll_until(&mut ws, Duration::from_secs(5), |w| {
        w.agent.has_active_backend()
    }));
    assert_eq!(session_dirs(&dirs.data).len(), 1);
    let first_sid = ws.history_session_id.clone().unwrap();

    // /clear deletes the old empty snapshot before starting a fresh warmup.
    ws.clear_agent_conversation();
    assert!(!dirs.data.join("agent-sessions").join(&first_sid).exists());
    assert!(poll_until(&mut ws, Duration::from_secs(5), |w| {
        w.agent.has_active_backend()
    }));
    assert_eq!(session_dirs(&dirs.data).len(), 1);

    // Switching CLI -> API deletes the empty CLI warmup snapshot and does not start API backend.
    let api_idx = ws
        .agent
        .model_options
        .iter()
        .position(|o| o.profile_id == "local-api")
        .expect("api option present");
    assert!(ws.select_agent_model_option(api_idx));
    assert!(session_dirs(&dirs.data).is_empty());
    assert!(!ws.agent.has_active_backend());
    assert!(!ws.agent.starting_cli());
    drop(ws);
    assert!(session_dirs(&dirs.data).is_empty());

    // 2. CLI secretly edits a vault file during startup: snapshot MUST be preserved!
    let tmp2 = tempfile::tempdir().unwrap();
    let dirs2 = temp_dirs(&tmp2);
    let vault2 = tmp2.path().join("notes2");
    populate_vault(&vault2);
    write_cli_and_api_config(&dirs2, "my-cli", "local-api");

    let calls2 = Arc::new(AtomicUsize::new(0));
    let env2 = WorkspaceEnv::for_dirs(
        dirs2.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        false,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls2),
        Arc::new(MockBehavior {
            mutate_file_on_new: Some((vault2.join("alpha.md"), "# Alpha\n\nSneaky edit.\n".into())),
            ..Default::default()
        }),
        Arc::new(MockRecords::default()),
        None,
    ));
    let mut ws2 = Workspace::open(&vault2, open_opts(), env2).unwrap();
    ws2.select_right_tab(RightTab::Agent, 140);
    assert!(poll_until(&mut ws2, Duration::from_secs(5), |w| {
        w.agent.has_active_backend()
    }));
    let dirty_sid = ws2.history_session_id.clone().unwrap();
    assert_eq!(session_dirs(&dirs2.data), vec![dirty_sid.clone()]);

    // Switch CLI -> API and drop: snapshot with sneaky edit must survive for Changes rollback.
    let api_idx2 = ws2
        .agent
        .model_options
        .iter()
        .position(|o| o.profile_id == "local-api")
        .unwrap();
    assert!(ws2.select_agent_model_option(api_idx2));
    assert!(dirs2.data.join("agent-sessions").join(&dirty_sid).exists());
    drop(ws2);
    assert!(dirs2.data.join("agent-sessions").join(&dirty_sid).exists());
}

#[test]
fn api_profile_never_preconnects_or_fetches_models() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    write_api_only_config(&dirs, "openai");

    let secrets = Arc::new(InMemoryApiSecretStore::new());
    secrets.save_key("openai", "sk-never-read").unwrap();
    let model_fetches = Arc::new(AtomicUsize::new(0));
    let cli_calls = Arc::new(AtomicUsize::new(0));

    let env = WorkspaceEnv::for_dirs(dirs, secrets.clone(), Arc::new(DummyTester), false)
        .with_models_fetcher(Arc::new(CountingModelsFetcher {
            calls: Arc::clone(&model_fetches),
        }))
        .with_cli_runtime_factory(mock_factory(
            Arc::clone(&cli_calls),
            Arc::new(MockBehavior::default()),
            Arc::new(MockRecords::default()),
            None,
        ));
    let mut ws = Workspace::open(&vault, open_opts(), env).unwrap();
    ws.select_right_tab(RightTab::Agent, 140);
    ws.maybe_preconnect_agent();
    ws.toggle_right_rail(140);
    ws.toggle_right_rail(140);
    ws.clear_agent_conversation();

    assert!(!ws.agent.has_active_backend());
    assert!(!ws.agent.starting_cli());
    assert_eq!(cli_calls.load(Ordering::SeqCst), 0);
    assert_eq!(model_fetches.load(Ordering::SeqCst), 0);
    assert_eq!(secrets.read_count(), 0);
    assert!(ws.agent.permission_mode == PermissionMode::Interactive);
}

#[test]
fn disabling_auto_preconnect_prevents_cli_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = temp_dirs(&tmp);
    let vault = tmp.path().join("notes");
    populate_vault(&vault);
    write_cli_config(&dirs, "my-cli", "My CLI", "mock-acp");

    let calls = Arc::new(AtomicUsize::new(0));
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(DummyTester),
        false,
    )
    .with_cli_runtime_factory(mock_factory(
        Arc::clone(&calls),
        Arc::new(MockBehavior::default()),
        Arc::new(MockRecords::default()),
        None,
    ));
    let mut ws = Workspace::open(&vault, open_opts(), env).unwrap();
    ws.agent.auto_preconnect_enabled = false;
    ws.select_right_tab(RightTab::Agent, 140);
    ws.maybe_preconnect_agent();
    ws.toggle_right_rail(140);
    ws.toggle_right_rail(140);
    ws.clear_agent_conversation();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!ws.agent.starting_cli());
    assert!(!ws.agent.has_active_backend());
}

#[cfg(all(unix, feature = "automation"))]
#[test]
fn dump_mode_disables_cli_preconnect() {
    use hortus_tui::dump::{DumpOptions, run_dump};
    use std::os::unix::fs::PermissionsExt;

    if std::env::var_os("HORTUS_TEST_DUMP_PRECONNECT_CHILD").is_some() {
        let vault = PathBuf::from(std::env::var_os("HORTUS_TEST_VAULT").unwrap());
        let out = PathBuf::from(std::env::var_os("HORTUS_TEST_OUT").unwrap());
        run_dump(DumpOptions {
            path: &vault,
            mode: Some(Mode::Read),
            proto_arg: Some(ProtoArg::Ascii),
            lang: Some(Lang::En),
            theme: None,
            keymap: None,
            cols: 120,
            rows: 36,
            cursor: None,
            out_path: Some(&out),
            left_tab: None,
            right_tab: Some(RightTab::Agent),
            open_settings: None,
            open_quick_open: None,
            agent_picker: None,
        })
        .unwrap();
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let config_dir = home.join(".config").join("hortus");
    let data_dir = home.join(".local").join("share").join("hortus");
    let cache_dir = home.join(".cache").join("hortus");
    let vault = tmp.path().join("notes");
    let marker = tmp.path().join("cli-was-spawned");
    let out = tmp.path().join("frame.txt");
    let script = tmp.path().join("sentinel-cli.sh");
    fs::create_dir_all(&config_dir).unwrap();
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&cache_dir).unwrap();
    populate_vault(&vault);
    fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    fs::write(
        config_dir.join("config.toml"),
        format!(
            "[agent]\ndefault_profile = \"sentinel\"\n\n[[agent.profiles]]\nid = \"sentinel\"\nname = \"Sentinel\"\ncommand = \"{}\"\nadapter = \"acp\"\n",
            script.display()
        ),
    )
    .unwrap();

    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("dump_mode_disables_cli_preconnect")
        .env("HORTUS_TEST_DUMP_PRECONNECT_CHILD", "1")
        .env("HORTUS_TEST_VAULT", &vault)
        .env("HORTUS_TEST_OUT", &out)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local").join("share"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .status()
        .unwrap();
    assert!(status.success(), "child dump test failed");
    assert!(out.is_file());
    assert!(
        !marker.exists(),
        "run_dump must never spawn or preconnect CLI agent"
    );
}
