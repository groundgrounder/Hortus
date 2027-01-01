// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Targeted regression tests for standalone upgrade identity, vault root identity,
//! state subpath isolation, 4 MiB save symmetry, cancellable CLI permission negotiation,
//! hot-reload endpoint fingerprinting, cross-profile secret redaction, model refresh
//! generation checks, Ready snapshot ownership, UndoStack accounting, and ImageRegistry limits.

mod common;

use common::{WorkspaceHarness, open_ws_options, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_agent::api::{ApiCancellation, ApiConnectionConfig, ApiError};
use hortus_agent::{
    AgentEvent, AgentRuntime, ExitOutcome, PermissionMode, RuntimeResult, SessionConfig, Timeouts,
    Transport, TransportEvent, TurnId, TurnStatus,
};
use hortus_config::{ApiSecretStore, InMemoryApiSecretStore, Store};
use hortus_history::{HistoryStore, SessionState};
use hortus_tui::doc::undo::{UndoGroupKind, UndoSnapshot, UndoStack};
use hortus_tui::doc::{DocSession, Mode, SaveError, SessionScope, SourcePos, WrapAffinity};
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::tty::{AssetKind, FrameImageRef, ImageAssetKey, ImageRegistry, Proto, ProtoArg};
use hortus_tui::workspace::agent::{ApiModelsFetcher, apply_cli_event};
use hortus_tui::workspace::{LiveApiConnectionTester, TabKind, Workspace, WorkspaceEnv};
use hortus_vault::PLAIN_TEXT_MAX_BYTES;
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

fn line_bytes(v: Value) -> Vec<u8> {
    let mut b = serde_json::to_vec(&v).unwrap();
    b.push(b'\n');
    b
}

fn poll_until(ws: &mut Workspace, msg: &str, pred: impl Fn(&Workspace) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        ws.poll_agent_events();
        if pred(ws) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for: {msg}");
}

fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut content_len = None;
    let mut header_end = None;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none()
                    && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let headers = String::from_utf8_lossy(&buf[..pos]);
                    for line in headers.lines() {
                        if let Some(rest) =
                            line.to_ascii_lowercase().strip_prefix("content-length:")
                        {
                            content_len = rest.trim().parse::<usize>().ok();
                        }
                    }
                }
                if let Some(he) = header_end {
                    let needed = he + content_len.unwrap_or(0);
                    if buf.len() >= needed {
                        break;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => break,
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn spawn_recording_openai_server(
    label: &'static str,
) -> (u16, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let bodies_ref = Arc::clone(&bodies);
    let stop_at = Instant::now() + Duration::from_secs(10);
    let handle = thread::spawn(move || {
        while Instant::now() < stop_at {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let req = read_http_request(&mut stream);
                    let body = req.split_once("\r\n\r\n").map_or("", |(_, b)| b).to_owned();
                    bodies_ref.lock().unwrap().push(body);
                    let sse = format!(
                        "data: {{\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"from-{label}\"}},\"finish_reason\":null}}]}}\n\n\
                         data: {{\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n\
                         data: [DONE]\n\n"
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                        sse.len(),
                        sse
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    (port, bodies, handle)
}

#[test]
fn standalone_upgrade_preserves_config_tab_and_never_overwrites_note() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let note_dir = tmp.path().join("notes");
    fs::create_dir_all(&note_dir).unwrap();
    let note_path = note_dir.join("a.md");
    fs::write(&note_path, "# Original note\n").unwrap();

    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let ws = Workspace::open(
        &note_path,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();

    // Open config.toml via Quick Open and activate it.
    h.press(KeyCode::Char('p'), KeyModifiers::CONTROL);
    h.type_str(">config.toml");
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert!(matches!(
        h.ws.active_tab_ref().kind,
        TabKind::ConfigToml { .. }
    ));

    // Edit config tab and simulate external change to trigger force-save path on double Ctrl+S.
    h.type_str("# cfg-edit\n");
    let cfg_path = dirs.config.join("config.toml");
    let mut cfg_on_disk = fs::read_to_string(&cfg_path).unwrap();
    cfg_on_disk.push_str("# external\n");
    fs::write(&cfg_path, cfg_on_disk).unwrap();

    // Trigger upgrade while config.toml is active.
    h.press(KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert!(h.ws.is_folder());
    assert!(
        matches!(h.ws.tabs[0].kind, TabKind::VaultNote { ref rel_path } if rel_path == "a.md"),
        "standalone note tab must upgrade to VaultNote"
    );
    assert!(
        matches!(h.ws.tabs[0].session.scope, SessionScope::Folder { .. }),
        "upgraded note session must be Folder scope"
    );
    assert!(
        matches!(h.ws.active_tab_ref().kind, TabKind::ConfigToml { .. }),
        "config.toml tab must keep ConfigToml identity"
    );
    assert!(
        matches!(h.ws.active_session().scope, SessionScope::Standalone { .. }),
        "config.toml session must keep Standalone scope"
    );

    // Double Ctrl+S force-saves config.toml, never a.md.
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(fs::read_to_string(&note_path).unwrap(), "# Original note\n");
    assert!(
        fs::read_to_string(&cfg_path)
            .unwrap()
            .contains("# cfg-edit")
    );
}

#[test]
fn save_rejects_mismatched_scope_and_tab_kind() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    let note_a = vault.join("a.md");
    let note_b = vault.join("b.md");
    fs::write(&note_a, "alpha\n").unwrap();
    fs::write(&note_b, "beta\n").unwrap();

    let mut session = DocSession::open_standalone(&note_a, Some(Mode::Source)).unwrap();
    session.open_path = Some(note_b.clone());
    assert!(matches!(session.save(), Err(SaveError::Io(_))));
    assert!(matches!(session.save_force(), Err(SaveError::Io(_))));
    assert_eq!(fs::read_to_string(&note_b).unwrap(), "beta\n");

    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    ws.tabs[0].kind = TabKind::ConfigToml { path: note_b };
    assert!(matches!(ws.save_active_tab(), Err(SaveError::Io(_))));
    assert!(matches!(ws.save_active_tab_force(), Err(SaveError::Io(_))));
}

#[cfg(unix)]
#[test]
fn vault_root_swap_and_symlink_note_block_io_and_external_editor() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("vault");
    let moved = tmp.path().join("vault_moved");
    let outside = tmp.path().join("outside");
    let bin_dir = tmp.path().join("bin");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();
    fs::write(vault.join("a.md"), "inside\n").unwrap();
    fs::write(vault.join("b.md"), "clean-b\n").unwrap();
    fs::write(outside.join("a.md"), "EXTERNAL\n").unwrap();
    fs::write(outside.join("b.md"), "EXTERNAL-B\n").unwrap();

    let fake_ed = bin_dir.join("nvim");
    fs::write(&fake_ed, "#!/bin/sh\nexit 0\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&fake_ed, fs::Permissions::from_mode(0o755)).unwrap();

    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();

    // Replace clean b.md with a symlink pointing outside the vault.
    ws.open_note_tab("b.md", None).unwrap();
    fs::remove_file(vault.join("b.md")).unwrap();
    std::os::unix::fs::symlink(outside.join("b.md"), vault.join("b.md")).unwrap();
    assert!(!ws.queue_external_editor_with_env(Some(fake_ed.to_str().unwrap()), None, None));
    assert!(ws.pending_external_editor.is_none());
    assert_eq!(
        ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusExternalNoFile))
    );

    // Swap the entire vault root directory for a symlink pointing to `outside`.
    ws.switch_tab(0);
    fs::rename(&vault, &moved).unwrap();
    std::os::unix::fs::symlink(&outside, &vault).unwrap();
    assert!(ws.active_session_mut().reload_from_disk().is_err());
    assert_eq!(ws.active_session().text().as_ref(), "inside\n");
    ws.active_session_mut().insert_text("edited ");
    assert!(ws.save_active_tab().is_err());
    assert!(ws.save_active_tab_force().is_err());
    assert_eq!(
        fs::read_to_string(outside.join("a.md")).unwrap(),
        "EXTERNAL\n"
    );
    assert!(!ws.queue_external_editor_with_env(Some(fake_ed.to_str().unwrap()), None, None));
    assert!(ws.pending_external_editor.is_none());

    // Standalone file swapped with symlink must also reject external editor queue.
    let solo_file = tmp.path().join("solo.md");
    fs::write(&solo_file, "solo\n").unwrap();
    let solo_env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut solo_ws = Workspace::open(
        &solo_file,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        solo_env,
    )
    .unwrap();
    fs::remove_file(&solo_file).unwrap();
    std::os::unix::fs::symlink(outside.join("a.md"), &solo_file).unwrap();
    assert!(!solo_ws.queue_external_editor_with_env(Some(fake_ed.to_str().unwrap()), None, None));
    assert!(solo_ws.pending_external_editor.is_none());
}

#[cfg(unix)]
#[test]
fn state_subpath_symlinks_and_agent_sessions_vault_are_isolated() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&dirs.config).unwrap();
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();

    // Case 1: `config_dir/themes` symlinked into vault BEFORE open.
    std::os::unix::fs::symlink(&vault, dirs.config.join("themes")).unwrap();
    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    assert!(ws.config_vault_isolated);
    assert!(ws.open_custom_theme_tab().is_err());
    assert!(!vault.join("custom.toml").exists());

    // Case 2: `config_dir/themes` symlinked into vault AFTER open.
    let tmp2 = tempfile::tempdir().unwrap();
    let dirs2 = test_dirs(&tmp2);
    let vault2 = tmp2.path().join("vault");
    fs::create_dir_all(&dirs2.config).unwrap();
    fs::create_dir_all(&vault2).unwrap();
    fs::write(vault2.join("a.md"), "# Note\n").unwrap();
    let env2 = WorkspaceEnv::for_dirs(
        dirs2.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut ws2 = Workspace::open(
        &vault2,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env2,
    )
    .unwrap();
    assert!(!ws2.config_vault_isolated);
    std::os::unix::fs::symlink(&vault2, dirs2.config.join("themes")).unwrap();
    assert!(ws2.open_custom_theme_tab().is_err());
    assert!(!vault2.join("custom.toml").exists());

    // Case 3: `data/agent-sessions` (and child dir) opened as vault must not chmod 0755 -> 0700.
    let tmp3 = tempfile::tempdir().unwrap();
    let dirs3 = test_dirs(&tmp3);
    let sessions = dirs3.data.join("agent-sessions");
    let nested = sessions.join("sub");
    fs::create_dir_all(&nested).unwrap();
    fs::write(sessions.join("a.md"), "# Note\n").unwrap();
    fs::set_permissions(&sessions, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&nested, fs::Permissions::from_mode(0o755)).unwrap();

    for target in [&sessions, &nested] {
        let env3 = WorkspaceEnv::for_dirs(
            dirs3.clone(),
            Arc::new(InMemoryApiSecretStore::new()),
            Arc::new(LiveApiConnectionTester),
            true,
        );
        let ws3 = Workspace::open(
            target,
            open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
            env3,
        )
        .unwrap();
        assert!(ws3.history_store.is_none());
        assert_eq!(ws3.history_note, Some(Key::StatusHistorySkippedVault));
        drop(ws3);
        assert_eq!(
            fs::metadata(&sessions).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::metadata(&nested).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}

#[test]
fn four_mib_save_symmetry_and_oversized_first_note_fallback() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let note = tmp.path().join("small.md");
    fs::write(&note, "12345678").unwrap();

    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open(
        &note,
        open_ws_options(Some(Mode::Source), ProtoArg::Ascii, Lang::Zh),
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.frame();
    let payload = "a".repeat(PLAIN_TEXT_MAX_BYTES as usize);
    assert!(h.ws.active_session_mut().replace_doc_byte_range_atomic(
        0,
        0,
        &payload,
        SourcePos {
            line: 0,
            byte_col: 0
        },
    ));
    let expected_len = payload.len() + 8;
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    let toast = h.ws.toast.as_deref().unwrap_or("");
    assert_eq!(toast, tr(Lang::Zh, Key::StatusFileTooLarge));
    assert!(toast.contains("4 MB") && !toast.contains("MiB"), "{toast}");
    assert_eq!(fs::read(&note).unwrap().len(), 8);
    assert_eq!(h.ws.active_session().text().len(), expected_len);
    assert!(h.ws.active_session().undo.undo_len() > 0);
    assert!(h.ws.active_session_mut().undo());
    assert_eq!(h.ws.active_session().text().as_ref(), "12345678");

    // Folder whose first note exceeds 4 MiB falls through to next valid note.
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(
        vault.join("01_huge.md"),
        vec![b'x'; PLAIN_TEXT_MAX_BYTES as usize + 1],
    )
    .unwrap();
    fs::write(vault.join("02_good.md"), "# Good\n").unwrap();
    let env2 = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws2 = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env2,
    )
    .unwrap();
    assert_eq!(ws2.active_tab_ref().display_name, "02_good.md");
    assert_eq!(
        ws2.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusFileTooLarge))
    );

    // Folder with ONLY an oversized note falls back to empty_folder with warning.
    let vault_only_huge = tmp.path().join("vault_huge");
    fs::create_dir_all(&vault_only_huge).unwrap();
    fs::write(
        vault_only_huge.join("01_huge.md"),
        vec![b'x'; PLAIN_TEXT_MAX_BYTES as usize + 1],
    )
    .unwrap();
    let env3 = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws3 = Workspace::open(
        &vault_only_huge,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env3,
    )
    .unwrap();
    assert!(ws3.active_tab_ref().display_name.is_empty());
    assert_eq!(
        ws3.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusFileTooLarge))
    );
}

