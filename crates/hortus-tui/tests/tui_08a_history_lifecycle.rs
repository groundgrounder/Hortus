// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Integration tests for lazy async cancellable history snapshots, background `Changes`,
//! startup `recover()`, `/clear` consistency, and default `Outline` right tab.

mod common;

use common::{WorkspaceHarness, open_ws_options, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_config::{InMemoryApiSecretStore, Store};
use hortus_history::{HistoryStore, SessionRecord, SessionState};
use hortus_tui::doc::Mode;
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::{LiveApiConnectionTester, RightTab, Workspace, WorkspaceEnv};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn count_sessions(data_dir: &Path) -> usize {
    let dir = data_dir.join("agent-sessions");
    if !dir.is_dir() {
        return 0;
    }
    fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .count()
}

fn spawn_single_sse_server(reply: &str) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let body = format!(
        "data: {{\"choices\":[{{\"delta\":{{\"content\":{reply:?}}},\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n"
    );
    let handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    (port, handle)
}

#[test]
fn thousand_file_vault_opens_fast_with_zero_sessions_and_outline_default() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    for i in 0..1050 {
        fs::write(
            vault.join(format!("note_{i:04}.md")),
            format!("# Note {i}\n\nbody {i}\n"),
        )
        .unwrap();
    }

    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let t0 = Instant::now();
    let mut ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    let _ = h.frame_text();
    let elapsed = t0.elapsed();

    assert!(
        elapsed < Duration::from_millis(500),
        "1050-file open + first frame took {elapsed:?}"
    );
    assert_eq!(h.ws.right_tab, RightTab::Outline);
    assert!(h.ws.history_session_id.is_none());
    assert_eq!(count_sessions(&dirs.data), 0);

    // Editing one char, saving, and quitting still creates zero sessions.
    h.ws.active_session_mut().insert_text("!");
    h.ws.save_active_tab().unwrap();
    assert_eq!(count_sessions(&dirs.data), 0);
    ws = h.ws;
    drop(ws);
    assert_eq!(count_sessions(&dirs.data), 0);
}

#[test]
fn startup_recovers_stale_preparing_session_in_background() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Alpha\n").unwrap();

    let stale_id = "11111111-2222-4333-8444-555555555555";
    let sessions_dir = dirs.data.join("agent-sessions");
    let stale_dir = sessions_dir.join(stale_id);
    fs::create_dir_all(stale_dir.join("snapshot")).unwrap();
    let record = SessionRecord {
        format: 1,
        id: stale_id.into(),
        vault: fs::canonicalize(&vault)
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        created_at_ms: 1_700_000_000_000,
        started_at_ms: None,
        ended_at_ms: None,
        state: SessionState::Preparing,
        snapshot: "snapshot".into(),
        stats: None,
        exit_code: None,
        error: None,
        adapter: None,
        external_session_id: None,
        profile_id: None,
        title: None,
        updated_at_ms: None,
    };
    fs::write(
        stale_dir.join("session.json"),
        serde_json::to_vec_pretty(&record).unwrap(),
    )
    .unwrap();

    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let _ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();

    let store = HistoryStore::new(&dirs.data);
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if store.record(stale_id).unwrap().state == SessionState::Failed {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let recovered = store.record(stale_id).unwrap();
    assert_eq!(recovered.state, SessionState::Failed);
    assert_eq!(
        recovered.error.as_deref(),
        Some("history.incomplete_session")
    );
}

