//! 原生 Agent 协议 UniFFI 契约、结构化配置、可取消快照、Mock 剧本运行时与纯内存 Markdown 准备测试。
use hortus_ffi::{
    AgentAdapterKind, AgentApprovalDecisionInput, AgentEventInfo, AgentMcpStdioSpec,
    AgentPermissionMode, AgentProxyMode, AgentRuntimeHandle, AgentSessionStartConfig,
    EditableConfigInputInfo, ReviewCancellation, StructuredAgentProfileInfo, WorkspaceCore,
    prepare_inline_markdown, protocol_agent_presets,
};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Instant;

fn base_input() -> EditableConfigInputInfo {
    EditableConfigInputInfo {
        font_size: 15.0,
        default_view: "reading".into(),
        body_font: None,
        code_font: None,
        terminal_font: None,
        agent_command: None,
        agent_args: vec![],
    }
}

fn start_config(adapter: AgentAdapterKind, mode: AgentPermissionMode) -> AgentSessionStartConfig {
    AgentSessionStartConfig {
        adapter,
        command: "mock-cli".into(),
        args: vec!["--stdio".into()],
        cwd: std::env::temp_dir().to_string_lossy().into_owned(),
        env_set: HashMap::from([("SECRET_TOKEN".into(), "never-leak-this-secret".into())]),
        env_unset: vec!["DROP_ME".into()],
        proxy_mode: AgentProxyMode::Follow,
        proxy_url: None,
        permission_mode: mode,
        mcp: vec![AgentMcpStdioSpec {
            name: "hortus".into(),
            command: "/usr/local/bin/hortus".into(),
            args: vec!["mcp".into(), "--vault".into(), "/tmp/demo".into()],
            env: HashMap::new(),
        }],
    }
}

#[test]
fn protocol_presets_and_probe_protocol_are_exposed_without_opening_sessions() {
    let presets = protocol_agent_presets();
    assert_eq!(presets.len(), 13);
    assert_eq!(presets[0].id, "agy");
    assert_eq!(presets[12].binary_name, "kiro-cli");

    let script = json!({"rules":[{"method":"initialize","reply":{"frame":{"jsonrpc":"2.0","id":"$id","result":{
        "protocolVersion":1,"agentInfo":{"name":"Probe test","version":"1.0"},
        "agentCapabilities":{"loadSession":true},"authMethods":[{"name":"device"}]
    }}}}]});
    let runtime = AgentRuntimeHandle::new_mock(script.to_string()).unwrap();
    let outcome = runtime
        .probe_protocol(
            start_config(AgentAdapterKind::Acp, AgentPermissionMode::Interactive),
            None,
            None,
        )
        .unwrap();
    assert_eq!(outcome.server_name.as_deref(), Some("Probe test"));
    assert_eq!(outcome.auth_methods, ["device"]);
    assert!(outcome.capabilities.load_session);
    assert_eq!(runtime.mock_spawn_count(), 1);
    assert_eq!(runtime.mock_shutdown_count(), 1);
    assert_eq!(runtime.mock_outbound_lines().len(), 1);
}

#[test]
fn probe_protocol_maps_auth_required() {
    let runtime = AgentRuntimeHandle::new_mock(
        json!({"rules":[{"method":"initialize","reply":{"frame":{
            "jsonrpc":"2.0","id":"$id","error":{"code":-32000,"message":"login"}
        }}}]})
        .to_string(),
    )
    .unwrap();
    let error = runtime
        .probe_protocol(
            start_config(AgentAdapterKind::Acp, AgentPermissionMode::Interactive),
            Some(30_000),
            None,
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "agent.auth_required");
    assert_eq!(runtime.mock_shutdown_count(), 1);
}

fn drain_until(
    session: &hortus_ffi::AgentSessionHandle,
    mut done: impl FnMut(&[AgentEventInfo]) -> bool,
) -> Vec<AgentEventInfo> {
    let mut collected = Vec::new();
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while Instant::now() < deadline {
        let batch = session.poll_events(100, 35);
        collected.extend(batch);
        if done(&collected) || session.is_closed() {
            break;
        }
    }
    collected
}

fn snapshot_tree(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path.clone());
            }
            out.push(path.to_string_lossy().into_owned());
        }
    }
    out.sort();
    out
}