struct GatedCodexTransport {
    mode: PermissionMode,
    gate: Arc<AtomicBool>,
    entered: Arc<AtomicBool>,
    turn_modes: Arc<Mutex<Vec<PermissionMode>>>,
    inbound: mpsc::Receiver<TransportEvent>,
    inject: mpsc::Sender<TransportEvent>,
    next_turn: u64,
}

impl Transport for GatedCodexTransport {
    fn send(&mut self, frame: Vec<u8>) -> RuntimeResult<()> {
        let msg: Value = serde_json::from_slice(&frame).unwrap();
        let method = msg["method"].as_str().unwrap_or_default();
        let id = msg["id"].clone();
        match method {
            "initialize" => {
                self.entered.store(true, Ordering::Release);
                if self.gate.load(Ordering::Acquire) {
                    let reply = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {"userAgent": "mock-codex"}
                    });
                    let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
                }
            }
            "thread/start" => {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"thread": {"id": "codex-gated"}}
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
            }
            "turn/start" => {
                self.turn_modes.lock().unwrap().push(self.mode);
                self.next_turn += 1;
                let tid = format!("turn-{}", self.next_turn);
                let reply = json!({
                    "id": id,
                    "result": {"turn": {"id": tid, "status": "inProgress"}}
                });
                let done = json!({
                    "method": "turn/completed",
                    "params": {
                        "threadId": "codex-gated",
                        "turn": {"id": tid, "status": "completed"}
                    }
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(done)));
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

#[test]
fn cli_permission_switch_during_handshake_renegotiates_before_first_turn() {
    for (initial, switched) in [
        (PermissionMode::AutoApprove, PermissionMode::ReadOnly),
        (PermissionMode::ReadOnly, PermissionMode::AutoApprove),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = test_dirs(&tmp);
        let vault = tmp.path().join("notes");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("a.md"), "# Note\n").unwrap();
        let _store = Store::open(dirs.clone()).unwrap();
        fs::write(
            dirs.config.join("config.toml"),
            "[agent]\ndefault_profile = \"cli\"\n\n[[agent.profiles]]\nid = \"cli\"\nname = \"CLI\"\ncommand = \"mock-codex\"\nadapter = \"codex\"\n",
        )
        .unwrap();

        let gate = Arc::new(AtomicBool::new(false));
        let entered = Arc::new(AtomicBool::new(false));
        let turn_modes = Arc::new(Mutex::new(Vec::new()));
        let spawn_count = Arc::new(AtomicUsize::new(0));
        let gate_ref = Arc::clone(&gate);
        let entered_ref = Arc::clone(&entered);
        let turns_ref = Arc::clone(&turn_modes);
        let spawns_ref = Arc::clone(&spawn_count);

        let factory: Arc<dyn Fn() -> AgentRuntime + Send + Sync> = Arc::new(move || {
            let g = Arc::clone(&gate_ref);
            let e = Arc::clone(&entered_ref);
            let tm = Arc::clone(&turns_ref);
            let sc = Arc::clone(&spawns_ref);
            AgentRuntime::with_transport_factory(move |cfg: &SessionConfig| {
                sc.fetch_add(1, Ordering::AcqRel);
                let (tx, rx) = mpsc::channel();
                Ok(Box::new(GatedCodexTransport {
                    mode: cfg.permission_mode,
                    gate: Arc::clone(&g),
                    entered: Arc::clone(&e),
                    turn_modes: Arc::clone(&tm),
                    inbound: rx,
                    inject: tx,
                    next_turn: 0,
                }) as Box<dyn Transport>)
            })
        });
        let env = WorkspaceEnv::for_dirs(
            dirs,
            Arc::new(InMemoryApiSecretStore::new()),
            Arc::new(LiveApiConnectionTester),
            true,
        )
        .with_cli_runtime_factory(factory);
        let mut ws = Workspace::open(
            &vault,
            open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
            env,
        )
        .unwrap();
        common::wait_for_snapshot_ready(&mut ws);

        ws.set_agent_permission_mode(initial);
        assert!(ws.send_agent_message("hello".into()));
        let deadline = Instant::now() + Duration::from_secs(3);
        while !entered.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(entered.load(Ordering::Acquire));

        // Switch permission mid-handshake, then allow the new handshake to reply.
        gate.store(true, Ordering::Release);
        ws.set_agent_permission_mode(switched);
        poll_until(&mut ws, "renegotiated turn finishes", |w| {
            w.agent.active_turn.is_none() && !w.agent.starting_cli()
        });
        assert_eq!(*turn_modes.lock().unwrap(), vec![switched]);
        assert_eq!(spawn_count.load(Ordering::Acquire), 2);
    }
}

