// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

use super::audit_l17b_lifecycle_tests::pump_until;
use super::l29b_agent_controls_resume_tests::*;
use crate::agent::transcript::AgentPersistenceHandle;
use crate::agent::{AgentPanel, session_controller::PanelSessionPhase as Phase};
use crate::platform::style::run_on_gtk_test_thread;
use hortus_agent::*;
use hortus_ffi::WorkspaceCore;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::sync::Arc;

fn workspace(tmp: &tempfile::TempDir) -> (Arc<WorkspaceCore>, String) {
    let dir = |name: &str| tmp.path().join(name).to_string_lossy().into_owned();
    std::fs::create_dir_all(dir("notes")).unwrap();
    std::fs::write(tmp.path().join("notes/demo.md"), "first").unwrap();
    (
        WorkspaceCore::in_directories_with_data(dir("config"), dir("cache"), dir("data")).unwrap(),
        dir("notes"),
    )
}

fn acp(fail_init: bool) -> (MockTransport, MockPeer) {
    make_mock(MockSpec::Acp {
        session_id: "continuous".into(),
        config_options: sample_acp_config_options(),
        replay_updates: vec![],
        fail_init,
    })
}

fn panel_for(
    core: &Arc<WorkspaceCore>,
    vault: &str,
    factory: Arc<ScriptedRuntimeFactory>,
    codex: bool,
) -> AgentPanel {
    let panel = AgentPanel::new();
    panel.set_auto_preconnect_enabled(false);
    panel.set_runtime_factory(factory);
    panel.set_vault_context(
        core.clone(),
        Some(vault.into()),
        None,
        None,
        BTreeMap::new(),
    );
    panel.set_profiles(
        vec![
            acp_profile("one", "One", "mock"),
            codex_profile("two", "Two"),
        ],
        Some(if codex { "two" } else { "one" }.into()),
    );
    panel
}

#[test]
fn l30c_a1_acp_exit_resumes_without_new_snapshot() {
    run_on_gtk_test_thread("l30c_a1_acp", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let (first, a) = acp(false);
        let (second, b) = acp(false);
        let panel = panel_for(
            &core,
            &vault,
            ScriptedRuntimeFactory::new([first, second]),
            false,
        );
        assert!(panel.submit_prompt_text("start".into()));
        let prompt = a.expect_call("session/prompt");
        a.acp_update(json!({
            "sessionUpdate":"tool_call", "toolCallId":"1", "kind":"read",
            "title":"First", "status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":"first"}}],
            "rawOutput":{"structuredContent":"first","details":{"structuredContent":"additional"}}
        }));
        a.acp_finish(&prompt, "test", 1, 2);
        assert!(pump_until(3000, || panel.phase() == Phase::Ready));
        assert_eq!(panel.tool_cards()[0].output_text(), "first\nadditional");
        a.exit();
        assert!(pump_until(3000, || panel.phase() == Phase::Exited));
        assert!(panel.submit_prompt_text("continue".into()));
        b.expect_call("session/load");
        let prompt = b.expect_call("session/prompt");
        b.acp_tool("1", "Second", "read", "completed", "second");
        b.acp_finish(&prompt, "test", 2, 3);
        assert!(pump_until(3000, || panel.phase() == Phase::Ready));
        panel.flush_persistence_for_test();
        assert_eq!(
            core.list_agent_sessions_full(Some(vault.clone()))
                .unwrap()
                .len(),
            1
        );
        let sessions = core.list_agent_sessions_detail(Some(vault)).unwrap();
        assert_eq!(sessions.len(), 1);
        let raw = core
            .load_agent_transcript(sessions[0].base.id.clone())
            .unwrap()
            .unwrap();
        assert!(raw.contains("First") && raw.contains("Second"));
        panel.teardown();
    });
}

#[test]
fn l30c_a4_stale_generation_does_not_allocate_versions() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, vault) = workspace(&tmp);
    let id = core.begin_agent_session(vault).unwrap().id;
    let h = AgentPersistenceHandle::new();
    h.claim_session(&id, 2);
    h.flush_sync();
    assert_eq!(
        h.save_transcript(core.clone(), id.clone(), 1, "{}".to_owned()),
        0
    );
    assert_eq!(h.save_transcript(core, id, 2, "{}".to_owned()), 1);
}