#[test]
fn structured_config_roundtrip_comment_preservation_and_probe() {
    let root = tempfile::TempDir::new().unwrap();
    let config = root.path().join("config");
    let cache = root.path().join("cache");
    let data = root.path().join("data");
    let bin = root.path().join("bin");
    fs::create_dir_all(&config).unwrap();
    fs::create_dir_all(&bin).unwrap();
    let cli = bin.join("mock-acp");
    fs::write(&cli, b"#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();

    let core = WorkspaceCore::in_directories_with_data(
        config.to_string_lossy().into_owned(),
        cache.to_string_lossy().into_owned(),
        data.to_string_lossy().into_owned(),
    )
    .unwrap();
    let path = config.join("config.toml");
    fs::write(
        &path,
        "# keep top comment\nfont_size = 15.0\ndefault_view = \"reading\"\nunknown_keep = 42\n\n[[vault]]\npath = \"/tmp/v\"\n",
    )
    .unwrap();

    let before = core.editable_config_structured().unwrap();
    let profiles = vec![
        StructuredAgentProfileInfo {
            id: "acp-1".into(),
            name: "Antigravity CLI".into(),
            command: "mock-acp".into(),
            args: vec!["acp".into(), "--stdio".into()],
            adapter: Some("acp".into()),
            home_mode: Some("native".into()),
            env: HashMap::from([("Z_VAR".into(), "2".into()), ("A_VAR".into(), "1".into())]),
            env_unset: vec!["DROP_ONE".into(), "DROP_ONE".into()],
            proxy_mode: Some("force_proxy".into()),
            proxy_url: Some("http://127.0.0.1:7890".into()),
            proxy_profile: None,
        },
        StructuredAgentProfileInfo {
            id: "term-1".into(),
            name: "Legacy Terminal".into(),
            command: "/bin/sh".into(),
            args: vec!["{guide}".into()],
            adapter: None,
            home_mode: Some("should-be-cleared".into()),
            env: HashMap::from([("IGNORED".into(), "1".into())]),
            env_unset: vec!["IGNORED".into()],
            proxy_mode: Some("force_direct".into()),
            proxy_url: None,
            proxy_profile: None,
        },
    ];

    let saved = core
        .save_editable_config_with_all_profiles(
            base_input(),
            profiles,
            vec![],
            Some("acp-1".into()),
            None,
            Some(before.digest.clone()),
        )
        .unwrap();
    assert_eq!(saved.agent_profiles.len(), 2);
    assert_eq!(saved.agent_default_profile.as_deref(), Some("acp-1"));
    assert_eq!(saved.agent_profiles[0].adapter.as_deref(), Some("acp"));
    assert_eq!(
        saved.agent_profiles[0].env.get("A_VAR").map(String::as_str),
        Some("1")
    );
    assert_eq!(saved.agent_profiles[0].env_unset, vec!["DROP_ONE"]);
    assert_eq!(
        saved.agent_profiles[0].proxy_mode.as_deref(),
        Some("force_proxy")
    );
    assert_eq!(
        saved.agent_profiles[0].proxy_url.as_deref(),
        Some("http://127.0.0.1:7890")
    );
    // 终端档清空结构化扩展字段。
    assert_eq!(saved.agent_profiles[1].adapter, None);
    assert!(saved.agent_profiles[1].env.is_empty());
    assert!(saved.agent_profiles[1].env_unset.is_empty());
    assert_eq!(saved.agent_profiles[1].proxy_mode, None);

    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("# keep top comment"));
    assert!(text.contains("unknown_keep = 42"));
    assert!(text.contains("[[vault]]"));
    // BTreeMap 写入顺序稳定：A_VAR 在 Z_VAR 之前。
    assert!(text.find("A_VAR").unwrap() < text.find("Z_VAR").unwrap());

    // 外部修改冲突保护。
    let err = core
        .save_editable_config_with_all_profiles(
            base_input(),
            vec![],
            vec![],
            None,
            None,
            Some(before.digest),
        )
        .unwrap_err();
    assert_eq!(err.to_string(), "config.externally_modified");

    // 校验非法 adapter / 缺失代理 URL。
    let bad_adapter = StructuredAgentProfileInfo {
        id: "bad".into(),
        name: "Bad".into(),
        command: "mock-acp".into(),
        args: vec![],
        adapter: Some("unknown".into()),
        home_mode: None,
        env: HashMap::new(),
        env_unset: vec![],
        proxy_mode: None,
        proxy_url: None,
        proxy_profile: None,
    };
    assert_eq!(
        core.save_editable_config_with_all_profiles(
            base_input(),
            vec![bad_adapter],
            vec![],
            None,
            None,
            Some(saved.digest.clone()),
        )
        .unwrap_err()
        .to_string(),
        "agent.adapter_invalid"
    );

    let missing_proxy = StructuredAgentProfileInfo {
        id: "no-url".into(),
        name: "No URL".into(),
        command: "mock-acp".into(),
        args: vec![],
        adapter: Some("codex".into()),
        home_mode: None,
        env: HashMap::new(),
        env_unset: vec![],
        proxy_mode: Some("force_proxy".into()),
        proxy_url: Some("  ".into()),
        proxy_profile: None,
    };
    assert_eq!(
        core.save_editable_config_with_all_profiles(
            base_input(),
            vec![missing_proxy],
            vec![],
            None,
            None,
            Some(saved.digest),
        )
        .unwrap_err()
        .to_string(),
        "agent.proxy_url_missing"
    );

    // 静态探测：结构化模式不要求 {guide}；终端模式仍要求 {guide}。
    let probed_acp = core.probe_agent_profile(
        "mock-acp".into(),
        vec!["acp".into(), "--stdio".into()],
        Some("acp".into()),
        Some(bin.to_string_lossy().into_owned()),
    );
    assert!(probed_acp.available);
    assert_eq!(probed_acp.error, None);

    let probed_term_missing_guide = core.probe_agent_profile(
        "mock-acp".into(),
        vec!["--stdio".into()],
        None,
        Some(bin.to_string_lossy().into_owned()),
    );
    assert!(!probed_term_missing_guide.available);
    assert_eq!(
        probed_term_missing_guide.error.as_deref(),
        Some("agent.guide_missing")
    );
}