#[cfg(unix)]
#[test]
fn slow_cli_handshake_cancel_and_drop_terminate_subprocess() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    let marker_started = tmp.path().join("started");
    let marker_delayed = tmp.path().join("delayed");
    let script = tmp.path().join("slow-cli.sh");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();
    fs::write(
        &script,
        format!(
            "#!/bin/sh\ntouch '{}'\nsleep 0.4\ntouch '{}'\nsleep 5\n",
            marker_started.display(),
            marker_delayed.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let _store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        format!(
            "[agent]\ndefault_profile = \"slow\"\n\n[[agent.profiles]]\nid = \"slow\"\nname = \"Slow\"\ncommand = \"{}\"\nadapter = \"codex\"\n",
            script.display()
        ),
    )
    .unwrap();
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    common::wait_for_snapshot_ready(&mut ws);
    assert!(ws.send_agent_message("slow start".into()));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !marker_started.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(marker_started.exists(), "slow CLI never started");
    assert!(ws.cancel_agent_turn());
    drop(ws);
    thread::sleep(Duration::from_millis(700));
    assert!(
        !marker_delayed.exists(),
        "cancelled CLI child continued executing after cancel and drop"
    );
}

#[test]
fn same_profile_id_hot_reload_and_cross_profile_secret_redaction() {
    let (port_a, bodies_a, srv_a) = spawn_recording_openai_server("A");
    let (port_b, bodies_b, srv_b) = spawn_recording_openai_server("B");
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();
    let _store = Store::open(dirs.clone()).unwrap();

    let cfg_path = dirs.config.join("config.toml");
    let write_cfg = |url_a: String| {
        fs::write(
            &cfg_path,
            format!(
                "[agent]\ndefault_profile = \"local-a\"\n\n\
                 [[agent.api_profiles]]\nid = \"local-a\"\nname = \"Local A\"\nformat = \"openai\"\nbase_url = \"{url_a}\"\nmodel = \"gpt-5-mini\"\n\n\
                 [[agent.api_profiles]]\nid = \"local-b\"\nname = \"Local B\"\nformat = \"openai\"\nbase_url = \"http://127.0.0.1:{port_b}/v1\"\nmodel = \"gpt-5-mini\"\n"
            ),
        )
        .unwrap();
    };
    write_cfg(format!("http://127.0.0.1:{port_a}/v1"));

    let secret_a = "sk-profile-a-super-secret-999999";
    let secrets = Arc::new(InMemoryApiSecretStore::new());
    secrets.save_key("local-a", secret_a).unwrap();
    secrets
        .save_key("local-b", "sk-profile-b-super-secret-888888")
        .unwrap();
    let env = WorkspaceEnv::for_dirs(dirs, secrets, Arc::new(LiveApiConnectionTester), true);
    let mut ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    common::wait_for_snapshot_ready(&mut ws);

    assert!(ws.send_agent_message(format!("leak {secret_a}")));
    poll_until(&mut ws, "turn 1 finishes", |w| {
        w.agent.active_turn.is_none()
    });
    assert_eq!(bodies_a.lock().unwrap().len(), 1);
    assert_eq!(bodies_b.lock().unwrap().len(), 0);

    // Hot-reload SAME profile id `local-a` to point at endpoint B.
    write_cfg(format!("http://127.0.0.1:{port_b}/v1"));
    let _ = ws.reload_config_and_theme(true).unwrap();
    assert!(!ws.agent.has_active_backend());
    assert!(ws.send_agent_message("second turn".into()));
    poll_until(&mut ws, "turn 2 finishes", |w| {
        w.agent.active_turn.is_none()
    });
    assert_eq!(
        bodies_a.lock().unwrap().len(),
        1,
        "old endpoint A received turn 2"
    );
    let b_reqs = bodies_b.lock().unwrap();
    assert_eq!(b_reqs.len(), 1, "new endpoint B did not receive turn 2");
    assert!(
        !b_reqs[0].contains(secret_a),
        "profile A secret leaked to endpoint B: {}",
        b_reqs[0]
    );
    drop(b_reqs);

    let _ = srv_a.join();
    let _ = srv_b.join();
}