#[test]
fn l30c_a5_proxy_overrides_are_case_insensitive() {
    let mut profile = acp_profile("one", "One", "mock");
    profile.env.insert("http_proxy".into(), "local".into());
    profile.env_unset.push("https_proxy".into());
    let login = BTreeMap::from([
        ("HTTP_PROXY".into(), "other".into()),
        ("HTTPS_PROXY".into(), "other".into()),
        ("ALL_PROXY".into(), "other".into()),
    ]);
    let process = BTreeMap::from([("all_proxy".into(), "process".into())]);
    let cfg = crate::agent::protocol_bridge::build_session_config_with_proxy_fallback(
        &profile,
        None,
        "/tmp",
        "",
        &login,
        &process,
        "",
        PermissionMode::Interactive,
    )
    .unwrap();
    for key in login.keys() {
        assert!(!cfg.env.contains_key(&OsString::from(key)));
    }
    let process = BTreeMap::from([
        ("HtTp_PrOxY".into(), "inherited".into()),
        ("HTTPS_PROXY".into(), "inherited".into()),
    ]);
    let cfg = crate::agent::protocol_bridge::build_session_config_with_proxy_fallback(
        &profile,
        None,
        "/tmp",
        "",
        &login,
        &process,
        "",
        PermissionMode::Interactive,
    )
    .unwrap();
    for key in process.keys() {
        assert_eq!(cfg.env.get(&OsString::from(key)), Some(&None));
    }
}

use crate::agent::session_controller::live_agent_session_threads;
use crate::agent::transcript::live_agent_persistence_threads;
use crate::i18n::{Key, tr};
use gtk4::prelude::*;
use serde_json::json;
use std::time::{Duration, Instant};

fn codex(fail_init: bool) -> (MockTransport, MockPeer) {
    make_mock(MockSpec::Codex {
        thread_id: "continuity".into(),
        initial_model: "gpt-5.3-codex".into(),
        initial_effort: Some("high".into()),
        models_payload: sample_codex_models_payload(),
        fail_init,
    })
}

fn wait_for(panel: &AgentPanel, phase: Phase) {
    assert!(
        pump_until(4000, || panel.phase() == phase),
        "expected {phase:?}, got {:?}, {:?}",
        panel.phase(),
        panel.last_error()
    );
}

fn draft(panel: &AgentPanel) -> String {
    let buf = panel.input_view().buffer();
    buf.text(&buf.start_iter(), &buf.end_iter(), true)
        .to_string()
}

fn close(panel: &AgentPanel) {
    panel.teardown();
    assert!(pump_until(3000, || live_agent_session_threads() == 0
        && live_agent_persistence_threads() == 0));
}

#[test]
fn l30c_a1_codex_repeated_failure_retry_untitled_and_profile_guard() {
    run_on_gtk_test_thread("l30c_a1_codex", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let id = core.begin_agent_session(vault.clone()).unwrap().id;
        let detail = core
            .bind_agent_session_meta(
                id.clone(),
                "codex".into(),
                "continuity".into(),
                Some("two".into()),
                None,
            )
            .unwrap();
        let (first, a) = codex(false);
        let (second, _b) = codex(true);
        let (third, _c) = codex(true);
        let (fourth, d) = codex(false);
        let factory = ScriptedRuntimeFactory::new([first, second, third, fourth]);
        let panel = panel_for(&core, &vault, factory.clone(), true);
        panel.resume_session(detail.clone());
        a.expect_call("thread/resume");
        wait_for(&panel, Phase::Ready);
        assert!(panel.submit_prompt_text("First title".into()));
        let req = a.expect_call("turn/start");
        a.codex_ack_turn(&req, "t1");
        a.codex_text("t1", "one", "reply");
        a.codex_finish("t1", "completed");
        wait_for(&panel, Phase::Ready);
        a.exit();
        wait_for(&panel, Phase::Exited);
        panel.flush_persistence_for_test();
        let original = core.load_agent_transcript(id.clone()).unwrap().unwrap();
        assert_eq!(
            core.list_agent_sessions_detail(Some(vault.clone()))
                .unwrap()[0]
                .title
                .as_deref(),
            Some("First title")
        );
        panel.input_view().buffer().set_text("next draft");
        panel.submit_from_composer();
        wait_for(&panel, Phase::Failed);
        assert_eq!(draft(&panel), "next draft");
        assert!(panel.retry_connection_button().is_visible());
        panel.retry_connection();
        wait_for(&panel, Phase::Failed);
        assert_eq!(
            core.load_agent_transcript(id.clone()).unwrap().unwrap(),
            original
        );
        panel.submit_from_composer();
        let resume = d.expect_call("thread/resume");
        assert_eq!(resume["params"]["threadId"], "continuity");
        let turn = d.expect_call("turn/start");
        d.codex_ack_turn(&turn, "t2");
        d.codex_finish("t2", "completed");
        wait_for(&panel, Phase::Ready);
        panel.flush_persistence_for_test();
        assert_eq!(core.list_agent_sessions_full(Some(vault)).unwrap().len(), 1);
        let saved = core.load_agent_transcript(id.clone()).unwrap();
        panel.profile_combo().set_selected(0);
        panel.input_view().buffer().set_text("wrong engine");
        panel.submit_from_composer();
        assert_eq!(draft(&panel), "wrong engine");
        assert!(panel.new_session_guidance_visible());
        panel.set_profiles(vec![acp_profile("one", "One", "mock")], None);
        panel.resume_session(detail);
        assert_eq!(
            panel.last_error().as_deref(),
            Some(tr(Key::AgentErrProfileMissing))
        );
        assert_eq!(factory.spawn_count(), 4);
        panel.set_profiles(Vec::new(), None);
        assert_eq!(panel.visible_stack_page(), "chat");
        assert!(panel.new_session_guidance_visible());
        assert_eq!(draft(&panel), "wrong engine");
        panel.flush_persistence_for_test();
        assert_eq!(saved, core.load_agent_transcript(id).unwrap());
        close(&panel);
    });
}

