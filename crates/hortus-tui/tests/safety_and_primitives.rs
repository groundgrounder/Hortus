mod common;

use common::{WorkspaceHarness, assert_clean_snapshot, open_ws_options, test_dirs};
use crossterm::event::{KeyCode, KeyModifiers};
use hortus_agent::ApprovalId;
use hortus_agent::api::{ApiCancellation, ApiConnectionConfig, ApiError};
use hortus_config::{
    API_KEYS_FILE_NAME, ApiSecretStore, FileApiSecretStore, InMemoryApiSecretStore,
};
use hortus_history::review::ChangeKind;
use hortus_tui::doc::Mode;
use hortus_tui::i18n::{Key, Lang, tr};
use hortus_tui::tty::ProtoArg;
use hortus_tui::workspace::agent::{
    AgentApprovalState, AgentMessage, AgentPicker, ApiModelsFetcher, ConfiguredProfile, EffortLevel,
};
use hortus_tui::workspace::{
    ApiConnectionTester, LeftTab, LiveApiConnectionTester, RightTab, SettingsTab, Workspace,
    WorkspaceEnv,
};
use std::fs;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

struct BlockingTester {
    started_tx: Mutex<Option<mpsc::Sender<()>>>,
    release_rx: Mutex<Option<mpsc::Receiver<()>>>,
}

impl ApiConnectionTester for BlockingTester {
    fn test_connection(
        &self,
        _connection: ApiConnectionConfig,
        _model: String,
        cancel: ApiCancellation,
    ) -> Result<usize, ApiError> {
        if let Some(tx) = self.started_tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
        let rx = self.release_rx.lock().unwrap().take();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if cancel.is_cancelled() {
                return Err(ApiError::Cancelled);
            }
            if let Some(ref rx) = rx
                && rx.try_recv().is_ok()
            {
                return Ok(3);
            }
            thread::sleep(Duration::from_millis(5));
        }
        Err(ApiError::Timeout)
    }
}

fn populate_multi_vault(root: &std::path::Path) {
    fs::create_dir_all(root).unwrap();
    fs::write(
        root.join("alpha.md"),
        "# Alpha\n\nneedle_hit_token\n\n```mermaid\nflowchart LR\n  A --> B\n```\n",
    )
    .unwrap();
    for i in 1..=10 {
        fs::write(
            root.join(format!("note_{i:02}.md")),
            format!("# Note {i:02}\n\nneedle_hit_token [[alpha]]\n"),
        )
        .unwrap();
    }
}

fn open_ws(
    root: &std::path::Path,
    dirs: hortus_config::Directories,
    secret_store: Arc<dyn ApiSecretStore>,
    tester: Arc<dyn ApiConnectionTester>,
    create_snapshot: bool,
    lang: Lang,
) -> Workspace {
    let env = WorkspaceEnv::for_dirs(dirs, secret_store, tester, create_snapshot);
    Workspace::open(
        root,
        open_ws_options(Some(Mode::Edit), ProtoArg::Ascii, lang),
        env,
    )
    .unwrap()
}