#[test]
fn cli_stream_redacts_overlapping_secrets_and_masks_prefixes_on_all_finishes() {
    let short_key = "sk-shortkey";
    let long_key = "sk-shortkey-LONGSUFFIX-987654";
    let prefix_key = "sk-prefix-secret-abcdef1234";

    // Overlapping short/long secret split right at the end of `short_key`.
    let mut agent = hortus_tui::workspace::agent::AgentPanelState::default();
    agent.record_secret(short_key);
    agent.record_secret(long_key);
    let turn = TurnId(1);
    apply_cli_event(
        &mut agent,
        AgentEvent::TextDelta {
            turn,
            item: hortus_agent::ItemId(1),
            text: format!("val={short_key}"),
        },
        Lang::En,
    );
    apply_cli_event(
        &mut agent,
        AgentEvent::TextDelta {
            turn,
            item: hortus_agent::ItemId(1),
            text: "-LONGSUFFIX-987654 done".into(),
        },
        Lang::En,
    );
    apply_cli_event(
        &mut agent,
        AgentEvent::TurnFinished {
            turn,
            status: TurnStatus::Completed,
            usage: None,
            resolved_model: None,
        },
        Lang::En,
    );
    let overlap_tr = agent.transcript_json("");
    assert!(!overlap_tr.contains("LONGSUFFIX"), "{overlap_tr}");
    assert!(!overlap_tr.contains(short_key), "{overlap_tr}");
    assert!(overlap_tr.contains("<redacted>"), "{overlap_tr}");

    // >=6-byte prefix masked as `[REDACTED]` on Completed, Cancelled, and Failed.
    for status in [
        TurnStatus::Completed,
        TurnStatus::Cancelled,
        TurnStatus::Failed,
    ] {
        let mut a = hortus_tui::workspace::agent::AgentPanelState::default();
        a.record_secret(prefix_key);
        let t = TurnId(2);
        apply_cli_event(
            &mut a,
            AgentEvent::TextDelta {
                turn: t,
                item: hortus_agent::ItemId(1),
                text: "out=sk-prefix-se".into(),
            },
            Lang::En,
        );
        apply_cli_event(
            &mut a,
            AgentEvent::TurnFinished {
                turn: t,
                status,
                usage: None,
                resolved_model: None,
            },
            Lang::En,
        );
        let tr_json = a.transcript_json("");
        assert!(!tr_json.contains("sk-prefix-se"), "{status:?}: {tr_json}");
        assert!(tr_json.contains("[REDACTED]"), "{status:?}: {tr_json}");
    }

    // Short normal tail text is preserved verbatim.
    let mut normal = hortus_tui::workspace::agent::AgentPanelState::default();
    normal.record_secret(prefix_key);
    let t3 = TurnId(3);
    apply_cli_event(
        &mut normal,
        AgentEvent::TextDelta {
            turn: t3,
            item: hortus_agent::ItemId(1),
            text: "reply ok".into(),
        },
        Lang::En,
    );
    apply_cli_event(
        &mut normal,
        AgentEvent::TurnFinished {
            turn: t3,
            status: TurnStatus::Completed,
            usage: None,
            resolved_model: None,
        },
        Lang::En,
    );
    assert!(normal.transcript_json("").contains("reply ok"));
}