#[test]
fn l30c_a1_terminal_snapshot_stops_submission_and_preserves_draft() {
    run_on_gtk_test_thread("l30c_a1_gate", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let (first, a) = acp(false);
        let factory = ScriptedRuntimeFactory::new([first]);
        let panel = panel_for(&core, &vault, factory.clone(), false);
        assert!(panel.submit_prompt_text("first".into()));
        let req = a.expect_call("session/prompt");
        a.acp_finish(&req, "m", 1, 2);
        wait_for(&panel, Phase::Ready);
        panel.flush_persistence_for_test();
        let detail = core
            .list_agent_sessions_detail(Some(vault.clone()))
            .unwrap()
            .remove(0);
        let id = detail.base.id.clone();
        let original = core.load_agent_transcript(id.clone()).unwrap();
        core.mark_agent_session(id.clone(), "failed".into(), None)
            .unwrap();
        panel.input_view().buffer().set_text("unsent");
        panel.submit_from_composer();
        wait_for(&panel, Phase::Failed);
        assert_eq!(draft(&panel), "unsent");
        assert!(panel.new_session_guidance_visible());
        panel.resume_session(detail);
        wait_for(&panel, Phase::Failed);
        assert!(panel.new_session_guidance_visible());
        assert_eq!(factory.spawn_count(), 1);
        assert_eq!(core.list_agent_sessions_full(Some(vault)).unwrap().len(), 1);
        assert_eq!(core.load_agent_transcript(id).unwrap(), original);
        close(&panel);
    });
}

#[test]
fn l30c_a2_readonly_rebuilds_preconnect_snapshot_and_bound_session() {
    run_on_gtk_test_thread("l30c_a2_readonly", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let (first, a) = codex(false);
        let (second, b) = codex(false);
        let (third, c) = codex(false);
        let factory = ScriptedRuntimeFactory::new([first, second, third]);
        let panel = panel_for(&core, &vault, factory.clone(), true);
        panel.retry_connection();
        a.expect_call("thread/start");
        wait_for(&panel, Phase::Ready);
        panel.set_permission_mode(PermissionMode::ReadOnly);
        assert_eq!(
            b.expect_call("thread/start")["params"]["sandbox"],
            "read-only"
        );
        wait_for(&panel, Phase::Ready);
        assert!(panel.submit_prompt_text("read".into()));
        assert_eq!(panel.phase(), Phase::Snapshotting);
        panel.set_permission_mode(PermissionMode::Interactive);
        let initial = c.expect_call("thread/start");
        assert_ne!(initial["params"]["sandbox"], "read-only");
        let req = c.expect_call("turn/start");
        c.codex_ack_turn(&req, "turn");
        wait_for(&panel, Phase::Running);
        panel.set_permission_mode(PermissionMode::ReadOnly);
        assert_eq!(
            panel.selected_permission_mode(),
            PermissionMode::Interactive
        );
        assert!(panel.error_banner_visible());
        assert!(!panel.profile_combo().is_sensitive());
        panel.profile_combo().set_selected(0);
        assert_eq!(panel.selected_profile_id().as_deref(), Some("two"));
        c.codex_finish("turn", "completed");
        wait_for(&panel, Phase::Ready);
        let (fourth, d) = codex(false);
        factory.push_transport(fourth);
        panel.set_permission_mode(PermissionMode::ReadOnly);
        assert_eq!(
            d.expect_call("thread/resume")["params"]["sandbox"],
            "read-only"
        );
        wait_for(&panel, Phase::Ready);
        assert_eq!(core.list_agent_sessions_full(Some(vault)).unwrap().len(), 1);
        assert_eq!(
            factory.captured_configs().last().unwrap().permission_mode,
            PermissionMode::ReadOnly
        );
        close(&panel);
    });
}