#[test]
fn agent_preflight_skips_snapshot_then_async_snapshot_dispatches_and_cancels() {
    // 1. Missing API key fails preflight without creating any snapshot.
    let tmp1 = tempfile::tempdir().unwrap();
    let dirs1 = test_dirs(&tmp1);
    let vault1 = tmp1.path().join("notes");
    fs::create_dir_all(&vault1).unwrap();
    fs::write(vault1.join("a.md"), "# Note\n").unwrap();
    let env1 = WorkspaceEnv::for_dirs(
        dirs1.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws1 = Workspace::open(
        &vault1,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env1,
    )
    .unwrap();
    assert!(!ws1.send_agent_message("no key".into()));
    assert!(ws1.history_session_id.is_none());
    assert!(!ws1.history_snapshot_pending());
    assert_eq!(count_sessions(&dirs1.data), 0);

    // 2. Valid mock API backend queues async snapshot, then dispatches turn automatically.
    let (port, srv) = spawn_single_sse_server("async reply ok");
    let tmp2 = tempfile::tempdir().unwrap();
    let dirs2 = test_dirs(&tmp2);
    let vault2 = tmp2.path().join("notes");
    fs::create_dir_all(&vault2).unwrap();
    fs::write(vault2.join("a.md"), "# Note\n").unwrap();
    let _store = Store::open(dirs2.clone()).unwrap();
    fs::write(
        dirs2.config.join("config.toml"),
        format!(
            "[agent]\ndefault_profile = \"local\"\n\n[[agent.api_profiles]]\nid = \"local\"\nname = \"Local\"\nformat = \"openai\"\nbase_url = \"http://127.0.0.1:{port}/v1\"\nmodel = \"m\"\n"
        ),
    )
    .unwrap();
    let secrets = Arc::new(InMemoryApiSecretStore::new());
    hortus_config::ApiSecretStore::save_key(&*secrets, "local", "sk-test-async-999").unwrap();
    let env2 = WorkspaceEnv::for_dirs(
        dirs2.clone(),
        secrets,
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws2 = Workspace::open(
        &vault2,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env2,
    )
    .unwrap();
    ws2.agent.draft.set("hello async");
    assert!(ws2.send_agent_message("hello async".into()));
    assert!(ws2.history_snapshot_pending());
    // Draft remains preserved until dispatch completes.
    assert_eq!(ws2.agent.draft.as_str(), "hello async");
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline
        && (ws2.history_snapshot_pending() || ws2.agent.active_turn.is_some())
    {
        ws2.poll_agent_events();
        thread::sleep(Duration::from_millis(10));
    }
    let _ = srv.join();
    assert!(ws2.history_session_id.is_some());
    assert!(ws2.agent.draft.is_empty());
    assert!(
        ws2.agent
            .messages
            .iter()
            .any(|m| m.text.contains("async reply ok")),
        "expected async reply: {:?}",
        ws2.agent.messages
    );

    // 3. Ctrl+C cancels in-flight snapshot and preserves user draft without leaking Ready session.
    let tmp3 = tempfile::tempdir().unwrap();
    let dirs3 = test_dirs(&tmp3);
    let vault3 = tmp3.path().join("notes");
    fs::create_dir_all(&vault3).unwrap();
    for i in 0..400 {
        fs::write(vault3.join(format!("f_{i:03}.md")), format!("body {i}\n")).unwrap();
    }
    let _store3 = Store::open(dirs3.clone()).unwrap();
    fs::write(
        dirs3.config.join("config.toml"),
        "[agent]\ndefault_profile = \"local\"\n\n[[agent.api_profiles]]\nid = \"local\"\nname = \"Local\"\nformat = \"openai\"\nbase_url = \"http://127.0.0.1:9/v1\"\nmodel = \"m\"\n",
    )
    .unwrap();
    let env3 = WorkspaceEnv::for_dirs(
        dirs3.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let mut ws3 = Workspace::open(
        &vault3,
        open_ws_options(Some(Mode::Read), ProtoArg::Ascii, Lang::En),
        env3,
    )
    .unwrap();
    ws3.select_right_tab(RightTab::Agent, 120);
    ws3.agent.draft.set("keep my draft");
    let mut h = WorkspaceHarness::new(ws3, 120, 36);
    h.frame();
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert!(h.ws.history_snapshot_pending());
    h.press(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(!h.ws.history_snapshot_pending());
    assert_eq!(h.ws.agent.draft.as_str(), "keep my draft");
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusSnapshotCancelled))
    );
    drop(h);
    let hs3 = HistoryStore::new(&dirs3.data);
    let leaked_ready = hs3
        .list(None)
        .unwrap()
        .into_iter()
        .filter(|r| r.state == SessionState::Ready)
        .count();
    assert_eq!(leaked_ready, 0, "cancelled snapshot leaked Ready session");
}

#[test]
fn clear_and_changes_tab_stay_consistent_without_orphan_ready_session() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("notes");
    fs::create_dir_all(&vault).unwrap();
    let note = vault.join("a.md");
    fs::write(&note, "# Alpha\n").unwrap();

    let env = WorkspaceEnv::for_dirs(
        dirs.clone(),
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
    );
    let ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, 120, 36);
    h.ws.select_right_tab(RightTab::Changes, 120);
    let idle_frame = h.frame_text();
    assert!(
        idle_frame.contains(tr(Lang::En, Key::ChangesIdleHint)),
        "expected idle hint in Changes tab:\n{idle_frame}"
    );
    assert!(h.ws.history_session_id.is_none());

    // Pressing Enter in Changes tab explicitly starts background snapshot tracking.
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && h.ws.history_snapshot_pending() {
        h.ws.poll_history_events();
        thread::sleep(Duration::from_millis(10));
    }
    assert!(h.ws.history_session_id.is_some());

    fs::write(&note, "# Alpha\n\nchanged\n").unwrap();
    h.ws.refresh_changes_async();
    common::wait_for_changes_ready(&mut h.ws);
    assert_eq!(h.ws.changes.len(), 1);

    // /clear cancels pending work, clears changes + session id, and removes unused Ready session.
    h.ws.clear_agent_conversation();
    assert!(h.ws.history_session_id.is_none());
    assert!(h.ws.changes.is_empty());
    assert!(!h.ws.restore_change(0));
    assert_eq!(count_sessions(&dirs.data), 0);
}