struct GatedModelsFetcher {
    calls: Arc<AtomicUsize>,
    started: mpsc::Sender<()>,
    release: Arc<Mutex<mpsc::Receiver<()>>>,
}

impl ApiModelsFetcher for GatedModelsFetcher {
    fn fetch_models(
        &self,
        _connection: ApiConnectionConfig,
        _cancel: ApiCancellation,
    ) -> Result<Vec<String>, ApiError> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let _ = self.started.send(());
        let _ = self
            .release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(3));
        Ok(vec!["stale-model".into()])
    }
}

#[test]
fn models_refresh_rejects_stale_response_and_skips_cli_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();
    let _store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        "[agent]\ndefault_profile = \"local\"\n\n\
         [[agent.api_profiles]]\nid = \"local\"\nname = \"Local\"\nformat = \"openai\"\nbase_url = \"http://127.0.0.1:9001/v1\"\nmodel = \"m1\"\n\n\
         [[agent.profiles]]\nid = \"cli\"\nname = \"CLI\"\ncommand = \"mock-codex\"\nadapter = \"codex\"\n",
    )
    .unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let fetcher = Arc::new(GatedModelsFetcher {
        calls: Arc::clone(&calls),
        started: started_tx,
        release: Arc::new(Mutex::new(release_rx)),
    });
    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    )
    .with_models_fetcher(fetcher);
    let mut ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    assert!(!ws.agent.has_active_backend());
    assert!(ws.refresh_agent_models());
    started_rx.recv_timeout(Duration::from_secs(3)).unwrap();

    // Mutate same profile's base_url while backend is None.
    ws.open_settings(hortus_tui::workspace::SettingsTab::Agent);
    let idx = ws
        .settings
        .profiles
        .iter()
        .position(|p| p.id == "local")
        .unwrap();
    ws.select_settings_profile(idx);
    ws.settings.base_url_draft.set("http://127.0.0.1:9002/v1");
    assert!(ws.save_settings_base_url());

    // Release stale response and poll; stale result must be discarded.
    let _ = release_tx.send(());
    thread::sleep(Duration::from_millis(50));
    ws.poll_agent_events();
    assert!(!ws.agent.models_refreshed);
    assert!(
        !ws.models_store
            .read_all()
            .unwrap_or_default()
            .contains_key("local")
    );

    // Selecting CLI profile must not trigger models refresh against any API profile.
    ws.agent.selected_profile_id = "cli".into();
    let before = calls.load(Ordering::Acquire);
    assert!(!ws.refresh_agent_models());
    assert_eq!(calls.load(Ordering::Acquire), before);
}