#[test]
fn cancellable_snapshot_binding_and_structured_session_list() {
    let root = tempfile::TempDir::new().unwrap();
    let vault = root.path().join("vault");
    fs::create_dir(&vault).unwrap();
    fs::write(vault.join("a.md"), "# A\n").unwrap();
    let core = WorkspaceCore::in_directories_with_data(
        root.path().join("config").to_string_lossy().into_owned(),
        root.path().join("cache").to_string_lossy().into_owned(),
        root.path().join("data").to_string_lossy().into_owned(),
    )
    .unwrap();
    let vault_str = vault.to_string_lossy().into_owned();

    let pre_cancelled = ReviewCancellation::new();
    pre_cancelled.cancel();
    let err = core
        .begin_agent_session_with_cancellation(vault_str.clone(), pre_cancelled)
        .unwrap_err();
    assert_eq!(err.to_string(), "history.cancelled");

    let active_cancel = ReviewCancellation::new();
    let session = core
        .begin_agent_session_with_cancellation(vault_str.clone(), active_cancel)
        .unwrap();
    assert_eq!(session.state, "ready");
    assert!(session.usable);

    let bound = core
        .bind_agent_session_meta(
            session.id.clone(),
            "acp".into(),
            "acp-ext-99".into(),
            None,
            None,
        )
        .unwrap();
    assert_eq!(bound.base.id, session.id);
    assert_eq!(bound.adapter.as_deref(), Some("acp"));
    assert_eq!(bound.external_session_id.as_deref(), Some("acp-ext-99"));

    let listed = core
        .list_agent_sessions_structured(Some(vault_str))
        .unwrap();
    let found = listed.iter().find(|s| s.base.id == session.id).unwrap();
    assert_eq!(found.adapter.as_deref(), Some("acp"));
    assert_eq!(found.external_session_id.as_deref(), Some("acp-ext-99"));
}

#[test]
fn mock_runtime_acp_batching_approval_cancel_resume_and_errors() {
    let script = json!({
        "rules": [
            {
                "method": "initialize",
                "reply": {
                    "jsonrpc": "2.0",
                    "id": "$id",
                    "result": {
                        "protocolVersion": 1,
                        "agentCapabilities": {
                            "loadSession": true,
                            "sessionCapabilities": { "resume": {}, "close": {} },
                            "mcpCapabilities": { "http": false }
                        }
                    }
                }
            },
            {
                "method": "session/new",
                "reply": {
                    "jsonrpc": "2.0",
                    "id": "$id",
                    "result": {
                        "sessionId": "acp-sess-1",
                        "models": { "currentModelId": "confirmed-acp-1" }
                    }
                }
            },
            {
                "method": "session/load",
                "reply": {
                    "jsonrpc": "2.0",
                    "id": "$id",
                    "result": {
                        "configOptions": [{ "category": "model", "currentValue": "resumed-acp-1" }]
                    }
                }
            },
            {
                "method": "session/resume",
                "reply": {
                    "jsonrpc": "2.0",
                    "id": "$id",
                    "result": {
                        "configOptions": [{ "category": "model", "currentValue": "resumed-acp-1" }]
                    }
                }
            },
            {
                "method": "session/prompt",
                "contains": "batch-and-approve",
                "once": true,
                "frames": [
                    {
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": "acp-sess-1",
                            "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Hel" } }
                        }
                    },
                    {
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": "acp-sess-1",
                            "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "lo" } }
                        }
                    },
                    {
                        "jsonrpc": "2.0",
                        "method": "session/request_permission",
                        "id": 77,
                        "params": {
                            "sessionId": "acp-sess-1",
                            "toolCall": { "toolCallId": "call-1", "title": "Run shell check" },
                            "options": [
                                { "optionId": "allow-1", "kind": "allow_once", "name": "Allow" },
                                { "optionId": "allow-all", "kind": "allow_always", "name": "Always allow" },
                                { "optionId": "deny-1", "kind": "reject_once", "name": "Deny" },
                                { "optionId": "deny-all", "kind": "reject_always", "name": "Always deny" }
                            ]
                        }
                    }
                ]
            },
            {
                "response_id": 77,
                "frames": [
                    {
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": "acp-sess-1",
                            "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Done." } }
                        }
                    },
                    {
                        "jsonrpc": "2.0",
                        "id": "$method_id:session/prompt",
                        "result": {
                            "stopReason": "end_turn",
                            "usage": { "inputTokens": 100, "outputTokens": 25, "totalTokens": 125 }
                        }
                    }
                ]
            },
            {
                "method": "session/prompt",
                "contains": "cancel-me",
                "once": true,
                "frames": [
                    {
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": "acp-sess-1",
                            "update": { "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Working..." } }
                        }
                    }
                ]
            },
            {
                "method": "session/cancel",
                "reply": {
                    "jsonrpc": "2.0",
                    "id": "$method_id:session/prompt",
                    "result": { "stopReason": "cancelled" }
                }
            },
            {
                "method": "session/close",
                "reply": { "jsonrpc": "2.0", "id": "$id", "result": {} }
            }
        ]
    });

    let runtime = AgentRuntimeHandle::new_mock(script.to_string()).unwrap();
    assert_eq!(runtime.mock_spawn_count(), 0);

    // ACP ReadOnly 在开链前就被拒绝并映射为 agent.unsupported_read_only。
    let ro_err = runtime
        .start_session(start_config(
            AgentAdapterKind::Acp,
            AgentPermissionMode::ReadOnly,
        ))
        .err()
        .unwrap();
    assert_eq!(ro_err.to_string(), "agent.unsupported_read_only");
    assert!(!ro_err.to_string().contains("never-leak-this-secret"));
    assert_eq!(runtime.mock_spawn_count(), 0);

    let session = runtime
        .start_session(start_config(
            AgentAdapterKind::Acp,
            AgentPermissionMode::Interactive,
        ))
        .unwrap();
    assert_eq!(runtime.mock_spawn_count(), 1);
    assert!(!session.is_closed());

    let ready_events = drain_until(&session, |ev| {
        ev.iter().any(|e| matches!(e, AgentEventInfo::Ready { .. }))
    });
    assert!(ready_events.iter().any(|e| matches!(
        e,
        AgentEventInfo::Ready {
            adapter: AgentAdapterKind::Acp,
            external_session_id,
            session_model,
            ..
        } if external_session_id == "acp-sess-1" && session_model.as_deref() == Some("confirmed-acp-1")
    )));

    // 回合 1：两条相邻 TextDelta 合并为 "Hello"，随后非增量 ApprovalRequested 立即作为批尾返回。
    let turn1 = session.submit_turn("batch-and-approve".into()).unwrap();
    let until_approval = drain_until(&session, |ev| {
        ev.iter()
            .any(|e| matches!(e, AgentEventInfo::ApprovalRequested { .. }))
    });
    let text_chunks: String = until_approval
        .iter()
        .filter_map(|e| match e {
            AgentEventInfo::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text_chunks, "Hello");
    let approval_id = until_approval
        .iter()
        .find_map(|e| match e {
            AgentEventInfo::ApprovalRequested {
                approval_id,
                options,
                ..
            } => {
                assert_eq!(options.len(), 4);
                Some(*approval_id)
            }
            _ => None,
        })
        .unwrap();

    session
        .decide_approval(approval_id, AgentApprovalDecisionInput::AllowOnce)
        .unwrap();
    let after_approval = drain_until(&session, |ev| {
        ev.iter()
            .any(|e| matches!(e, AgentEventInfo::TurnFinished { .. }))
    });
    assert!(after_approval.iter().any(|e| matches!(
        e,
        AgentEventInfo::ApprovalResolved { disposition, .. } if disposition == "allowed"
    )));
    assert!(after_approval.iter().any(|e| matches!(
        e,
        AgentEventInfo::TurnFinished { turn_id, status, usage: Some(u), .. }
            if *turn_id == turn1 && status == "completed" && u.input == Some(100) && u.output == Some(25)
    )));

    // 回合 2：取消。
    let turn2 = session.submit_turn("cancel-me".into()).unwrap();
    let _ = drain_until(&session, |ev| {
        ev.iter()
            .any(|e| matches!(e, AgentEventInfo::ThoughtDelta { .. }))
    });
    session.cancel_turn(turn2).unwrap();
    let cancelled = drain_until(&session, |ev| {
        ev.iter()
            .any(|e| matches!(e, AgentEventInfo::TurnFinished { .. }))
    });
    assert!(cancelled.iter().any(|e| matches!(
        e,
        AgentEventInfo::TurnFinished { turn_id, status, .. } if *turn_id == turn2 && status == "cancelled"
    )));

    session.close_session().unwrap();
    assert!(session.is_closed());
    assert_eq!(runtime.mock_shutdown_count(), 1);

    // 恢复会话：验证出站 JSON 携带原 external_session_id。
    let resumed = runtime
        .resume_session(
            start_config(AgentAdapterKind::Acp, AgentPermissionMode::Interactive),
            "acp-sess-1".into(),
        )
        .unwrap();
    assert_eq!(runtime.mock_spawn_count(), 2);
    let resumed_events = drain_until(&resumed, |ev| {
        ev.iter().any(|e| matches!(e, AgentEventInfo::Ready { .. }))
    });
    assert!(resumed_events.iter().any(|e| matches!(
        e,
        AgentEventInfo::Ready {
            external_session_id,
            session_model,
            ..
        } if external_session_id == "acp-sess-1" && session_model.as_deref() == Some("resumed-acp-1")
    )));
    resumed.close_session().unwrap();
    assert!(
        runtime
            .mock_outbound_lines()
            .iter()
            .any(
                |line| (line.contains("session/load") || line.contains("session/resume"))
                    && line.contains("acp-sess-1")
            )
    );
}