#[test]
fn l30c_a3_preconnect_queue_snapshot_cancel_and_delayed_cancel() {
    run_on_gtk_test_thread("l30c_a3_queue", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let (first, a) = acp(false);
        let factory = ScriptedRuntimeFactory::new([first]);
        let panel = panel_for(&core, &vault, factory.clone(), false);
        panel.retry_connection();
        assert_eq!(panel.phase(), Phase::Preconnecting);
        assert!(panel.submit_prompt_text("queued".into()));
        let prompt = a.expect_call("session/prompt");
        assert!(prompt.to_string().contains("queued"));
        a.acp_finish(&prompt, "m", 1, 2);
        wait_for(&panel, Phase::Ready);
        assert!(panel.submit_prompt_text("cancel before start".into()));
        panel.stop_or_cancel();
        assert_eq!(panel.phase(), Phase::Cancelling);
        a.expect_call("session/cancel");
        assert_eq!(factory.spawn_count(), 1);
        close(&panel);
        let (second, b) = acp(false);
        let factory = ScriptedRuntimeFactory::new([second]);
        let panel = panel_for(&core, &vault, factory.clone(), false);
        panel.retry_connection();
        wait_for(&panel, Phase::Ready);
        assert!(panel.submit_prompt_text("save draft".into()));
        assert_eq!(panel.phase(), Phase::Snapshotting);
        panel.stop_or_cancel();
        assert_eq!(panel.phase(), Phase::Ready);
        assert_eq!(draft(&panel), "save draft");
        panel.submit_from_composer();
        b.expect_call("session/prompt");
        assert_eq!(b.shutdown_count(), 0);
        assert_eq!(factory.spawn_count(), 1);
        close(&panel);
        assert!(pump_until(2000, || core
            .list_agent_sessions_detail(Some(vault.clone()))
            .unwrap()
            .iter()
            .all(|r| matches!(
                r.base.state.as_str(),
                "cancelled" | "exited"
            ))));
    });
}

#[test]
fn l30c_a2_hot_permission_real_reply_and_manual_always_only() {
    run_on_gtk_test_thread("l30c_a2_hot", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let (transport, p) = acp(false);
        let panel = panel_for(
            &core,
            &vault,
            ScriptedRuntimeFactory::new([transport]),
            false,
        );
        panel.set_permission_mode(PermissionMode::ReadOnly);
        assert_eq!(
            panel.selected_permission_mode(),
            PermissionMode::Interactive
        );
        assert_eq!(
            panel.last_error().as_deref(),
            Some(tr(Key::AgentErrUnsupportedReadOnly))
        );
        assert!(panel.submit_prompt_text("approval".into()));
        let prompt = p.expect_call("session/prompt");
        let request = |id: i32, kind: &str| {
            p.send(json!({
                "jsonrpc":"2.0","id":id,"method":"session/request_permission","params":{
                "sessionId":"continuous","toolCall":{"toolCallId":format!("tool-{id}")},
                "options":[{"optionId":"allow","name":"Allow","kind":kind}]}
            }))
        };
        request(1, "allow_once");
        wait_for(&panel, Phase::AwaitingApproval);
        panel.set_permission_mode(PermissionMode::AutoApprove);
        assert_eq!(
            panel.selected_permission_mode(),
            PermissionMode::Interactive
        );
        assert_eq!(
            p.expect_response_id(&json!(1), 3000)["result"]["outcome"]["optionId"],
            "allow"
        );
        assert!(pump_until(3000, || panel.selected_permission_mode()
            == PermissionMode::AutoApprove));
        for id in [2, 3] {
            if id == 3 {
                panel.set_permission_mode(PermissionMode::Interactive);
                assert!(pump_until(3000, || panel.selected_permission_mode()
                    == PermissionMode::Interactive));
            }
            request(id, "allow_always");
            wait_for(&panel, Phase::AwaitingApproval);
            panel.set_permission_mode(PermissionMode::AutoApprove);
            assert!(pump_until(3000, || panel.selected_permission_mode()
                == PermissionMode::AutoApprove));
            let card = panel.approval_cards().pop().unwrap();
            assert!(card.root().is_visible() && !card.is_resolved());
            let actions = card.visible_action_buttons();
            assert_eq!(actions.len(), 2);
            assert_eq!(
                actions[0].icon_name().as_deref(),
                Some("window-close-symbolic")
            );
            assert!(actions[1].icon_name().is_none());
            assert_eq!(
                actions[1]
                    .child()
                    .and_downcast::<gtk4::Label>()
                    .unwrap()
                    .text(),
                tr(Key::AgentCardApprovalAllowAlways)
            );
            actions[0].emit_clicked();
            let reply = p.expect_response_id(&json!(id), 3000);
            assert_ne!(reply["result"]["outcome"]["optionId"], "allow");
            wait_for(&panel, Phase::Running);
        }
        p.acp_finish(&prompt, "m", 1, 2);
        wait_for(&panel, Phase::Ready);
        close(&panel);
    });
}