#[test]
fn ready_history_snapshot_ownership_preserves_external_and_cleans_own_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();

    let store = HistoryStore::new(&dirs.data);
    let external = store
        .begin(&fs::canonicalize(&vault).unwrap(), None)
        .unwrap();
    assert_eq!(external.state, SessionState::Ready);

    // Open with `create_history_snapshot = false` and drop -> external Ready must survive.
    let env_reuse = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws_reuse = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env_reuse,
    )
    .unwrap();
    assert_eq!(
        ws_reuse.history_session_id.as_deref(),
        Some(external.id.as_str())
    );
    drop(ws_reuse);
    assert_eq!(
        store.record(&external.id).unwrap().state,
        SessionState::Ready
    );

    // Open with `create_history_snapshot = true`, fail preflight (missing key), drop -> self Ready deleted.
    let tmp2 = tempfile::tempdir().unwrap();
    let dirs2 = test_dirs(&tmp2);
    let vault2 = tmp2.path().join("notes");
    fs::create_dir_all(&vault2).unwrap();
    fs::write(vault2.join("a.md"), "# Note\n").unwrap();
    let env_own = WorkspaceEnv::for_dirs(
        dirs2.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws_own = Workspace::open(
        &vault2,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env_own,
    )
    .unwrap();
    // Preflight missing-key failure must not create any snapshot session.
    assert!(ws_own.history_session_id.is_none());
    assert!(!ws_own.send_agent_message("hello".into()));
    assert!(ws_own.history_session_id.is_none());
    assert!(!ws_own.agent.messages.is_empty());
    // Manually started unused Ready snapshot created by self is deleted on Drop.
    let own_id = common::wait_for_snapshot_ready(&mut ws_own);
    drop(ws_own);
    let store2 = HistoryStore::new(&dirs2.data);
    assert!(store2.record(&own_id).is_err());
}