#[test]
fn settings_esc_rolls_back_draft_without_saving_to_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    populate_multi_vault(&vault);
    let dirs = test_dirs(&tmp);
    let secrets = Arc::new(FileApiSecretStore::new(dirs.data.join(API_KEYS_FILE_NAME)));
    secrets.save_key("anthropic", "sk-original-key").unwrap();

    let ws = open_ws(
        &vault,
        dirs.clone(),
        secrets.clone(),
        Arc::new(LiveApiConnectionTester),
        false,
        Lang::Zh,
    );
    let mut h = WorkspaceHarness::new(ws, 120, 32);
    h.ws.open_settings(SettingsTab::Agent);
    h.ws.select_settings_profile(0);
    h.frame();

    // Edit API key, type new value, then press Esc -> must roll back without saving.
    h.ws.settings.selected_row = 2;
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.ws.settings.api_key_draft.move_home();
    h.press(KeyCode::Char('X'), KeyModifiers::NONE);
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h.ws.settings.editing_field, None);
    assert_eq!(h.ws.settings.api_key_draft.as_str(), "sk-original-key");
    assert_eq!(
        secrets.read_key("anthropic").unwrap().as_deref(),
        Some("sk-original-key")
    );

    // Edit base_url, paste newline-bearing URL, press Esc -> rollback; press Enter -> save & sync.
    let orig_url = h.ws.settings.base_url_draft.as_str().to_owned();
    h.ws.settings.selected_row = 1;
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.press(KeyCode::Char('u'), KeyModifiers::CONTROL);
    h.ws.settings
        .base_url_draft
        .insert_str("https://draft.example\r\n/v1");
    assert_eq!(
        h.ws.settings.base_url_draft.as_str(),
        "https://draft.example/v1"
    );
    h.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(h.ws.settings.base_url_draft.as_str(), orig_url);

    h.press(KeyCode::Enter, KeyModifiers::NONE);
    h.press(KeyCode::Char('u'), KeyModifiers::CONTROL);
    h.ws.settings
        .base_url_draft
        .insert_str("https://synced.example/v1");
    h.press(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(h.ws.settings.editing_field, None);

    // B7: save_settings_base_url immediately updates ws.agent.profiles.
    let synced = h.ws.agent.profiles.iter().find_map(|p| match p {
        ConfiguredProfile::Api(api) if api.id == "anthropic" => Some(api.base_url.as_str()),
        _ => None,
    });
    assert_eq!(synced, Some("https://synced.example/v1"));
}

#[test]
fn selectable_lists_scroll_search_backlinks_and_changes_into_viewport() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    populate_multi_vault(&vault);
    let dirs = test_dirs(&tmp);
    let mut ws = open_ws(
        &vault,
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
        Lang::Zh,
    );
    common::wait_for_snapshot_ready(&mut ws);
    // Modify all 10 notes so Changes rail exceeds a short viewport height.
    for i in 1..=10 {
        let p = vault.join(format!("note_{i:02}.md"));
        let mut s = fs::read_to_string(&p).unwrap();
        s.push_str(&format!("added line {i:02}\n"));
        fs::write(&p, s).unwrap();
    }
    ws.refresh_changes();

    let mut h = WorkspaceHarness::new(ws, 120, 14);
    h.ws.select_left_tab(LeftTab::Search, 120);
    h.ws.search_query.set("needle_hit_token");
    h.ws.update_search_hits();
    h.frame();
    assert!(h.ws.search_hits.len() >= 10);
    for _ in 0..9 {
        h.press(KeyCode::Down, KeyModifiers::NONE);
    }
    let selected_hit = h.ws.search_hits[h.ws.left_selected].path.clone();
    let search_txt = h.frame_text();
    assert!(
        search_txt.contains(&selected_hit),
        "selected search hit {selected_hit} must stay visible:\n{search_txt}"
    );

    h.ws.select_right_tab(RightTab::Backlinks, 120);
    for _ in 0..9 {
        h.press(KeyCode::Down, KeyModifiers::NONE);
    }
    let bl = h.ws.backlinks();
    let selected_bl = bl[h.ws.right_selected].source.clone();
    let bl_txt = h.frame_text();
    assert!(
        bl_txt.contains(&selected_bl),
        "selected backlink {selected_bl} must stay visible:\n{bl_txt}"
    );

    h.ws.select_right_tab(RightTab::Changes, 120);
    for _ in 0..9 {
        h.press(KeyCode::Down, KeyModifiers::NONE);
    }
    let selected_chg = h.ws.changes[h.ws.right_selected]
        .entry
        .display_path()
        .to_owned();
    let chg_txt = h.frame_text();
    assert!(
        chg_txt.contains(&selected_chg),
        "selected change {selected_chg} must stay visible:\n{chg_txt}"
    );
}