#[test]
fn l30c_a3_real_blocked_handshakes_are_reaped_concurrently() {
    run_on_gtk_test_thread("l30c_a3_process", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let mut group = Vec::new();
        for i in 0..2 {
            let marker = tmp.path().join(format!("pid{i}"));
            let mut profile = acp_profile("block", "Block", "/bin/sh");
            profile.args = vec![
                "-c".into(),
                r#"echo $$ > "$1"; exec sleep 60"#.into(),
                "probe".into(),
                marker.to_string_lossy().into_owned(),
            ];
            let panel = AgentPanel::new();
            panel.set_auto_preconnect_enabled(false);
            panel.set_vault_context(
                core.clone(),
                Some(vault.clone()),
                None,
                None,
                BTreeMap::new(),
            );
            panel.set_profiles(vec![profile], None);
            panel.retry_connection();
            assert!(
                pump_until(3000, || marker.exists()),
                "{:?}",
                panel.last_error()
            );
            let pid = std::fs::read_to_string(marker)
                .unwrap()
                .trim()
                .parse::<i32>()
                .unwrap();
            group.push((panel, pid));
        }
        let start = Instant::now();
        group[0].0.reset_for_vault_switch();
        for (panel, _) in &group {
            panel.teardown();
        }
        let ui = start.elapsed();
        assert!(pump_until(300, || live_agent_session_threads() == 0
            && live_agent_persistence_threads() == 0));
        for (_, pid) in group {
            // Signal 0 is a read-only existence check for the entire process group.
            assert_eq!(unsafe { libc::kill(-pid, 0) }, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ESRCH)
            );
        }
        eprintln!(
            "blocked sessions=2 ui={ui:?}, reaped={:?}, orphan groups=0, session threads=0, persistence threads=0",
            start.elapsed()
        );
        assert!(start.elapsed() <= Duration::from_millis(300));
    });
}

#[test]
fn l30c_a3_startup_fifo_and_real_permission_ack() {
    use crate::agent::session_controller::{
        SessionStartMode, SessionStartRequest, spawn_session_actor,
    };
    run_on_gtk_test_thread("l30c_a3_fifo", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let id = core.begin_agent_session(vault.clone()).unwrap().id;
        let (mock, peer) = acp(false);
        let session_lock = Arc::new(std::sync::Mutex::new(()));
        let delay = session_lock.lock().unwrap();
        let (client, _queue) = spawn_session_actor(SessionStartRequest {
            session_lock: session_lock.clone(),
            gen_id: 1,
            core: core.clone(),
            persistence: AgentPersistenceHandle::new(),
            runtime_factory: ScriptedRuntimeFactory::new([mock]),
            vault_root: vault,
            login_path: None,
            login_proxy_env: BTreeMap::new(),
            profile: acp_profile("one", "One", "mock"),
            permission_mode: PermissionMode::Interactive,
            mode: SessionStartMode::Start {
                local_id: id,
                title: None,
            },
            hortus_cli_command: String::new(),
        });
        assert!(client.set_thought_level("Low".into()));
        assert!(client.set_model("o4-mini".into()));
        assert!(client.set_permission_mode(PermissionMode::AutoApprove));
        assert!(client.submit("fifo".into()));
        drop(delay);
        assert_eq!(
            peer.expect_call("session/set_config_option")["params"]["value"],
            "Low"
        );
        assert_eq!(
            peer.expect_call("session/set_config_option")["params"]["value"],
            "o4-mini"
        );
        let req = peer.expect_call("session/prompt");
        assert!(req.to_string().contains("fifo"));
        peer.send(json!({"jsonrpc":"2.0","method":"session/request_permission","id":"permission","params":{
            "sessionId":"continuous","toolCall":{"toolCallId":"tool"},"options":[{"kind":"allow_once","optionId":"once","name":"once"}]
        }}));
        assert_eq!(
            peer.expect_response_id(&json!("permission"), 3000)["result"]["outcome"]["optionId"],
            "once"
        );
        client.request_close();
        assert!(pump_until(2000, || live_agent_session_threads() == 0
            && live_agent_persistence_threads() == 0));
    });
}

#[test]
fn l30c_a4_memory_across_restart_and_corruption_guard() {
    use crate::services::ui_prefs::*;
    run_on_gtk_test_thread("l30c_a4_memory", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let path = linux_prefs_path_with_core(&core).unwrap();
        save_show_format_toolbar_to(&path, false).unwrap();
        let (mock, _peer) = codex(false);
        let panel = panel_for(&core, &vault, ScriptedRuntimeFactory::new([mock]), true);
        panel.retry_connection();
        wait_for(&panel, Phase::Ready);
        assert!(pump_until(3000, || panel.model_button().is_sensitive()));
        panel.request_set_model("o4-mini".into());
        assert!(pump_until(3000, || load_agent_choices(&path, "two")
            .model
            .as_deref()
            == Some("o4-mini")));
        panel.request_set_model("gpt-5.3-codex".into());
        assert!(pump_until(3000, || panel.thought_button().is_sensitive()));
        panel.request_set_thought_level("xhigh".into());
        assert!(pump_until(3000, || load_agent_choices(&path, "two")
            .thought
            .as_deref()
            == Some("xhigh")));
        close(&panel);
        assert_eq!(load_agent_choices(&path, "one"), AgentChoices::default());
        assert!(!load_show_format_toolbar_from(&path));
        let (next, _peer) = codex(false);
        let p = panel_for(&core, &vault, ScriptedRuntimeFactory::new([next]), true);
        p.retry_connection();
        assert!(pump_until(3000, || p.thought_label_text() == "xhigh"));
        close(&p);
        for broken in [
            "[broken",
            "show_format_toolbar = 4",
            "agent_controls_74776f = [\"bad\"",
        ] {
            std::fs::write(&path, broken).unwrap();
            assert!(save_agent_choices(&path, "two", &AgentChoices::default()).is_err());
            assert!(save_show_format_toolbar_to(&path, true).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        }
    });
}