fn undo_snap(text: Arc<str>) -> UndoSnapshot {
    UndoSnapshot {
        text,
        cursor: SourcePos::default(),
        cursor_affinity: WrapAffinity::Downstream,
        active_table_cell: None,
        pending_table_space: None,
        version_id: 0,
    }
}

#[test]
fn undo_stack_counts_shared_arc_pointers_once_without_drift() {
    let mut stack = UndoStack::with_limits(16, 25);
    let a: Arc<str> = Arc::from("0123456789");
    let b: Arc<str> = Arc::from("abcdefghij");
    let c: Arc<str> = Arc::from("KLMNOPQRST");
    let d: Arc<str> = Arc::from("uvwxyz1234");

    stack.record(
        undo_snap(Arc::clone(&a)),
        undo_snap(Arc::clone(&b)),
        UndoGroupKind::Atomic,
    );
    assert_eq!(stack.retained_bytes(), 20);
    // Max bytes is 25; unique bytes are 30 so oldest entry is evicted only after counting once.
    let mut unbounded = UndoStack::with_limits(16, 100);
    unbounded.record(
        undo_snap(Arc::clone(&a)),
        undo_snap(Arc::clone(&b)),
        UndoGroupKind::Atomic,
    );
    unbounded.record(
        undo_snap(Arc::clone(&b)),
        undo_snap(Arc::clone(&c)),
        UndoGroupKind::Atomic,
    );
    assert_eq!(unbounded.retained_bytes(), 30);

    // Undo/redo keeps unique byte ledger exact.
    assert!(unbounded.pop_undo().is_some());
    assert_eq!(unbounded.retained_bytes(), 30);
    assert!(unbounded.pop_redo().is_some());
    assert_eq!(unbounded.retained_bytes(), 30);
    assert!(unbounded.pop_undo().is_some());
    unbounded.record(
        undo_snap(Arc::clone(&b)),
        undo_snap(Arc::clone(&d)),
        UndoGroupKind::Atomic,
    );
    assert_eq!(unbounded.retained_bytes(), 30);

    // With max_bytes = 25, inserting `(b, c)` evicts `(a, b)` leaving only `{b, c}` (20 bytes).
    stack.record(
        undo_snap(Arc::clone(&b)),
        undo_snap(Arc::clone(&c)),
        UndoGroupKind::Atomic,
    );
    assert_eq!(stack.undo_len(), 1);
    assert_eq!(stack.retained_bytes(), 20);
}