#[test]
fn mock_runtime_codex_turn_and_spawn_error() {
    let script = json!({
        "rules": [
            {
                "method": "initialize",
                "reply": { "id": "$id", "result": { "platformFamily": "unix" } }
            },
            {
                "method": "thread/start",
                "reply": {
                    "id": "$id",
                    "result": { "thread": { "id": "codex-thread-7" }, "model": "codex-mock-model" }
                }
            },
            {
                "method": "turn/start",
                "frames": [
                    { "id": "$id", "result": { "turn": { "id": "t-1", "status": "inProgress" } } },
                    {
                        "method": "item/reasoning/textDelta",
                        "params": { "threadId": "codex-thread-7", "turnId": "t-1", "itemId": "r1", "delta": "Checking" }
                    },
                    {
                        "method": "item/started",
                        "params": {
                            "threadId": "codex-thread-7",
                            "turnId": "t-1",
                            "item": { "id": "tool-1", "type": "commandExecution", "command": "ls -la", "status": "inProgress" }
                        }
                    },
                    {
                        "method": "item/completed",
                        "params": {
                            "threadId": "codex-thread-7",
                            "turnId": "t-1",
                            "item": { "id": "tool-1", "type": "commandExecution", "command": "ls -la", "status": "completed" }
                        }
                    },
                    {
                        "method": "item/agentMessage/delta",
                        "params": { "threadId": "codex-thread-7", "turnId": "t-1", "itemId": "m1", "delta": "Codex reply" }
                    },
                    {
                        "method": "turn/completed",
                        "params": { "threadId": "codex-thread-7", "turn": { "id": "t-1", "status": "completed" } }
                    }
                ]
            }
        ]
    });

    let runtime = AgentRuntimeHandle::new_mock(script.to_string()).unwrap();
    let session = runtime
        .start_session(start_config(
            AgentAdapterKind::Codex,
            AgentPermissionMode::Interactive,
        ))
        .unwrap();
    let _ = drain_until(&session, |ev| {
        ev.iter().any(|e| matches!(e, AgentEventInfo::Ready { .. }))
    });
    let turn = session.submit_turn("hello codex".into()).unwrap();
    let events = drain_until(&session, |ev| {
        ev.iter()
            .any(|e| matches!(e, AgentEventInfo::TurnFinished { .. }))
    });
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEventInfo::ThoughtDelta { text, .. } if text == "Checking"))
    );
    assert!(events.iter().any(|e| matches!(e, AgentEventInfo::ToolUpdated { title, .. } if title.as_deref() == Some("ls -la"))));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEventInfo::TextDelta { text, .. } if text == "Codex reply"))
    );
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEventInfo::TurnFinished { turn_id, status, .. } if *turn_id == turn && status == "completed"
    )));
    session.close_session().unwrap();
    assert_eq!(runtime.mock_shutdown_count(), 1);

    // 模拟 spawn 失败。
    let fail_rt = AgentRuntimeHandle::new_mock(json!({"spawn_error": true}).to_string()).unwrap();
    let err = fail_rt
        .start_session(start_config(
            AgentAdapterKind::Codex,
            AgentPermissionMode::Interactive,
        ))
        .err()
        .unwrap();
    assert_eq!(err.to_string(), "agent.spawn_failed");
    assert_eq!(fail_rt.mock_spawn_count(), 1);
}