#[test]
fn l30c_a1_profile_dedup_and_a5_system_proxy_links_selection() {
    use super::edit_sync::selection_lines;
    use super::terminal_agent::external_agent_link;
    use crate::agent::context_chips::{add_selection_chip, chip_compact_label};
    use crate::agent::protocol_bridge::proxy_fallback;
    let tmp = tempfile::tempdir().unwrap();
    let (core, vault) = workspace(&tmp);
    for profile in ["first", "second", "first"] {
        let record = core.begin_agent_session(vault.clone()).unwrap();
        core.bind_agent_session_meta(
            record.id,
            "acp".into(),
            "same".into(),
            Some(profile.into()),
            None,
        )
        .unwrap();
    }
    let hits = core
        .search_agent_history(
            hortus_ffi::AgentHistorySearchQueryInfo {
                vault: Some(vault),
                query: String::new(),
                adapter: None,
                states: Vec::new(),
                only_recoverable: true,
                limit: None,
            },
            hortus_ffi::ReviewCancellation::new(),
        )
        .unwrap();
    let all = crate::agent::history_popover::filter_recoverable_detail_sessions(
        hits.into_iter().map(|h| h.detail).collect(),
    );
    assert_eq!(all.len(), 2);
    assert_ne!(all[0].profile_id, all[1].profile_id);
    let empty = BTreeMap::new();
    let env = BTreeMap::from([(
        "http_proxy".to_string(),
        "http://localhost:5432".to_string(),
    )]);
    assert_eq!(proxy_fallback(&empty, &empty, || env.clone()), env);
    assert_eq!(proxy_fallback(&env, &empty, || panic!()), empty);
    assert_eq!(proxy_fallback(&empty, &env, || panic!()), env);
    for uri in [
        "MAILTO:help@example.org",
        "hTtPs://example.org",
        "Http://example.org",
    ] {
        assert!(external_agent_link(uri));
    }
    assert!(!external_agent_link("file:///tmp/local"));
    run_on_gtk_test_thread("l30c_a5_lines", || {
        let b = gtk4::TextBuffer::new(None);
        b.set_text(&"demo\n".repeat(16));
        let mut chips = vec![];
        for (end, expected) in [(10, "Note.md (L10)"), (15, "Note.md (L10-L15)")] {
            b.select_range(&b.iter_at_line(9).unwrap(), &b.iter_at_line(end).unwrap());
            assert!(add_selection_chip(
                &mut chips,
                Some("folder/Note.md".into()),
                selection_lines(&b),
                "demo".into()
            ));
            assert_eq!(chip_compact_label(&chips[0]), expected);
        }
    });
}