#[test]
fn image_registry_reclaims_single_frame_over_count_and_byte_limits() {
    let mut reg = ImageRegistry::default();
    let mut ids = Vec::new();
    for i in 0..257 {
        ids.push(reg.id_for(ImageAssetKey::new(
            AssetKind::Diagram,
            format!("d{i}"),
            16,
            16,
            100,
            1,
        )));
    }
    let refs: Vec<FrameImageRef<'_>> = ids
        .iter()
        .map(|&image_id| FrameImageRef {
            image_id,
            placement_id: 1,
            cols: 2,
            rows: 1,
            png: b"PNG",
        })
        .collect();
    let mut out1 = Vec::new();
    reg.sync_frame_resources(&refs, Proto::Kitty, &mut out1);
    let mut out2 = Vec::new();
    reg.sync_frame_resources(&[], Proto::Kitty, &mut out2);
    let s2 = String::from_utf8(out2).unwrap();
    assert!(reg.uploaded_count() <= 256);
    assert!(s2.contains(&format!("a=d,d=I,i={}", ids[256])), "{s2}");

    let mut byte_reg = ImageRegistry::new(10, 100);
    let b_ids: Vec<u32> = (0..3)
        .map(|i| {
            byte_reg.id_for(ImageAssetKey::new(
                AssetKind::MathDisplay,
                format!("m{i}"),
                16,
                16,
                100,
                1,
            ))
        })
        .collect();
    let b_refs: Vec<FrameImageRef<'_>> = b_ids
        .iter()
        .map(|&image_id| FrameImageRef {
            image_id,
            placement_id: 1,
            cols: 2,
            rows: 1,
            png: &[0u8; 40],
        })
        .collect();
    let mut b_out1 = Vec::new();
    byte_reg.sync_frame_resources(&b_refs, Proto::Kitty, &mut b_out1);
    let mut b_out2 = Vec::new();
    byte_reg.sync_frame_resources(&[], Proto::Kitty, &mut b_out2);
    let bs2 = String::from_utf8(b_out2).unwrap();
    assert!(byte_reg.uploaded_bytes() <= 100);
    assert!(bs2.contains(&format!("a=d,d=I,i={}", b_ids[2])), "{bs2}");
}