#[test]
fn prepare_inline_markdown_is_in_memory_and_handles_vault_and_none() {
    let root = tempfile::TempDir::new().unwrap();
    let vault = root.path().join("vault");
    fs::create_dir(&vault).unwrap();
    fs::write(vault.join("Target.md"), "# Target\n\nBody.\n").unwrap();

    let core = WorkspaceCore::in_directories_with_data(
        root.path().join("config").to_string_lossy().into_owned(),
        root.path().join("cache").to_string_lossy().into_owned(),
        root.path().join("data").to_string_lossy().into_owned(),
    )
    .unwrap();
    let handle = core
        .open_vault(vault.to_string_lossy().into_owned())
        .unwrap();
    handle.update_search_index(vec!["Target.md".into()], vec![]);

    let before_files = snapshot_tree(&vault);
    let md = concat!(
        "# Summary\n\n",
        "See [[Target]] and #design with $E=mc^2$.\n\n",
        "| Col A | Col B |\n| --- | --- |\n| 1 | 2 |\n\n",
        "```mermaid\ngraph TD\nA-->B\n```\n\n",
        "![local](missing.png)\n"
    );

    let with_vault = prepare_inline_markdown(md.into(), Some(handle.clone()), 520.0, 15.0).unwrap();
    assert_eq!(with_vault.kind, "note");
    assert!(!with_vault.blocks.is_empty());
    assert!(!with_vault.math.is_empty());
    assert_eq!(with_vault.diagrams.len(), 1);
    assert!(with_vault.media.iter().any(|m| m.rows == 2));
    assert!(
        with_vault
            .links
            .iter()
            .any(|l| l.resolution_kind == "note" && l.resolved_path.as_deref() == Some("Target.md"))
    );
    assert!(with_vault.tags.iter().any(|t| t.tag == "design"));

    // vault = None：纯内存空解析，表格/公式/图仍产出，本地图片标记 image.missing。
    let without_vault = prepare_inline_markdown(md.into(), None, 520.0, 15.0).unwrap();
    assert!(!without_vault.blocks.is_empty());
    assert!(!without_vault.math.is_empty());
    assert_eq!(without_vault.diagrams.len(), 1);
    assert!(without_vault.media.iter().any(|m| m.rows == 2));
    assert!(
        without_vault
            .media
            .iter()
            .any(|m| m.image_reason == "image.missing")
    );
    assert!(
        without_vault
            .links
            .iter()
            .any(|l| l.resolution_kind == "broken")
    );

    // 零磁盘写入。
    assert_eq!(snapshot_tree(&vault), before_files);
    handle.close();
}

