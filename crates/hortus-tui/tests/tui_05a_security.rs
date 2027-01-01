// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Regression tests for CLI permission restart, `O_NOFOLLOW` note I/O, full vault isolation,
//! same-volume rollback fallback, force save, and local-endpoint auth alignment.

mod common;

use common::{WorkspaceHarness, open_ws_options, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_agent::{
    AgentRuntime, ExitOutcome, PermissionMode, RuntimeResult, SessionConfig, Timeouts, Transport,
    TransportEvent,
};
use hortus_config::{Directories, InMemoryApiSecretStore, Store};
use hortus_tui::doc::{DocSession, Mode};
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::{
    Keymap, LiveApiConnectionTester, RightTab, SettingsTab, TabKind, Workspace, WorkspaceEnv,
    make_rollback_temp,
};
use hortus_vault::PLAIN_TEXT_MAX_BYTES;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct RecordingCodexTransport {
    inbound: mpsc::Receiver<TransportEvent>,
    inject: mpsc::Sender<TransportEvent>,
    next_turn: u64,
}

impl Transport for RecordingCodexTransport {
    fn send(&mut self, frame: Vec<u8>) -> RuntimeResult<()> {
        let msg: Value = serde_json::from_slice(&frame).unwrap();
        let method = msg["method"].as_str().unwrap_or_default();
        let id = msg["id"].clone();
        match method {
            "initialize" => {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"userAgent": "mock-codex"}
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
            }
            "thread/start" => {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"thread": {"id": "codex-perm-test"}}
                });
                let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
            }
            "turn/start" => {
                self.next_turn += 1;
                let tid = format!("turn-{}", self.next_turn);
                let reply = json!({
                    "id": id,
                    "result": {"turn": {"id": tid, "status": "inProgress"}}
                });
                let done = json!({
                    "method": "turn/completed",
                    "params": {
                        "threadId": "codex-perm-test",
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
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for: {msg}");
}

fn snapshot_tree(root: &Path) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            out.insert(rel);
            if path.is_dir() && !path.is_symlink() {
                stack.push(path);
            }
        }
    }
    out
}