#[cfg(feature = "automation")]
#[test]
fn l30c_a5_window_modal_freezes_paths_rechecks_editor_and_cancels_scan() {
    use libadwaita::prelude::*;
    run_on_gtk_test_thread("l30c_a5_changes", || {
        run_app("org.hortus.test.L30cChanges", |app| {
            let tmp = tempfile::tempdir().unwrap();
            let vault = tmp.path().join("vault");
            std::fs::create_dir_all(&vault).unwrap();
            let file = vault.join("Review.md");
            std::fs::write(&file, "before\n").unwrap();
            let (core, win) = crate::test_support::agent_fixtures::open_agent_test_window(
                app,
                crate::test_support::agent_fixtures::AgentWindowConfig::new(
                    &tmp.path().join("cfg"),
                    &tmp.path().join("data"),
                    &vault,
                    vec![acp_profile("one", "Demo", "mock")],
                    "one",
                ),
            );
            let record = core
                .begin_agent_session(vault.to_string_lossy().into_owned())
                .unwrap();
            core.mark_agent_session(record.id.clone(), "running".into(), None)
                .unwrap();
            std::fs::write(&file, "after\n").unwrap();
            let changes = win.inner.panels().changes_panel.clone();
            changes.refresh();
            assert!(pump_until(4000, || changes
                .detail_snapshot()
                .is_some_and(|d| !d.hunks.is_empty())));
            assert!(!changes.test_rollback_all().is_sensitive());
            changes.rollback_entry_now("Review.md");
            assert_eq!(
                changes.last_error().as_deref(),
                Some(tr(Key::AgentHistoryActive))
            );
            changes.rollback_hunk_now(0);
            assert_eq!(
                changes.last_error().as_deref(),
                Some(tr(Key::AgentHistoryActive))
            );
            core.mark_agent_session(record.id.clone(), "exited".into(), None)
                .unwrap();
            win.inner.open_note_at("Review.md", None);
            assert!(pump_until(3000, || win
                .inner
                .state
                .borrow()
                .tabs
                .get("Review.md")
                .is_some_and(|t| t.source_loaded)));
            let dirty = |value| {
                win.inner
                    .state
                    .borrow()
                    .tabs
                    .get("Review.md")
                    .unwrap()
                    .edit_state
                    .borrow_mut()
                    .dirty = value
            };
            dirty(true);
            changes.refresh();
            assert!(pump_until(4000, || changes
                .summary_snapshot()
                .is_some_and(|s| s.state == "exited")));
            assert!(!changes.test_rollback_all().is_sensitive());
            changes.rollback_entry_now("Review.md");
            assert_eq!(
                changes.last_error().as_deref(),
                Some(tr(Key::ChangesDirtyEditor))
            );
            changes.rollback_hunk_now(0);
            assert_eq!(
                changes.last_error().as_deref(),
                Some(tr(Key::ChangesDirtyEditor))
            );
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "after\n");
            dirty(false);
            changes.refresh();
            assert!(pump_until(4000, || changes
                .test_rollback_all()
                .is_sensitive()));
            dirty(true);
            changes.note_edited("Review.md");
            assert!(!changes.test_rollback_all().is_sensitive());
            dirty(false);
            changes.refresh();
            assert!(pump_until(4000, || changes
                .test_rollback_all()
                .is_sensitive()));
            changes.test_rollback_all().emit_clicked();
            assert!(pump_until(2000, || win
                .inner
                .window
                .visible_dialog()
                .is_some()));
            let dlg = win
                .inner
                .window
                .visible_dialog()
                .and_downcast::<libadwaita::AlertDialog>()
                .unwrap();
            let late = vault.join("Later.md");
            std::fs::write(&late, "new").unwrap();
            changes.refresh();
            assert!(pump_until(4000, || changes
                .summary_snapshot()
                .is_some_and(|s| s.entries.len() == 2)));
            dlg.emit_by_name::<()>("response", &[&"rollback"]);
            dlg.force_close();
            assert!(
                pump_until(4000, || changes.last_rollback_report().is_some()),
                "{:?}",
                changes.last_error()
            );
            assert_eq!(std::fs::read_to_string(file).unwrap(), "before\n");
            assert_eq!(std::fs::read_to_string(late).unwrap(), "new");
            changes.select_session(&record.id);
            let (cancel, callbacks) = changes.test_scan_state();
            assert!(callbacks);
            win.inner.teardown();
            let (after, callbacks) = changes.test_scan_state();
            assert!(after.is_none() && !callbacks);
            assert!(
                core.review_agent_session(record.id, cancel.unwrap())
                    .is_err()
            );
            win.inner.window.destroy();
        });
    });
}

#[test]
fn l30c_a1_failed_turn_resumes_and_unavailable_never_redirects() {
    run_on_gtk_test_thread("l30c_a1_unavailable", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let (first, a) = codex(false);
        let (second, b) = codex(false);
        let (mut third, c) = codex(false);
        third.defer_reply = Some("thread/resume");
        let factory = ScriptedRuntimeFactory::new([first, second, third]);
        let panel = panel_for(&core, &vault, factory.clone(), true);
        for (index, peer) in [&a, &b].into_iter().enumerate() {
            assert!(panel.submit_prompt_text(format!("attempt {index}")));
            if index == 1 {
                peer.expect_call("thread/resume");
                assert_eq!(a.shutdown_count(), 1);
            }
            let req = peer.expect_call("turn/start");
            peer.codex_ack_turn(&req, "failed-turn");
            peer.codex_finish("failed-turn", "failed");
            wait_for(&panel, Phase::Ready);
        }
        panel.flush_persistence_for_test();
        let id = core.list_agent_sessions_full(Some(vault.clone())).unwrap()[0]
            .id
            .clone();
        let before = core.load_agent_transcript(id.clone()).unwrap().unwrap();
        panel.input_view().buffer().set_text("preserved");
        panel.submit_from_composer();
        let req = c.expect_call("thread/resume");
        c.send(json!({"id": req["id"], "error":{"code":-32001,"message":"no thread"}}));
        wait_for(&panel, Phase::Failed);
        assert!(panel.new_session_guidance_visible());
        assert!(!panel.retry_connection_button().is_visible());
        assert_eq!(draft(&panel), "preserved");
        panel.submit_from_composer();
        panel.retry_connection();
        assert_eq!(factory.spawn_count(), 3);
        assert_eq!(core.list_agent_sessions_full(Some(vault)).unwrap().len(), 1);
        close(&panel);
        assert_eq!(core.load_agent_transcript(id).unwrap().unwrap(), before);
    });
}