#[test]
fn dirty_restore_and_quit_confirm_invalidate_after_further_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    let note = vault.join("alpha.md");
    fs::write(&note, "# Alpha\n\nbase\n").unwrap();
    let dirs = test_dirs(&tmp);
    let mut ws = open_ws(
        &vault,
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        true,
        Lang::Zh,
    );
    common::wait_for_snapshot_ready(&mut ws);
    fs::write(&note, "# Alpha\n\ndisk_change\n").unwrap();
    let mut h = WorkspaceHarness::new(ws, 120, 30);
    h.ws.refresh_changes();
    let chg_idx =
        h.ws.changes
            .iter()
            .position(|c| c.entry.change == ChangeKind::Modified)
            .expect("modified entry");

    // Make alpha.md dirty in memory.
    h.ws.active_session_mut().insert_text("draft_1");
    assert!(h.ws.active_session().dirty);

    // W1: first restore intercepts and preserves dirty edits.
    assert!(!h.ws.restore_change(chg_idx));
    assert!(h.ws.active_session().text().contains("draft_1"));
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::Zh, Key::StatusRestoreDirtyPrompt))
    );
    // Further editing invalidates previous confirmation snapshot.
    h.ws.active_session_mut().insert_text("_2");
    assert!(!h.ws.restore_change(chg_idx));
    // Second restore with matching snapshot executes cleanly and keeps tabs non-empty.
    assert!(h.ws.restore_change(chg_idx));
    assert!(!h.ws.tabs.is_empty());
    assert_eq!(fs::read_to_string(&note).unwrap(), "# Alpha\n\nbase\n");

    // W2: Ctrl+Q requires matching dirty snapshot; Ctrl+C never quits and hints Ctrl+Q.
    h.ws.active_session_mut().insert_text("unsaved_exit");
    h.frame();
    assert!(!h.press_quit(KeyCode::Char('q'), KeyModifiers::CONTROL));
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::Zh, Key::StatusQuitDirtyPrompt))
    );
    // Edit invalidates old quit confirmation.
    h.ws.active_session_mut().insert_text("_more");
    assert!(!h.press_quit(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(
        h.ws.toast.as_deref(),
        Some(tr(Lang::Zh, Key::StatusPressCtrlQToQuit))
    );
    // First Ctrl+Q after Ctrl+C prompts again; repeating with unchanged snapshot exits.
    assert!(!h.press_quit(KeyCode::Char('q'), KeyModifiers::CONTROL));
    assert!(h.press_quit(KeyCode::Char('q'), KeyModifiers::CONTROL));
}

#[test]
fn rollback_rejects_tmpdir_and_cache_inside_vault_without_leftovers() {
    const ROOT_ENV: &str = "HORTUS_ROLLBACK_TEST_ROOT";
    if let Some(root_str) = std::env::var_os(ROOT_ENV) {
        let root = std::path::PathBuf::from(root_str);
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let note = vault.join("alpha.md");
        fs::write(&note, "# Alpha\n\nv1\n").unwrap();
        let inside_tmp = std::path::PathBuf::from(std::env::var_os("TMPDIR").unwrap());
        let inside_cache = vault.join("cache_inside");
        fs::create_dir_all(&inside_tmp).unwrap();
        fs::create_dir_all(&inside_cache).unwrap();

        let dirs = hortus_config::Directories {
            config: root.join("config"),
            cache: root.join("cache"),
            data: root.join("data"),
        };
        let mut ws = open_ws(
            &vault,
            dirs,
            Arc::new(InMemoryApiSecretStore::new()),
            Arc::new(LiveApiConnectionTester),
            true,
            Lang::Zh,
        );
        common::wait_for_snapshot_ready(&mut ws);
        ws.cache_dir = Some(inside_cache);
        fs::write(&note, "# Alpha\n\nv2\n").unwrap();
        ws.refresh_changes();
        assert!(!ws.changes.is_empty());

        let vault_parent = vault.parent().unwrap().to_path_buf();
        let parent_before: std::collections::BTreeSet<_> = fs::read_dir(&vault_parent)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        let restored = ws.restore_change(0);

        assert!(
            restored,
            "rollback must fall back to same-volume vault parent when TMPDIR and cache are inside vault: {:?}",
            ws.toast
        );
        assert_eq!(fs::read_to_string(&note).unwrap(), "# Alpha\n\nv1\n");
        assert_eq!(fs::read_dir(&inside_tmp).unwrap().count(), 0);
        assert_eq!(fs::read_dir(vault.join("cache_inside")).unwrap().count(), 0);
        let parent_after: std::collections::BTreeSet<_> = fs::read_dir(&vault_parent)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(parent_before, parent_after);
        return;
    }

    // Isolate TMPDIR mutation in a child process so sibling tests never see an in-vault TMPDIR.
    let tmp = tempfile::tempdir().unwrap();
    let inside_tmp = tmp.path().join("vault/tmp_inside");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("rollback_rejects_tmpdir_and_cache_inside_vault_without_leftovers")
        .env(ROOT_ENV, tmp.path())
        .env("TMPDIR", &inside_tmp)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn async_connection_test_does_not_block_or_overwrite_saved_key() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    populate_multi_vault(&vault);
    let dirs = test_dirs(&tmp);
    let secrets = Arc::new(FileApiSecretStore::new(dirs.data.join(API_KEYS_FILE_NAME)));
    secrets.save_key("anthropic", "sk-persisted-key").unwrap();

    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let tester = Arc::new(BlockingTester {
        started_tx: Mutex::new(Some(started_tx)),
        release_rx: Mutex::new(Some(release_rx)),
    });
    let ws = open_ws(&vault, dirs, secrets.clone(), tester, false, Lang::Zh);
    let mut h = WorkspaceHarness::new(ws, 120, 32);
    h.ws.open_settings(SettingsTab::Agent);
    h.ws.select_settings_profile(0);
    h.ws.settings.api_key_draft.set("sk-unsaved-draft-key");
    h.frame();

    h.ws.test_settings_connection();
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(h.ws.settings.is_testing_connection());
    // Keys remain responsive while worker blocks.
    h.press(KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(
        secrets.read_key("anthropic").unwrap().as_deref(),
        Some("sk-persisted-key"),
        "connection test must never overwrite persisted api-keys.json"
    );

    release_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while h.ws.settings.is_testing_connection() && Instant::now() < deadline {
        h.ws.poll_settings_connection();
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!h.ws.settings.is_testing_connection());
    assert_eq!(
        h.ws.settings.feedback.as_deref(),
        Some("连接正常 · 3 个模型")
    );
}

#[test]
fn disconnected_model_refresh_and_cross_profile_switch_and_mouse_controls() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    populate_multi_vault(&vault);
    let dirs = test_dirs(&tmp);
    let ws = open_ws(
        &vault,
        dirs,
        Arc::new(InMemoryApiSecretStore::new()),
        Arc::new(LiveApiConnectionTester),
        false,
        Lang::En,
    );
    let mut h = WorkspaceHarness::new(ws, 140, 40);

    // W4: panicking models fetcher drops sender -> TryRecvError::Disconnected resets refreshing_models.
    struct PanickingFetcher;
    impl ApiModelsFetcher for PanickingFetcher {
        fn fetch_models(
            &self,
            _connection: ApiConnectionConfig,
            _cancel: ApiCancellation,
        ) -> Result<Vec<String>, ApiError> {
            panic!("simulated refresh worker crash");
        }
    }
    h.ws.models_fetcher = Arc::new(PanickingFetcher);
    h.ws.secret_store.save_key("anthropic", "sk-dummy").unwrap();
    assert!(h.ws.refresh_agent_models());
    assert!(h.ws.agent.refreshing_models);
    let deadline = Instant::now() + Duration::from_secs(2);
    while h.ws.agent.refreshing_models && Instant::now() < deadline {
        h.ws.poll_agent_events();
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!h.ws.agent.refreshing_models);

    // I1: English Agent rail shows `Effort: High` with ASCII colon.
    h.ws.select_right_tab(RightTab::Agent, 140);
    h.ws.agent.effort = EffortLevel::High;
    let agent_en = h.frame_text();
    assert!(agent_en.contains("Effort: High"), "{agent_en}");
    assert!(!agent_en.contains("Effort："), "{agent_en}");

    // Effort picker `Hide`/`收起` button closes picker on click.
    let eff_rect = h.last_overlay.agent_effort_trigger.expect("effort trigger");
    h.click_rect(eff_rect);
    h.frame();
    assert_eq!(h.ws.agent.picker, Some(AgentPicker::Effort));
    let collapse = h
        .last_overlay
        .agent_effort_collapse_trigger
        .expect("effort collapse trigger");
    h.click_rect(collapse);
    assert_eq!(h.ws.agent.picker, None);

    // Quick Open `Close Esc` button closes modal on click.
    h.ws.open_quick_open("alpha");
    h.frame();
    let qo_close = h
        .last_overlay
        .quick_open_close_trigger
        .expect("quick open close trigger");
    h.click_rect(qo_close);
    assert!(!h.ws.quick_open.open);

    // Diagram Viewer ZoomIn/ZoomOut/Close buttons work via mouse.
    h.ws.open_diagram_viewer(0, "flowchart LR\n  A --> B".into());
    h.frame();
    let zi = h
        .last_overlay
        .diagram_viewer_controls
        .iter()
        .find(|(_, c)| *c == hortus_tui::render::DiagramViewerClick::ZoomIn)
        .unwrap()
        .0;
    h.click_rect(zi);
    assert!(h.ws.diagram_viewer.zoom > 1.0);
    h.frame();
    let zo = h
        .last_overlay
        .diagram_viewer_controls
        .iter()
        .find(|(_, c)| *c == hortus_tui::render::DiagramViewerClick::ZoomOut)
        .unwrap()
        .0;
    h.click_rect(zo);
    assert!((h.ws.diagram_viewer.zoom - 1.0).abs() < 0.01);
    let cl = h
        .last_overlay
        .diagram_viewer_controls
        .iter()
        .find(|(_, c)| *c == hortus_tui::render::DiagramViewerClick::Close)
        .unwrap()
        .0;
    h.click_rect(cl);
    assert!(!h.ws.diagram_viewer.open);

    // W6: cross-profile switch clears active_turn & pending_approval.
    h.ws.agent.active_turn = Some(hortus_agent::TurnId(42));
    h.ws.agent.pending_approval = Some(AgentApprovalState {
        id: ApprovalId(7),
        title: "write_note".into(),
        selected: 0,
    });
    let other_idx =
        h.ws.agent
            .model_options
            .iter()
            .position(|o| o.profile_id != h.ws.agent.selected_profile_id)
            .expect("second profile option");
    assert!(h.ws.select_agent_model_option(other_idx));
    assert!(h.ws.agent.active_turn.is_none());
    assert!(h.ws.agent.pending_approval.is_none());

    assert_clean_snapshot(&agent_en, "agent-en", "sk-unused");
}

#[test]
fn transcript_redacts_secret_across_all_four_finish_paths() {
    fn accept_once(listener: &std::net::TcpListener) -> Option<std::net::TcpStream> {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_millis(800);
        while Instant::now() < deadline {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    return Some(stream);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => return None,
            }
        }
        None
    }

    fn spawn_sse_server(body: String) -> (u16, thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            use std::io::{Read, Write};
            if let Some(mut stream) = accept_once(&listener) {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        (port, handle)
    }

    fn spawn_error_server(secret: String) -> (u16, thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = format!("{{\"error\":{{\"message\":\"bad key {secret}\"}}}}");
        let handle = thread::spawn(move || {
            use std::io::{Read, Write};
            if let Some(mut stream) = accept_once(&listener) {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        (port, handle)
    }

    let sse_for = |secret: &str| {
        format!(
            "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"m1\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[],\"model\":\"claude-sonnet-4-6\"}}}}\n\n\
event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"text\",\"text\":\"\"}}}}\n\n\
event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"leaked {secret}\"}}}}\n\n\
event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n\
event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"end_turn\"}}}}\n\n\
event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
        )
    };

    let setup_ws = |secret: &str, port: u16| {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        populate_multi_vault(&vault);
        let dirs = test_dirs(&tmp);
        let mut ws = open_ws(
            &vault,
            dirs,
            Arc::new(InMemoryApiSecretStore::new()),
            Arc::new(LiveApiConnectionTester),
            true,
            Lang::En,
        );
        ws.secret_store.save_key("anthropic", secret).unwrap();
        ws.open_settings(SettingsTab::Agent);
        ws.select_settings_profile(0);
        ws.settings
            .base_url_draft
            .set(format!("http://127.0.0.1:{port}/v1"));
        assert!(ws.save_settings_base_url());
        ws.settings.open = false;
        (tmp, ws)
    };

    // Path 1: turn_finished via poll_agent_events.
    let s1 = "sk-redact-path-1-finished";
    let (p1, srv1) = spawn_sse_server(sse_for(s1));
    let (t1, mut ws1) = setup_ws(s1, p1);
    let sid1 = common::wait_for_snapshot_ready(&mut ws1);
    let store1 = hortus_history::HistoryStore::new(test_dirs(&t1).data);
    assert!(ws1.send_agent_message("path 1".into()));
    let deadline = Instant::now() + Duration::from_secs(3);
    while ws1.agent.active_turn.is_some() && Instant::now() < deadline {
        ws1.poll_agent_events();
        thread::sleep(Duration::from_millis(10));
    }
    let _ = srv1.join();
    let tr1 = store1.load_transcript(&sid1).unwrap().unwrap();
    assert!(
        !tr1.contains(s1) && tr1.contains("<redacted>"),
        "path 1: {tr1}"
    );

    // Path 2: cross-profile switch (`select_agent_model_option`).
    let s2 = "sk-redact-path-2-switch";
    let (p2, srv2) = spawn_sse_server(sse_for(s2));
    let (t2, mut ws2) = setup_ws(s2, p2);
    // Add a second configured profile so cross-profile switching has a target without synthetic presets.
    let store2_cfg = hortus_config::Store {
        directories: test_dirs(&t2),
    };
    store2_cfg
        .update_api_agent_profile_base_url(&hortus_config::ApiAgentProfile {
            id: "openai".into(),
            name: "OpenAI".into(),
            format: "openai".into(),
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-5.2".into(),
            proxy: None,
            reasoning_effort: None,
            temperature: None,
            max_tokens: None,
            max_steps: None,
        })
        .unwrap();
    ws2.reload_settings_profiles();
    let sid2 = common::wait_for_snapshot_ready(&mut ws2);
    let store2 = hortus_history::HistoryStore::new(test_dirs(&t2).data);
    assert!(ws2.send_agent_message("path 2".into()));
    ws2.agent
        .messages
        .push(AgentMessage::user(format!("echo {s2}")));
    ws2.agent.history_turn_running = true;
    let other_idx = ws2
        .agent
        .model_options
        .iter()
        .position(|o| o.profile_id != "anthropic")
        .unwrap();
    assert!(ws2.select_agent_model_option(other_idx));
    let _ = srv2.join();
    let tr2 = store2.load_transcript(&sid2).unwrap().unwrap();
    assert!(
        !tr2.contains(s2) && tr2.contains("<redacted>"),
        "path 2: {tr2}"
    );

    // Path 3: error/exited response.
    let s3 = "sk-redact-path-3-error";
    let (p3, srv3) = spawn_error_server(s3.into());
    let (t3, mut ws3) = setup_ws(s3, p3);
    let sid3 = common::wait_for_snapshot_ready(&mut ws3);
    let store3 = hortus_history::HistoryStore::new(test_dirs(&t3).data);
    assert!(ws3.send_agent_message("path 3".into()));
    ws3.agent
        .messages
        .push(AgentMessage::user(format!("err {s3}")));
    let deadline = Instant::now() + Duration::from_secs(3);
    while ws3.agent.active_turn.is_some() && Instant::now() < deadline {
        ws3.poll_agent_events();
        thread::sleep(Duration::from_millis(10));
    }
    let _ = srv3.join();
    let tr3 = store3.load_transcript(&sid3).unwrap().unwrap();
    assert!(
        !tr3.contains(s3) && tr3.contains("<redacted>"),
        "path 3: {tr3}"
    );

    // Path 4: Workspace Drop while turn is still active.
    let s4 = "sk-redact-path-4-drop";
    let (p4, srv4) = spawn_sse_server(sse_for(s4));
    let (t4, mut ws4) = setup_ws(s4, p4);
    let sid4 = common::wait_for_snapshot_ready(&mut ws4);
    let store4 = hortus_history::HistoryStore::new(test_dirs(&t4).data);
    assert!(ws4.send_agent_message("path 4".into()));
    ws4.agent
        .messages
        .push(AgentMessage::user(format!("drop {s4}")));
    ws4.agent.history_turn_running = true;
    drop(ws4);
    let _ = srv4.join();
    let tr4 = store4.load_transcript(&sid4).unwrap().unwrap();
    assert!(
        !tr4.contains(s4) && tr4.contains("<redacted>"),
        "path 4: {tr4}"
    );
}