#[test]
fn resumed_agent_exposes_replay_and_confirmed_controls_through_ffi() {
    let model = json!({"id":"model","category":"model","currentValue":"one",
        "options":[{"value":"one","name":"One"},{"value":"two","name":"Two"}]});
    let effort = json!({"id":"thinking","category":"thought_level","currentValue":"low",
        "options":[{"value":"low","name":"Low"},{"value":"high","name":"High"}]});
    let mut two = model.clone();
    two["currentValue"] = json!("two");
    let mut high = effort.clone();
    high["currentValue"] = json!("high");
    let runtime = AgentRuntimeHandle::new_mock(json!({"rules":[
        {"method":"initialize","reply":{"jsonrpc":"2.0","id":"$id","result":{
            "protocolVersion":1,"agentCapabilities":{"loadSession":true}
        }}},
        {"method":"session/load","frames":[
            {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"resume-example","update":{
                "sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Hello"}
            }}},
            {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"resume-example","update":{
                "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hi"}
            }}},
            {"jsonrpc":"2.0","id":"$id","result":{"configOptions":[model,effort]}}
        ]},
        {"method":"session/set_config_option","contains":"\"configId\":\"model\"",
            "reply":{"jsonrpc":"2.0","id":"$id","result":{"configOptions":[two,effort]}}},
        {"method":"session/set_config_option","contains":"\"configId\":\"thinking\"",
            "reply":{"jsonrpc":"2.0","id":"$id","result":{"configOptions":[two,high]}}}
    ]}).to_string()).unwrap();
    let session = runtime
        .resume_session(
            start_config(AgentAdapterKind::Acp, AgentPermissionMode::Interactive),
            "resume-example".into(),
        )
        .unwrap();
    assert_eq!(session.controls().current_model_id.as_deref(), Some("one"));
    assert_eq!(session.controls().thought_levels[1].name, "High");
    let entries = session.replayed_entries();
    assert_eq!(
        entries
            .iter()
            .map(|entry| (entry.kind.as_str(), entry.text.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("user_message", Some("Hello")),
            ("agent_message", Some("Hi"))
        ]
    );
    session.set_model("two".into()).unwrap();
    session.set_thought_level("high".into()).unwrap();
    let events = drain_until(&session, |events| {
        events
            .iter()
            .filter(|e| matches!(e, AgentEventInfo::ControlsUpdated { .. }))
            .count()
            == 2
    });
    let updates: Vec<_> = events
        .iter()
        .filter_map(|event| {
            if let AgentEventInfo::ControlsUpdated { controls } = event {
                Some(controls)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(updates.len(), 2);
    assert_eq!(updates[0].current_model_id.as_deref(), Some("two"));
    assert_eq!(updates[0].current_thought_level_id.as_deref(), Some("low"));
    assert_eq!(*updates[1], session.controls());
    assert_eq!(updates[1].current_thought_level_id.as_deref(), Some("high"));
    session.close_session().unwrap();
}

#[test]
fn workspace_ffi_discovers_protocols_and_reopens_the_same_transcript_and_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let string = |name: &str| root.path().join(name).to_string_lossy().into_owned();
    let core =
        WorkspaceCore::in_directories_with_data(string("config"), string("cache"), string("data"))
            .unwrap();
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let presets = protocol_agent_presets();
    let marker = bin.join("executed");
    for preset in &presets {
        let executable = bin.join(&preset.binary_name);
        fs::write(
            &executable,
            format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let agents = core.discover_protocol_agents(Some(string("bin")));
    assert_eq!(agents.len(), 13);
    for (agent, preset) in agents.iter().zip(presets) {
        assert_eq!(agent.id, preset.id);
        assert_eq!(agent.display_name, preset.display_name);
        assert_eq!(agent.adapter, preset.adapter);
        assert_eq!(agent.binary_name, preset.binary_name);
        assert_eq!(agent.suggested_args, preset.suggested_args);
        assert!(Path::new(&agent.executable).is_absolute());
    }
    assert!(!marker.exists());

    let vault = root.path().join("vault");
    fs::create_dir(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Example").unwrap();
    let session = core.begin_agent_session(string("vault")).unwrap();
    let id = session.id.clone();
    let bound = core
        .bind_agent_session_meta(
            id.clone(),
            "acp".into(),
            "external-ref".into(),
            Some("profile-ref".into()),
            Some("Initial title".into()),
        )
        .unwrap();
    assert_eq!(bound.base.id, id);
    assert_eq!(bound.profile_id.as_deref(), Some("profile-ref"));
    assert!(!bound.has_transcript);
    assert_eq!(core.load_agent_transcript(id.clone()).unwrap(), None);
    let json = r#"[{"kind":"user","text":"Example"}]"#;
    core.save_agent_transcript(id.clone(), json.into()).unwrap();
    core.update_agent_session_title(id.clone(), "Updated title".into())
        .unwrap();
    core.mark_agent_session(id.clone(), "exited".into(), Some(0))
        .unwrap();
    let resumed = core.resume_local_agent_session(id.clone()).unwrap();
    assert_eq!(resumed.base.id, id);
    assert_eq!(resumed.base.state, "running");
    assert_eq!(resumed.base.snapshot_path, session.snapshot_path);
    assert!(resumed.has_transcript);
    assert_eq!(resumed.title.as_deref(), Some("Updated title"));
    assert_eq!(
        core.load_agent_transcript(id.clone()).unwrap().as_deref(),
        Some(json)
    );
    let sessions = core
        .list_agent_sessions_detail(Some(string("vault")))
        .unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].base.id, id);
    assert_eq!(
        sessions[0].external_session_id.as_deref(),
        Some("external-ref")
    );
    assert!(sessions[0].updated_at_ms.is_some());
    assert_eq!(fs::read_dir(&vault).unwrap().count(), 1);
}

#[test]
fn ffi_set_permission_mode_hot_switches_pending_approval_and_rejects_read_only() {
    let model = json!({
        "id": "model",
        "category": "model",
        "currentValue": "default-model",
        "options": [
            {"value": "default-model", "name": "Default"},
            {"value": "helium", "name": "Helium"}
        ]
    });
    let mut helium = model.clone();
    helium["currentValue"] = json!("helium");
    let script = json!({
        "rules": [
            {
                "method": "initialize",
                "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1, "agentCapabilities": {} } }
            },
            {
                "method": "session/new",
                "reply": {
                    "jsonrpc": "2.0",
                    "id": "$id",
                    "result": {
                        "sessionId": "ffi-perm-1",
                        "configOptions": [model]
                    }
                }
            },
            {
                "method": "session/set_config_option",
                "contains": "helium",
                "reply": {
                    "jsonrpc": "2.0",
                    "id": "$id",
                    "result": { "configOptions": [helium] }
                }
            },
            {
                "method": "session/prompt",
                "once": true,
                "frames": [
                    {
                        "jsonrpc": "2.0",
                        "method": "session/request_permission",
                        "id": 91,
                        "params": {
                            "sessionId": "ffi-perm-1",
                            "toolCall": { "toolCallId": "call-perm", "title": "Run command" },
                            "options": [
                                { "optionId": "allow-1", "kind": "allow_once", "name": "Allow" },
                                { "optionId": "deny-1", "kind": "reject_once", "name": "Deny" }
                            ]
                        }
                    }
                ]
            },
            {
                "response_id": 91,
                "frames": [
                    {
                        "jsonrpc": "2.0",
                        "id": "$method_id:session/prompt",
                        "result": { "stopReason": "end_turn" }
                    }
                ]
            }
        ]
    });

    let runtime = AgentRuntimeHandle::new_mock(script.to_string()).unwrap();
    let session = runtime
        .start_session(start_config(
            AgentAdapterKind::Acp,
            AgentPermissionMode::Interactive,
        ))
        .unwrap();
    let _ = drain_until(&session, |ev| {
        ev.iter().any(|e| matches!(e, AgentEventInfo::Ready { .. }))
    });
    session.set_model("helium".into()).unwrap();
    assert_eq!(
        session.controls().current_model_id.as_deref(),
        Some("helium")
    );

    // ReadOnly cannot be hot-switched.
    let err = session
        .set_permission_mode(AgentPermissionMode::ReadOnly)
        .unwrap_err();
    assert_eq!(err.to_string(), "agent.unsupported_capability");

    let _turn = session.submit_turn("needs approval".into()).unwrap();
    let _ = drain_until(&session, |ev| {
        ev.iter()
            .any(|e| matches!(e, AgentEventInfo::ApprovalRequested { .. }))
    });

    // Hot-switching Interactive -> AutoApprove resolves pending AllowOnce approval in place.
    session
        .set_permission_mode(AgentPermissionMode::AutoApprove)
        .unwrap();
    let finished = drain_until(&session, |ev| {
        ev.iter()
            .any(|e| matches!(e, AgentEventInfo::TurnFinished { .. }))
    });
    assert!(finished.iter().any(|e| matches!(
        e,
        AgentEventInfo::ApprovalResolved { disposition, .. } if disposition == "allowed"
    )));
    assert!(finished.iter().any(|e| matches!(
        e,
        AgentEventInfo::TurnFinished { status, .. } if status == "completed"
    )));
    assert_eq!(runtime.mock_spawn_count(), 1);
    assert_eq!(
        session.controls().current_model_id.as_deref(),
        Some("helium")
    );

    session
        .set_permission_mode(AgentPermissionMode::Interactive)
        .unwrap();
    session.close_session().unwrap();
}

fn wait_for_mock_request(runtime: &AgentRuntimeHandle, method: &str) {
    let deadline = Instant::now() + std::time::Duration::from_secs(3);
    while !runtime.mock_outbound_lines().iter().any(|line| {
        serde_json::from_str::<serde_json::Value>(line).is_ok_and(|frame| frame["method"] == method)
    }) {
        assert!(Instant::now() < deadline, "missing request for {method}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn ffi_close_releases_a_pending_control_call_without_waiting_for_polling() {
    use std::time::Duration;
    let runtime = AgentRuntimeHandle::new_mock(json!({"rules":[
        {"method":"initialize","reply":{"jsonrpc":"2.0","id":"$id","result":{"protocolVersion":1}}},
        {"method":"session/new","reply":{"jsonrpc":"2.0","id":"$id","result":{
            "sessionId":"close-control","configOptions":[{"id":"model","category":"model",
            "currentValue":"initial","options":[{"value":"initial"},{"value":"other"}]}]
        }}},
        {"method":"session/set_config_option","delay_ms":5000,
         "reply":{"jsonrpc":"2.0","id":"$id","result":{}}}
    ]}).to_string()).unwrap();
    let session = runtime
        .start_session(start_config(
            AgentAdapterKind::Acp,
            AgentPermissionMode::Interactive,
        ))
        .unwrap();
    session.poll_events(0, 0);
    std::thread::scope(|scope| {
        let polling = scope.spawn(|| session.poll_events(5000, 0));
        let setting = scope.spawn(|| {
            let result = session.set_model("other".into());
            (result, Instant::now())
        });
        wait_for_mock_request(&runtime, "session/set_config_option");
        let started = Instant::now();
        assert_eq!(
            session.controls().current_model_id.as_deref(),
            Some("initial")
        );
        assert!(session.replayed_entries().is_empty());
        assert_eq!(
            session.cancel_turn(42).unwrap_err().to_string(),
            "agent.invalid_input"
        );
        session
            .set_permission_mode(AgentPermissionMode::AutoApprove)
            .unwrap();
        assert!(
            started.elapsed() <= Duration::from_millis(150),
            "{:?}",
            started.elapsed()
        );
        let started = Instant::now();
        session.close_session().unwrap();
        let (setting_result, released) = setting.join().unwrap();
        assert_eq!(
            setting_result.unwrap_err().to_string(),
            "agent.transport_closed"
        );
        assert!(released.duration_since(started) <= Duration::from_millis(50));
        assert!(
            started.elapsed() <= Duration::from_millis(200),
            "{:?}",
            started.elapsed()
        );
        polling.join().unwrap();
    });
    assert!(session.is_closed());
    assert_eq!(runtime.mock_shutdown_count(), 1);
}

#[test]
fn ffi_cancellable_start_and_resume_abort_pending_open_requests() {
    use hortus_ffi::AgentOpenCancellation;
    use std::time::Duration;
    for (method, script) in [
        ("initialize", json!({})),
        (
            "session/resume",
            json!({"rules":[{"method":"initialize","reply":{
                "jsonrpc":"2.0","id":"$id","result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{}}}}
            }}]}),
        ),
    ] {
        let runtime = AgentRuntimeHandle::new_mock(script.to_string()).unwrap();
        let cancel = AgentOpenCancellation::new();
        assert!(!cancel.is_cancelled());
        std::thread::scope(|scope| {
            let opening = scope.spawn(|| {
                let config = start_config(AgentAdapterKind::Acp, AgentPermissionMode::Interactive);
                if method == "initialize" {
                    runtime.start_session_cancellable(config, cancel.clone())
                } else {
                    runtime.resume_session_cancellable(config, "prior".into(), cancel.clone())
                }
            });
            wait_for_mock_request(&runtime, method);
            let started = Instant::now();
            cancel.cancel();
            assert!(cancel.is_cancelled());
            assert_eq!(
                opening.join().unwrap().err().unwrap().to_string(),
                "agent.transport_closed"
            );
            assert!(
                started.elapsed() <= Duration::from_millis(200),
                "{:?}",
                started.elapsed()
            );
        });
        assert_eq!(runtime.mock_shutdown_count(), 1);
        assert!(
            runtime
                .start_session_cancellable(
                    start_config(AgentAdapterKind::Acp, AgentPermissionMode::Interactive),
                    cancel,
                )
                .is_err()
        );
        assert_eq!(runtime.mock_spawn_count(), 1);
    }
}

#[test]
fn ffi_preserves_cwd_and_forwards_acp_tool_text_and_structured_content() {
    let runtime = AgentRuntimeHandle::new_mock(json!({"rules":[
        {"method":"initialize","reply":{"jsonrpc":"2.0","id":"$id","result":{"protocolVersion":1}}},
        {"method":"session/new","reply":{"jsonrpc":"2.0","id":"$id","result":{"sessionId":"tool-text"}}},
        {"method":"session/prompt","frames":[
            {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"tool-text","update":{
                "sessionUpdate":"tool_call_update","toolCallId":"example","status":"completed",
                "content":[{"type":"content","content":{"type":"text","text":"line"}},
                           {"type":"content","content":{"type":"image","data":"ignored"}},
                           {"type":"content","content":{"type":"text","text":""}}],
                "rawOutput":{"structuredContent":{"count":1}}
            }}},
            {"jsonrpc":"2.0","id":"$id","result":{"stopReason":"end_turn"}}
        ]}
    ]}).to_string()).unwrap();
    let mut config = start_config(AgentAdapterKind::Acp, AgentPermissionMode::Interactive);
    config.cwd = " leading and trailing ".into();
    let session = runtime.start_session(config).unwrap();
    let open = runtime
        .mock_outbound_lines()
        .into_iter()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(&line).ok())
        .find(|frame| frame["method"] == "session/new")
        .unwrap();
    assert_eq!(open["params"]["cwd"], " leading and trailing ");
    assert_eq!(
        session.submit_turn("   ".into()).unwrap_err().to_string(),
        "agent.invalid_input"
    );
    session.submit_turn("inspect".into()).unwrap();
    let events = drain_until(&session, |events| {
        events
            .iter()
            .any(|event| matches!(event, AgentEventInfo::TurnFinished { .. }))
    });
    assert!(events.iter().any(|event| matches!(event,
        AgentEventInfo::ToolUpdated { content, structured_content, .. }
        if content == &["line"] && structured_content == &[r#"{"count":1}"#]
    )));
    session.close_session().unwrap();
}

#[test]
fn ffi_bounded_transcript_saves_and_loads_truncation_marker() {
    let root = tempfile::tempdir().unwrap();
    let vault = root.path().join("vault");
    fs::create_dir(&vault).unwrap();
    let path_string = |path: &Path| path.to_string_lossy().into_owned();
    let core = WorkspaceCore::in_directories_with_data(
        path_string(&root.path().join("config")),
        path_string(&root.path().join("cache")),
        path_string(&root.path().join("data")),
    )
    .unwrap();
    let record = core.begin_agent_session(path_string(&vault)).unwrap();
    let json = json!({"version":1,"items":[
        {"kind":"user","text":"x".repeat(8 * 1024 * 1024)},
        {"kind":"assistant","text":"recent"}
    ]})
    .to_string();
    assert!(
        core.save_agent_transcript_bounded(record.id.clone(), json)
            .unwrap()
    );
    let loaded = core.load_agent_transcript(record.id).unwrap().unwrap();
    assert!(loaded.len() <= 8 * 1024 * 1024);
    let loaded: serde_json::Value = serde_json::from_str(&loaded).unwrap();
    assert_eq!(loaded["truncated"], true);
    assert_eq!(loaded["items"][0]["text"], "recent");
}

#[test]
fn ffi_probe_uses_real_process_and_bounds_timeout_and_cancellation() {
    use hortus_ffi::AgentOpenCancellation;
    use std::time::Duration;

    let root = tempfile::tempdir().unwrap();
    let cli = root.path().join("probe-cli");
    fs::write(&cli, r#"#!/bin/sh
IFS= read -r initialize
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"name":"Executable fixture"}}}'
while IFS= read -r unexpected; do printf '%s\n' "$unexpected" >> unexpected; done
"#).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let mut config = start_config(AgentAdapterKind::Acp, AgentPermissionMode::Interactive);
    config.command = cli.to_string_lossy().into_owned();
    config.cwd = root.path().to_string_lossy().into_owned();
    let result = AgentRuntimeHandle::new()
        .probe_protocol(config.clone(), None, None)
        .unwrap();
    assert_eq!(result.server_name.as_deref(), Some("Executable fixture"));
    assert!(!root.path().join("unexpected").exists());

    let runtime = AgentRuntimeHandle::new_mock("{}".into()).unwrap();
    let started = Instant::now();
    let error = runtime
        .probe_protocol(config.clone(), Some(1), None)
        .unwrap_err();
    assert_eq!(error.to_string(), "agent.timeout");
    assert!(started.elapsed() >= Duration::from_millis(500));
    assert_eq!(runtime.mock_shutdown_count(), 1);

    let cancellation = AgentOpenCancellation::new();
    std::thread::scope(|scope| {
        let pending = scope
            .spawn(|| runtime.probe_protocol(config, Some(30_000), Some(cancellation.clone())));
        let deadline = Instant::now() + Duration::from_secs(3);
        while runtime.mock_outbound_lines().len() < 2 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        cancellation.cancel();
        assert_eq!(
            pending.join().unwrap().unwrap_err().to_string(),
            "agent.transport_closed"
        );
        assert_eq!(runtime.mock_shutdown_count(), 2);
    });
}