#[test]
fn l30c_a2_readonly_during_blocked_preconnect_and_first_handshake() {
    run_on_gtk_test_thread("l30c_a2_handshake", || {
        for preconnect in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = workspace(&tmp);
            let (mut first, a) = codex(false);
            first.defer_reply = Some("initialize");
            let (second, b) = codex(false);
            let factory = ScriptedRuntimeFactory::new([first, second]);
            let panel = panel_for(&core, &vault, factory.clone(), true);
            if preconnect {
                panel.retry_connection();
            } else {
                assert!(panel.submit_prompt_text("read".into()));
            }
            a.expect_call("initialize");
            assert_eq!(
                panel.phase(),
                if preconnect {
                    Phase::Preconnecting
                } else {
                    Phase::Connecting
                }
            );
            panel.set_permission_mode(PermissionMode::ReadOnly);
            assert_eq!(
                b.expect_call("thread/start")["params"]["sandbox"],
                "read-only"
            );
            assert_eq!(a.shutdown_count(), 1);
            if preconnect {
                wait_for(&panel, Phase::Ready);
            } else {
                b.expect_call("turn/start");
            }
            assert_eq!(
                core.list_agent_sessions_full(Some(vault)).unwrap().len(),
                usize::from(!preconnect)
            );
            assert_eq!(factory.spawn_count(), 2);
            close(&panel);
        }
    });
}

#[test]
fn l30c_a3_waiting_control_does_not_block_events_or_close() {
    run_on_gtk_test_thread("l30c_a3_split", || {
        let tmp = tempfile::tempdir().unwrap();
        let (core, vault) = workspace(&tmp);
        let (mut mock, peer) = acp(false);
        mock.defer_reply = Some("session/set_config_option");
        let panel = panel_for(&core, &vault, ScriptedRuntimeFactory::new([mock]), false);
        panel.retry_connection();
        wait_for(&panel, Phase::Ready);
        panel.request_set_model("o4-mini".into());
        peer.expect_call("session/set_config_option");
        assert!(!panel.model_button().is_sensitive());
        let now = Instant::now();
        close(&panel);
        assert!(now.elapsed() < Duration::from_millis(300));
        assert_eq!(peer.shutdown_count(), 1);
    });
}

#[test]
fn l30c_a4_delayed_thought_restore_and_manual_override() {
    use crate::services::ui_prefs::*;
    run_on_gtk_test_thread("l30c_a4_delayed", || {
        for manual in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let (core, vault) = workspace(&tmp);
            let path = linux_prefs_path_with_core(&core).unwrap();
            save_agent_choices(
                &path,
                "one",
                &AgentChoices {
                    model: Some("claude-opus-4-6".into()),
                    thought: Some("Medium".into()),
                },
            )
            .unwrap();
            let options = sample_acp_config_options();
            let (mut mock, peer) = make_mock(MockSpec::Acp {
                session_id: "continuous".into(),
                config_options: json!([options[0]]),
                replay_updates: vec![],
                fail_init: false,
            });
            mock.defer_reply = Some("session/set_config_option");
            let panel = panel_for(&core, &vault, ScriptedRuntimeFactory::new([mock]), false);
            panel.retry_connection();
            wait_for(&panel, Phase::Ready);
            assert!(panel.session_controls().thought_levels.is_empty());
            if manual {
                panel.request_set_model("o4-mini".into());
                let req = peer.expect_call("session/set_config_option");
                let mut model = options[0].clone();
                model["currentValue"] = json!("o4-mini");
                peer.send(
                    json!({"jsonrpc":"2.0","id":req["id"],"result":{"configOptions":[model]}}),
                );
                assert!(pump_until(3000, || load_agent_choices(&path, "one")
                    .model
                    .as_deref()
                    == Some("o4-mini")));
            }
            let mut thought = options[1].clone();
            thought.as_object_mut().unwrap().remove("currentValue");
            peer.acp_update(
                json!({"sessionUpdate":"config_option_update","configOptions":[thought]}),
            );
            assert!(pump_until(3000, || !panel
                .session_controls()
                .thought_levels
                .is_empty()));
            assert_eq!(
                panel.thought_label_text(),
                tr(Key::AgentControlThoughtLabel)
            );
            if manual {
                assert!(panel.thought_button().is_sensitive());
                panel.request_set_thought_level("Max".into());
            }
            let req = peer.expect_call("session/set_config_option");
            let expected = if manual { "Max" } else { "Medium" };
            assert_eq!(req["params"]["value"], expected);
            thought["currentValue"] = json!(expected);
            peer.send(json!({"jsonrpc":"2.0","id":req["id"],"result":{"configOptions":[thought]}}));
            assert!(pump_until(3000, || panel.thought_label_text() == expected));
            close(&panel);
        }
    });
}