#[test]
fn cli_permission_switch_in_and_out_of_readonly_closes_backend_and_restarts() {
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

    let seen_modes = Arc::new(Mutex::new(Vec::new()));
    let modes_ref = Arc::clone(&seen_modes);
    let factory: Arc<dyn Fn() -> AgentRuntime + Send + Sync> = Arc::new(move || {
        let modes = Arc::clone(&modes_ref);
        AgentRuntime::with_transport_factory(move |cfg: &SessionConfig| {
            modes.lock().unwrap().push(cfg.permission_mode);
            let (tx, rx) = mpsc::channel();
            Ok(Box::new(RecordingCodexTransport {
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

    ws.set_agent_permission_mode(PermissionMode::AutoApprove);
    assert!(ws.send_agent_message("first".into()));
    poll_until(&mut ws, "first turn completes", |w| {
        w.agent.active_turn.is_none() && !w.agent.starting_cli()
    });
    assert!(ws.agent.has_active_backend());
    assert_eq!(
        *seen_modes.lock().unwrap(),
        vec![PermissionMode::AutoApprove]
    );

    // Switching AutoApprove -> ReadOnly must immediately drop the live CLI backend.
    ws.set_agent_permission_mode(PermissionMode::ReadOnly);
    assert!(!ws.agent.has_active_backend());

    // Next turn restarts CLI subprocess with ReadOnly.
    assert!(
        ws.send_agent_message("second".into()),
        "second send failed: {:?}",
        ws.toast
    );
    poll_until(&mut ws, "second turn completes", |w| {
        w.agent.active_turn.is_none() && !w.agent.starting_cli()
    });
    assert!(ws.agent.has_active_backend());
    assert_eq!(
        *seen_modes.lock().unwrap(),
        vec![PermissionMode::AutoApprove, PermissionMode::ReadOnly]
    );

    // Switching ReadOnly -> AutoApprove also closes the old ReadOnly backend immediately.
    ws.set_agent_permission_mode(PermissionMode::AutoApprove);
    assert!(!ws.agent.has_active_backend());
    assert!(ws.send_agent_message("third".into()));
    poll_until(&mut ws, "third turn completes", |w| {
        w.agent.active_turn.is_none() && !w.agent.starting_cli()
    });
    assert_eq!(
        *seen_modes.lock().unwrap(),
        vec![
            PermissionMode::AutoApprove,
            PermissionMode::ReadOnly,
            PermissionMode::AutoApprove
        ]
    );
}

#[cfg(unix)]
#[test]
fn folder_note_io_enforces_note_path_nofollow_size_cap_and_closes_dangling_clean_tabs() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.md"), "TOP_SECRET").unwrap();
    fs::write(vault.join("a.md"), "# Alpha\n").unwrap();
    fs::write(vault.join("b.md"), "# Beta\n").unwrap();
    symlink(&outside, vault.join("linkdir")).unwrap();
    symlink(outside.join("secret.md"), vault.join("leaf.md")).unwrap();

    let huge = vec![b'x'; PLAIN_TEXT_MAX_BYTES as usize + 1];
    fs::write(vault.join("huge.md"), huge).unwrap();

    assert!(DocSession::open_folder_file(&vault, "../outside/secret.md", Mode::Edit).is_err());
    assert!(DocSession::open_folder_file(&vault, "linkdir/secret.md", Mode::Edit).is_err());
    assert!(DocSession::open_folder_file(&vault, "leaf.md", Mode::Edit).is_err());
    assert!(DocSession::open_folder_file(&vault, "huge.md", Mode::Edit).is_err());

    let dirs = test_dirs(&tmp);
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
    ws.open_note_tab("a.md", None).unwrap();
    ws.open_note_tab("b.md", None).unwrap();

    // Make b.md dirty and replace both a.md (clean -> symlink) and b.md (dirty -> symlink).
    ws.active_session_mut().doc.replace(0, 0, "LOCAL ").unwrap();
    ws.active_session_mut().dirty = true;
    fs::remove_file(vault.join("a.md")).unwrap();
    symlink(outside.join("secret.md"), vault.join("a.md")).unwrap();
    fs::remove_file(vault.join("b.md")).unwrap();
    symlink(outside.join("secret.md"), vault.join("b.md")).unwrap();

    ws.sync_after_agent_fs_change();
    assert!(
        ws.tabs
            .iter()
            .all(|t| !matches!(&t.kind, TabKind::VaultNote { rel_path } if rel_path == "a.md")),
        "clean symlinked tab must be closed"
    );
    let b_tab = ws
        .tabs
        .iter()
        .find(|t| matches!(&t.kind, TabKind::VaultNote { rel_path } if rel_path == "b.md"))
        .expect("dirty tab must stay open");
    assert!(b_tab.session.text().starts_with("LOCAL "));
    assert!(!b_tab.session.text().contains("TOP_SECRET"));
    assert!(b_tab.session.baseline.is_none());

    // Saving a symlink-replaced note must fail cleanly.
    let save_res = ws.save_active_tab_force();
    assert!(save_res.is_err());
    assert_eq!(
        fs::read_to_string(outside.join("secret.md")).unwrap(),
        "TOP_SECRET"
    );

    // Deleting the sole clean tab falls back to an empty folder session.
    let sole_vault = tmp.path().join("sole");
    fs::create_dir_all(&sole_vault).unwrap();
    fs::write(sole_vault.join("only.md"), "# Only\n").unwrap();
    let sole_env = WorkspaceEnv::for_dirs(
        Directories {
            config: tmp.path().join("sole-cfg"),
            cache: tmp.path().join("sole-cache"),
            data: tmp.path().join("sole-data"),
        },
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let mut sole_ws = Workspace::open(
        &sole_vault,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        sole_env,
    )
    .unwrap();
    fs::remove_file(sole_vault.join("only.md")).unwrap();
    sole_ws.reload_after_external_editor(true);
    assert_eq!(sole_ws.tabs.len(), 1);
    assert_eq!(sole_ws.tabs[0].display_name, "");
    assert_eq!(sole_ws.tabs[0].session.text().as_ref(), "");
}

#[test]
fn state_cache_and_data_dirs_inside_vault_never_create_entries_in_vault() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Note\n").unwrap();
    let before = snapshot_tree(&vault);

    let dirs = Directories {
        config: vault.join(".config/hortus"),
        cache: vault.join(".cache/hortus"),
        data: vault.join(".data/hortus"),
    };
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
    assert!(ws.config_vault_isolated);
    assert!(ws.config_store.is_none());
    assert!(ws.history_store.is_none());
    assert_eq!(ws.history_note, Some(Key::StatusHistorySkippedVault));

    ws.open_settings(SettingsTab::Appearance);
    ws.apply_language(Lang::Zh);
    ws.apply_theme_slug("gruvbox_dark_medium");
    ws.apply_default_mode(Mode::Edit);
    assert_eq!(
        ws.settings.feedback.as_deref(),
        Some(tr(Lang::Zh, Key::StatusHistorySkippedVault))
    );

    assert!(ws.open_config_toml_tab().is_err());
    assert_eq!(
        ws.toast.as_deref(),
        Some(tr(Lang::Zh, Key::StatusHistorySkippedVault))
    );
    assert!(ws.open_custom_theme_tab().is_err());
    assert_eq!(
        ws.toast.as_deref(),
        Some(tr(Lang::Zh, Key::StatusHistorySkippedVault))
    );

    ws.open_settings(SettingsTab::Agent);
    ws.settings.api_key_draft.set("sk-memory-only");
    assert!(ws.save_settings_api_key());
    let _ = ws.refresh_agent_models();
    ws.select_right_tab(RightTab::Changes, 120);
    let _ = ws.restore_change(0);

    // Rollback temp must still reject inside-vault cache_dir and fall back outside vault.
    let rb = make_rollback_temp(&vault, Some(&vault.join(".cache/hortus"))).unwrap();
    assert!(!rb.path().starts_with(&vault));
    drop(rb);

    let after = snapshot_tree(&vault);
    assert_eq!(
        before,
        after,
        "vault gained state entries: {:?}",
        after.difference(&before).collect::<Vec<_>>()
    );
}

#[test]
fn rollback_falls_back_to_vault_parent_when_tmp_and_cache_are_unusable() {
    const CHILD_ENV: &str = "HORTUS_TUI_05A_ROLLBACK_CHILD";
    const ROOT_ENV: &str = "HORTUS_TUI_05A_TEST_ROOT";
    if let Some(root_str) = std::env::var_os(ROOT_ENV) {
        let _ = std::env::var_os(CHILD_ENV);
        let root = PathBuf::from(root_str);
        let parent = root.join("holder");
        let vault = parent.join("vault");
        let data = root.join("data");
        fs::create_dir_all(&vault).unwrap();
        let note = vault.join("a.md");
        fs::write(&note, "v1\n").unwrap();

        let store = hortus_history::HistoryStore::new(data.clone());
        let vault_canon = fs::canonicalize(&vault).unwrap();
        let rec = store.begin(&vault_canon, None).unwrap();
        fs::write(&note, "v2\n").unwrap();

        let dirs = Directories {
            config: root.join("cfg"),
            cache: PathBuf::from(std::env::var_os("HORTUS_CACHE_DIR").unwrap()),
            data,
        };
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
        ws.history_session_id = Some(rec.id);
        ws.refresh_changes();
        assert_eq!(ws.changes.len(), 1);
        let before_parent: BTreeSet<_> = fs::read_dir(&parent)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(ws.restore_change(0), "restore failed: {:?}", ws.toast);
        assert_eq!(fs::read_to_string(&note).unwrap(), "v1\n");
        let after_parent: BTreeSet<_> = fs::read_dir(&parent)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            before_parent, after_parent,
            "rollback leaked temp dir in vault parent"
        );
        return;
    }

    // Isolate TMPDIR / HORTUS_CACHE_DIR mutations in a clean child process.
    let tmp = tempfile::tempdir().unwrap();
    let blocker = tmp.path().join("not-a-dir");
    fs::write(&blocker, "file").unwrap();
    let child_root = tmp.path().join("child");
    fs::create_dir_all(&child_root).unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("rollback_falls_back_to_vault_parent_when_tmp_and_cache_are_unusable")
        .env(CHILD_ENV, "1")
        .env(ROOT_ENV, &child_root)
        .env("TMPDIR", &blocker)
        .env("HORTUS_CACHE_DIR", &blocker)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn force_save_requires_consecutive_ctrl_s_and_supports_vim_bang_write() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    let note = vault.join("a.md");
    fs::write(&note, "initial\n").unwrap();

    let env = WorkspaceEnv::for_dirs(
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
    );
    let ws = Workspace::open(
        &vault,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, Lang::En),
        env,
    )
    .unwrap();
    let mut h = WorkspaceHarness::new(ws, 120, 32);
    h.frame();

    // Edit in memory, then mutate on disk.
    h.ws.active_session_mut()
        .doc
        .replace(0, 0, "MINE ")
        .unwrap();
    h.ws.active_session_mut().dirty = true;
    fs::write(&note, "EXTERNAL\n").unwrap();

    // First Ctrl+S warns and keeps buffer dirty without overwriting disk.
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusConflictForcePrompt))
    );
    assert!(h.ws.active_session().dirty);
    assert_eq!(fs::read_to_string(&note).unwrap(), "EXTERNAL\n");

    // An unrelated key clears pending_force_save.
    h.press(KeyCode::Right, KeyModifiers::NONE);
    assert!(h.ws.pending_force_save.is_none());
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(h.ws.active_session().dirty);
    assert_eq!(fs::read_to_string(&note).unwrap(), "EXTERNAL\n");

    // Second consecutive Ctrl+S force-saves and updates baseline.
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(!h.ws.active_session().dirty);
    assert_eq!(fs::read_to_string(&note).unwrap(), "MINE initial\n");
    assert!(h.ws.pending_force_save.is_none());

    // Missing file on disk: first Ctrl+S prompts, second recreates.
    h.ws.active_session_mut().doc.replace(0, 0, "NEW ").unwrap();
    h.ws.active_session_mut().dirty = true;
    fs::remove_file(&note).unwrap();
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::En, Key::StatusMissingForcePrompt))
    );
    assert!(!note.exists());
    h.press(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(note.exists());
    assert!(!h.ws.active_session().dirty);
    assert_eq!(fs::read_to_string(&note).unwrap(), "NEW MINE initial\n");

    // Vim :w rejects conflict; :w! force-saves and clears dirty.
    h.ws.keymap = Keymap::Vim;
    h.ws.vim.reset_for_keymap(Keymap::Vim);
    h.ws.active_session_mut().doc.replace(0, 0, "VIM ").unwrap();
    h.ws.active_session_mut().dirty = true;
    fs::write(&note, "DISK_CONFLICT\n").unwrap();

    h.press(KeyCode::Char(':'), KeyModifiers::NONE);
    h.press(KeyCode::Char('w'), KeyModifiers::NONE);
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert!(h.ws.active_session().dirty);
    assert_eq!(fs::read_to_string(&note).unwrap(), "DISK_CONFLICT\n");

    h.press(KeyCode::Char(':'), KeyModifiers::NONE);
    h.press(KeyCode::Char('w'), KeyModifiers::NONE);
    h.press(KeyCode::Char('!'), KeyModifiers::NONE);
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert!(!h.ws.active_session().dirty);
    assert_eq!(fs::read_to_string(&note).unwrap(), "VIM NEW MINE initial\n");
}

#[test]
fn anthropic_local_endpoint_still_requires_api_key_in_tui_preflight() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = test_dirs(&tmp);
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# Note\n").unwrap();
    let _store = Store::open(dirs.clone()).unwrap();
    fs::write(
        dirs.config.join("config.toml"),
        "[agent]\ndefault_profile = \"local-anth\"\n\n[[agent.api_profiles]]\nid = \"local-anth\"\nname = \"Local Anth\"\nformat = \"anthropic\"\nbase_url = \"http://127.0.0.1:8080/v1\"\nmodel = \"claude-sonnet-4-6\"\n",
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
    assert!(!ws.send_agent_message("hi".into()));
    assert_eq!(
        ws.toast.as_deref(),
        Some(tr(Lang::En, Key::AgentMissingApiKey))
    );
    assert!(!ws.refresh_agent_models());
    assert_eq!(
        ws.toast.as_deref(),
        Some(tr(Lang::En, Key::AgentMissingApiKey))
    );
}
