use super::{
    ApiAgentEvent as Event,
    client::take_recorded_requests,
    guide,
    tools::{Tool, VaultTools, XdevFaultGuard, definitions},
    *,
};
use crate::{
    ApprovalDecision, ApprovalDisposition, PermissionMode, ProxyEndpoint, ProxyPolicy,
    SessionState, TurnStatus,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

const KEY: &str = "offline-test-secret";
const WAIT: Duration = Duration::from_secs(5);

fn config(root: &Path, mode: PermissionMode, format: ApiFormat) -> ApiSessionConfig {
    ApiSessionConfig {
        connection: ApiConnectionConfig {
            format,
            base_url: "https://offline.invalid/v1/".into(),
            api_key: KEY.into(),
            proxy: ProxyPolicy::ForceDirect,
            timeouts: ApiTimeouts::default(),
        },
        vault_root: root.into(),
        model: "requested".into(),
        reasoning_effort: None,
        temperature: None,
        max_tokens: None,
        max_steps: None,
        permission_mode: mode,
        initial_messages: vec![],
    }
}

fn openai(text: &str) -> String {
    sse(
        &json!({"model":"confirmed", "choices":[{"delta":{"content":text},"finish_reason":"stop"}]}),
    ) + "data: [DONE]\n\n"
}

fn sse(value: &Value) -> String {
    format!("data: {value}\n\n")
}

fn anthropic(kind: &str, mut value: Value) -> String {
    value["type"] = json!(kind);
    format!("event: {kind}\r\ndata: {value}\r\n\r\n")
}

fn call(id: &str, name: &str, args: Value) -> String {
    sse(
        &json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"function":{"name":name,"arguments":args.to_string()}}]},"finish_reason":"tool_calls"}]}),
    ) + "data: [DONE]\n\n"
}

fn anthropic_ok() -> String {
    anthropic(
        "message_start",
        json!({"message":{"model":"confirmed","usage":{"input_tokens":1}}}),
    ) + &anthropic(
        "content_block_start",
        json!({"index":0,"content_block":{"type":"text","text":"OK"}}),
    ) + &anthropic("content_block_stop", json!({"index":0}))
        + &anthropic(
            "message_delta",
            json!({"delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}),
        )
        + &anthropic("message_stop", json!({}))
}

fn valid_session_id(value: &str) -> bool {
    value.len() == 36
        && value.starts_with("ses_")
        && value[4..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn header_text<'a>(request: &'a super::client::RecordedRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .get(name)
        .and_then(|value| value.to_str().ok())
}

fn mock(responses: Vec<Value>) -> ApiAgentRuntime {
    ApiAgentRuntime::new_mock(&json!(responses).to_string()).unwrap()
}

fn ready(runtime: &ApiAgentRuntime, config: ApiSessionConfig) -> ApiSessionHandle {
    let session = runtime.start(config).unwrap();
    assert!(matches!(next(&session), Event::Ready { .. }));
    session
}

fn next(session: &ApiSessionHandle) -> Event {
    session.poll_event(WAIT).expect("session event")
}

fn complete(session: &ApiSessionHandle) -> Vec<Event> {
    let until = Instant::now() + WAIT;
    let mut events = Vec::new();
    loop {
        let event = session
            .poll_event(until.saturating_duration_since(Instant::now()))
            .expect("turn completion");
        let done = matches!(&event, Event::TurnFinished { .. });
        events.push(event);
        if done {
            return events;
        }
    }
}

fn assert_status(events: &[Event], expected: TurnStatus) {
    assert!(
        matches!(events.last(), Some(Event::TurnFinished { status, .. }) if *status == expected),
        "{events:?}"
    );
}

#[test]
fn openai_streams_byte_split_text_reasoning_usage_and_tool_calls() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("中文.md"), "# 猫🐈\n").unwrap();
    let first = sse(&json!({"choices":[{"delta":{
        "content":"猫🐈 off", "reasoning_content":"思考📝",
        "tool_calls":[{"index":0,"id":"call_", "function":{"name":"read_", "arguments":"{\"path\":\"中"}}]
    }}]}))
        + &sse(&json!({"choices":[{"delta":{"content":"line-test-secret",
        "tool_calls":[{"index":0,"id":"1","function":{"name":"note","arguments":"文.md\"}"}}]
    }, "finish_reason":"tool_calls"}]}))
        + &sse(
            &json!({"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}),
        )
        + "data: [DONE]\n\n";
    let next = mock(vec![
        json!({"body":first, "chunk_bytes":1, "expect_path":"/v1/chat/completions", "expect_headers":{"authorization":format!("Bearer {KEY}"), "x-api-key":null}}),
        json!({"body":openai("完成"), "chunk_bytes":1}),
    ]);
    let start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    assert!(format!("{start:?}").contains("<redacted>"));
    assert!(!format!("{start:?}").contains(KEY));
    let session = ready(&next, start);
    session.send_turn("Read the test note".into()).unwrap();
    let events = complete(&session);
    assert_status(&events, TurnStatus::Completed);
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            Event::TextDelta { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "猫🐈 <redacted>完成");
    assert!(!format!("{events:?}").contains(KEY));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::ThoughtDelta { delta, .. } if delta == "思考📝"))
    );
    assert!(events.iter().any(|event| matches!(event, Event::ToolUpdated(update) if update.status.as_deref() == Some("completed") && update.content[0].contains("# 猫🐈"))));
    assert!(
        events.iter().any(
            |event| matches!(event, Event::UsageUpdated { usage, .. } if usage.total == Some(5))
        )
    );
    session.close().unwrap();
    assert_eq!(next_event_after_close(&session), Event::Exited);
}

fn next_event_after_close(session: &ApiSessionHandle) -> Event {
    assert_eq!(session.state(), SessionState::Exited);
    next(session)
}

#[test]
fn anthropic_streams_blocks_and_resumes_with_protocol_messages() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("中文.md"), "内容").unwrap();
    fs::write(root.path().join("AGENTS.md"), "保持简短").unwrap();
    let first = anthropic(
        "message_start",
        json!({"message":{"model":"anthropic-test","usage":{"input_tokens":6}}}),
    ) + &anthropic(
        "content_block_start",
        json!({"index":0,"content_block":{"type":"thinking","thinking":""}}),
    ) + &anthropic(
        "content_block_delta",
        json!({"index":0,"delta":{"type":"thinking_delta","thinking":"想法🧠"}}),
    ) + &anthropic(
        "content_block_delta",
        json!({"index":0,"delta":{"type":"signature_delta","signature":"signed"}}),
    ) + &anthropic("content_block_stop", json!({"index":0}))
        + &anthropic(
            "content_block_start",
            json!({"index":1,"content_block":{"type":"tool_use","id":"t1","name":"read_note","input":{}}}),
        )
        + &anthropic(
            "content_block_delta",
            json!({"index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"中"}}),
        )
        + &anthropic(
            "content_block_delta",
            json!({"index":1,"delta":{"type":"input_json_delta","partial_json":"文.md\"}"}}),
        )
        + &anthropic("content_block_stop", json!({"index":1}))
        + &anthropic(
            "message_delta",
            json!({"delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":3}}),
        )
        + &anthropic("message_stop", json!({}));
    let second = anthropic(
        "message_start",
        json!({"message":{"usage":{"input_tokens":12}}}),
    ) + &anthropic(
        "content_block_start",
        json!({"index":0,"content_block":{"type":"text","text":""}}),
    ) + &anthropic(
        "content_block_delta",
        json!({"index":0,"delta":{"type":"text_delta","text":"完成🌿"}}),
    ) + &anthropic("content_block_stop", json!({"index":0}))
        + &anthropic(
            "message_delta",
            json!({"delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}),
        )
        + &anthropic("message_stop", json!({}));
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::Anthropic);
    start.initial_messages = vec![
        ApiHistoryMessage::User {
            text: "original question".into(),
        },
        ApiHistoryMessage::Assistant {
            text: "original answer".into(),
        },
    ];
    let second_request = json!({
        "model":"requested","stream":true,"max_tokens":4096,
        "system": format!("{}\n\nRoot AGENTS.md:\n保持简短", super::session::SYSTEM),
        "tools": definitions(ApiFormat::Anthropic, PermissionMode::ReadOnly),
        "messages": [
            {"role":"user","content":[{"type":"text","text":"original question"}]},
            {"role":"assistant","content":[{"type":"text","text":"original answer"}]},
            {"role":"user","content":[{"type":"text","text":"read it"}]},
            {"role":"assistant","content":[{"type":"thinking","thinking":"想法🧠","signature":"signed"},{"type":"tool_use","id":"t1","name":"read_note","input":{"path":"中文.md"}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"内容","is_error":false}]}
        ],
    });
    let runtime = mock(vec![
        json!({"body":first,"chunk_bytes":1,"expect_path":"/v1/messages", "expect_headers":{"authorization":null, "x-api-key":KEY, "anthropic-version":"2023-06-01"}}),
        json!({"body":second,"chunk_bytes":1,"expect_json":second_request}),
    ]);
    let session = ready(&runtime, start);
    assert_eq!(session.guide_status().bytes_used, "保持简短".len() as u64);
    session.send_turn("read it".into()).unwrap();
    let events = complete(&session);
    assert_status(&events, TurnStatus::Completed);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::TextDelta { delta, .. } if delta == "完成🌿"))
    );
    assert!(events.iter().any(|event| matches!(event, Event::UsageUpdated { usage, .. } if usage.input == Some(18) && usage.output == Some(5))));
}

#[test]
fn explicit_probe_and_models_use_only_the_requested_endpoint() {
    let root = tempfile::tempdir().unwrap();
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    start.connection.base_url = "https://offline.invalid/custom/v1/chat/completions/".into();
    let runtime = mock(vec![
        json!({"body":openai("OK"), "expect_path":"/custom/v1/chat/completions", "expect_json":{
            "model":"requested","stream":true,"stream_options":{"include_usage":true},"max_tokens":16,
            "messages":[{"role":"user","content":"Reply with OK."}]
        }}),
        json!({"body":json!({"data":[{"id":"b"},{"id":"a"},{"id":"b"},{"id":KEY},{"id":"  "}]}).to_string(), "expect_path":"/custom/v1/models", "chunk_bytes":1}),
    ]);
    let result = runtime
        .probe_api(
            start.connection.clone(),
            start.model,
            ApiCancellation::new(),
        )
        .unwrap();
    assert_eq!(result.model, "confirmed");
    assert!(result.capabilities.read_only);
    let models = runtime
        .list_api_models(start.connection, ApiCancellation::new())
        .unwrap();
    assert_eq!(models.models, ["<redacted>", "a", "b"]);
}

#[test]
fn list_api_models_supports_data_models_top_level_and_empty_shapes() {
    let root = tempfile::tempdir().unwrap();
    let start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    let runtime = mock(vec![
        json!({"body":json!({"models":[
            {"id":"deepseek-flash"},
            {"name":"models/deepseek-v4-pro"},
            "plain-model",
            {"id":KEY},
            {"id":"  "}
        ]}).to_string()}),
        json!({"body":json!([
            {"id":"z-model"},
            {"name":"a-model"},
            "m-model",
            KEY
        ]).to_string()}),
        json!({"body":"[]"}),
        json!({"body":json!({"data":[]}).to_string()}),
        json!({"body":json!({"models":[]}).to_string()}),
        json!({"body":"{}"}),
    ]);

    assert_eq!(
        runtime
            .list_api_models(start.connection.clone(), ApiCancellation::new())
            .unwrap()
            .models,
        [
            "<redacted>",
            "deepseek-flash",
            "models/deepseek-v4-pro",
            "plain-model"
        ]
    );
    assert_eq!(
        runtime
            .list_api_models(start.connection.clone(), ApiCancellation::new())
            .unwrap()
            .models,
        ["<redacted>", "a-model", "m-model", "z-model"]
    );
    for _ in 0..3 {
        assert!(
            runtime
                .list_api_models(start.connection.clone(), ApiCancellation::new())
                .unwrap()
                .models
                .is_empty()
        );
    }
    assert_eq!(
        runtime.list_api_models(start.connection, ApiCancellation::new()),
        Err(ApiError::ProtocolError)
    );
}

#[test]
fn http_sse_failures_and_timeouts_use_stable_safe_keys() {
    let root = tempfile::tempdir().unwrap();
    for (status, body, expected) in [
        (401, KEY, ApiError::AuthRequired),
        (403, KEY, ApiError::AuthRequired),
        (429, KEY, ApiError::RateLimited),
        (400, KEY, ApiError::InvalidConfig),
        (404, KEY, ApiError::InvalidConfig),
        (422, KEY, ApiError::InvalidConfig),
        (
            400,
            r#"{"error":{"message":"tools are not supported for this model"}}"#,
            ApiError::ToolsUnsupported,
        ),
        (
            422,
            r#"{"error":{"message":"function calling unsupported"}}"#,
            ApiError::ToolsUnsupported,
        ),
        (500, KEY, ApiError::NetworkError),
    ] {
        let runtime = mock(vec![json!({"status":status,"body":body})]);
        let session = ready(
            &runtime,
            config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi),
        );
        session.send_turn("request".into()).unwrap();
        let events = complete(&session);
        assert_status(&events, TurnStatus::Failed);
        assert!(events.contains(&Event::Error {
            turn: Some(crate::TurnId(1)),
            error: expected
        }));
        assert!(!format!("{events:?}").contains(KEY));
    }
    let response = anthropic(
        "error",
        json!({"error":{"type":"authentication_error","message":KEY}}),
    );
    let runtime = mock(vec![json!({"body":response})]);
    let start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::Anthropic);
    assert_eq!(
        runtime.probe_api(start.connection, start.model, ApiCancellation::new()),
        Err(ApiError::AuthRequired)
    );
    let runtime = mock(vec![json!({"body":openai("OK"),"delay_ms":1000})]);
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    start.connection.timeouts.first_byte = Duration::from_millis(25);
    assert_eq!(
        runtime.probe_api(start.connection, start.model, ApiCancellation::new()),
        Err(ApiError::Timeout)
    );
    let runtime = mock(vec![
        json!({"body":openai("OK"),"chunk_bytes":64,"chunk_delay_ms":30}),
    ]);
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    start.connection.timeouts.first_byte = Duration::from_secs(1);
    start.connection.timeouts.idle = Duration::from_millis(5);
    assert_eq!(
        runtime.probe_api(start.connection, start.model, ApiCancellation::new()),
        Err(ApiError::Timeout)
    );
}

#[test]
fn requests_send_user_agent_and_only_posts_send_session_id() {
    let root = tempfile::tempdir().unwrap();
    let user_agent = format!("Hortus/{}", env!("CARGO_PKG_VERSION"));
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);

    start.connection.base_url = "https://headers-complete.invalid/v1/".into();
    let runtime = mock(vec![json!({"body": openai("OK")})]);
    let session = ready(&runtime, start.clone());
    session.send_turn("request".into()).unwrap();
    assert_status(&complete(&session), TurnStatus::Completed);
    session.close().unwrap();
    let recorded = take_recorded_requests("headers-complete.invalid");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].path, "/v1/chat/completions");
    assert_eq!(
        header_text(&recorded[0], "user-agent"),
        Some(user_agent.as_str())
    );
    let session_id = header_text(&recorded[0], "x-session-id").unwrap();
    assert!(valid_session_id(session_id));

    let mut connection = start.connection.clone();
    connection.base_url = "https://headers-probe.invalid/v1/".into();
    let runtime = mock(vec![json!({"body": openai("OK")})]);
    let result = runtime
        .probe_api(connection, start.model.clone(), ApiCancellation::new())
        .unwrap();
    assert_eq!(result.model, "confirmed");
    let recorded = take_recorded_requests("headers-probe.invalid");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].path, "/v1/chat/completions");
    assert_eq!(
        header_text(&recorded[0], "user-agent"),
        Some(user_agent.as_str())
    );
    assert!(valid_session_id(
        header_text(&recorded[0], "x-session-id").unwrap()
    ));

    let mut connection = start.connection.clone();
    connection.base_url = "https://headers-models.invalid/v1/".into();
    let runtime = mock(vec![
        json!({"body":json!({"data":[{"id":"m"}]}).to_string()}),
    ]);
    let models = runtime
        .list_api_models(connection, ApiCancellation::new())
        .unwrap();
    assert_eq!(models.models, ["m"]);
    let recorded = take_recorded_requests("headers-models.invalid");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].path, "/v1/models");
    assert_eq!(
        header_text(&recorded[0], "user-agent"),
        Some(user_agent.as_str())
    );
    assert_eq!(header_text(&recorded[0], "x-session-id"), None);
}

#[test]
fn session_id_is_stable_within_a_session_and_unique_across_sessions_and_probes() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("note.md"), "ok").unwrap();
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    start.connection.base_url = "https://session-stability.invalid/v1/".into();
    let runtime = mock(vec![
        json!({"body": call("call_1", "read_note", json!({"path":"note.md"}))}),
        json!({"body": openai("first done")}),
        json!({"body": openai("second done")}),
    ]);
    let session = ready(&runtime, start.clone());
    session.send_turn("read it".into()).unwrap();
    assert_status(&complete(&session), TurnStatus::Completed);
    session.send_turn("again".into()).unwrap();
    assert_status(&complete(&session), TurnStatus::Completed);
    session.close().unwrap();
    let recorded = take_recorded_requests("session-stability.invalid");
    assert_eq!(recorded.len(), 3);
    let ids: Vec<_> = recorded
        .iter()
        .map(|request| header_text(request, "x-session-id").unwrap().to_owned())
        .collect();
    assert!(ids.iter().all(|id| valid_session_id(id)));
    assert!(ids.windows(2).all(|pair| pair[0] == pair[1]));

    let mut second_start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    second_start.connection.base_url = "https://session-isolation.invalid/v1/".into();
    let second_runtime = mock(vec![json!({"body": openai("OK")})]);
    let second = ready(&second_runtime, second_start);
    second.send_turn("request".into()).unwrap();
    assert_status(&complete(&second), TurnStatus::Completed);
    second.close().unwrap();
    let second_recorded = take_recorded_requests("session-isolation.invalid");
    assert_eq!(second_recorded.len(), 1);
    let second_id = header_text(&second_recorded[0], "x-session-id").unwrap();
    assert!(valid_session_id(second_id));
    assert_ne!(second_id, ids[0]);

    let mut connection = start.connection.clone();
    connection.base_url = "https://session-probes.invalid/v1/".into();
    let probe_runtime = mock(vec![
        json!({"body": openai("OK")}),
        json!({"body": openai("OK")}),
    ]);
    probe_runtime
        .probe_api(
            connection.clone(),
            start.model.clone(),
            ApiCancellation::new(),
        )
        .unwrap();
    probe_runtime
        .probe_api(connection, start.model, ApiCancellation::new())
        .unwrap();
    let probe_recorded = take_recorded_requests("session-probes.invalid");
    assert_eq!(probe_recorded.len(), 2);
    let probe_ids: Vec<_> = probe_recorded
        .iter()
        .map(|request| header_text(request, "x-session-id").unwrap().to_owned())
        .collect();
    assert!(probe_ids.iter().all(|id| valid_session_id(id)));
    assert_ne!(probe_ids[0], probe_ids[1]);
    assert_ne!(probe_ids[0], ids[0]);
    assert_ne!(probe_ids[0], second_id);
    assert_ne!(probe_ids[1], ids[0]);
    assert_ne!(probe_ids[1], second_id);
}

#[test]
fn url_normalization_handles_anthropic_subpaths_and_explicit_endpoints() {
    let root = tempfile::tempdir().unwrap();
    for (format, base_url, expected_path) in [
        (
            ApiFormat::Anthropic,
            "https://offline.invalid/inference/go/anthropic",
            "/inference/go/anthropic/v1/messages",
        ),
        (
            ApiFormat::Anthropic,
            "https://offline.invalid/inference/go/anthropic/v1",
            "/inference/go/anthropic/v1/messages",
        ),
        (
            ApiFormat::Anthropic,
            "https://offline.invalid",
            "/v1/messages",
        ),
        (
            ApiFormat::Anthropic,
            "https://offline.invalid/custom/messages",
            "/custom/messages",
        ),
        (
            ApiFormat::OpenAi,
            "https://offline.invalid/v1beta/openai",
            "/v1beta/openai/chat/completions",
        ),
    ] {
        let mut start = config(root.path(), PermissionMode::ReadOnly, format);
        start.connection.base_url = base_url.into();
        let body = if format == ApiFormat::Anthropic {
            anthropic_ok()
        } else {
            openai("OK")
        };
        let runtime = mock(vec![json!({"body": body, "expect_path": expected_path})]);
        let result = runtime
            .probe_api(start.connection, start.model, ApiCancellation::new())
            .unwrap();
        assert_eq!(result.model, "confirmed");
    }
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::Anthropic);
    start.connection.base_url = "https://offline.invalid/inference/go/anthropic".into();
    let runtime = mock(vec![
        json!({"body":json!({"data":[{"id":"m"}]}).to_string(), "expect_path":"/inference/go/anthropic/v1/models"}),
    ]);
    let models = runtime
        .list_api_models(start.connection, ApiCancellation::new())
        .unwrap();
    assert_eq!(models.models, ["m"]);
}

#[test]
fn quota_and_rate_limit_errors_map_to_rate_limited_without_echoing_key() {
    let root = tempfile::tempdir().unwrap();
    for (status, marker) in [
        (400, "monthly allowance exceeded"),
        (422, "quota_exceeded on this plan"),
    ] {
        let body = json!({"error":{"message":format!("{marker}: {KEY}")}}).to_string();
        let runtime = mock(vec![json!({"status":status,"body":body})]);
        let session = ready(
            &runtime,
            config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi),
        );
        session.send_turn("request".into()).unwrap();
        let events = complete(&session);
        assert_status(&events, TurnStatus::Failed);
        assert!(
            events.contains(&Event::Error {
                turn: Some(crate::TurnId(1)),
                error: ApiError::RateLimited,
            }),
            "{events:?}"
        );
        assert!(!format!("{events:?}").contains(KEY));
        session.close().unwrap();
    }
    for (status, marker) in [(400, "rate limit exceeded"), (422, "too many requests")] {
        let body = json!({"error":{"message":format!("{marker}: {KEY}")}}).to_string();
        let runtime = mock(vec![json!({"status":status,"body":body})]);
        let start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
        let result = runtime.probe_api(start.connection, start.model, ApiCancellation::new());
        let error = result.unwrap_err();
        assert_eq!(error, ApiError::RateLimited);
        assert!(!format!("{error:?}").contains(KEY));
    }
}

#[test]
fn cancellation_interrupts_an_in_flight_stream_and_an_explicit_probe() {
    let root = tempfile::tempdir().unwrap();
    let start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    let runtime = mock(vec![
        json!({"body":openai("OK"),"delay_ms":5000}),
        json!({"body":openai("OK"),"delay_ms":5000}),
    ]);
    let session = ready(&runtime, start.clone());
    let turn = session.send_turn("wait".into()).unwrap();
    assert!(matches!(next(&session), Event::TurnStarted { .. }));
    assert_eq!(session.send_turn("busy".into()), Err(ApiError::TurnBusy));
    let beginning = Instant::now();
    session.cancel_turn(turn).unwrap();
    assert_status(&complete(&session), TurnStatus::Cancelled);
    assert!(beginning.elapsed() < Duration::from_millis(500));
    let cancel = ApiCancellation::new();
    let worker = {
        let cancel = cancel.clone();
        thread::spawn(move || runtime.probe_api(start.connection, start.model, cancel))
    };
    thread::sleep(Duration::from_millis(25));
    let beginning = Instant::now();
    cancel.cancel();
    assert_eq!(worker.join().unwrap(), Err(ApiError::Cancelled));
    assert!(beginning.elapsed() < Duration::from_millis(500));
}

#[test]
fn guide_reads_only_the_regular_top_level_file_and_counts_utf8_bytes() {
    let root = tempfile::tempdir().unwrap();
    let agents = root.path().join("AGENTS.md");
    fs::create_dir(root.path().join("sub")).unwrap();
    fs::write(root.path().join("sub/AGENTS.md"), "nested").unwrap();
    fs::write(root.path().join("CLAUDE.md"), "other").unwrap();
    assert!(!guide::load(root.path()).unwrap().1.loaded);
    assert!(!agents.exists());
    fs::create_dir(&agents).unwrap();
    assert!(!guide::load(root.path()).unwrap().1.loaded);
    fs::remove_dir(&agents).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("sub/AGENTS.md", &agents).unwrap();
        assert!(!guide::load(root.path()).unwrap().1.loaded);
        assert!(agents.is_symlink());
        fs::remove_file(&agents).unwrap();
    }
    fs::write(&agents, "指南🐈").unwrap();
    assert_eq!(
        guide::load(root.path()).unwrap(),
        (
            "指南🐈".into(),
            ApiGuideStatus {
                loaded: true,
                truncated: false,
                bytes_used: 10
            }
        )
    );
    let content = format!("{}🐈", "a".repeat(32 * 1024 - 1));
    fs::write(&agents, &content).unwrap();
    let (system, status) = guide::load(root.path()).unwrap();
    assert_eq!(
        status,
        ApiGuideStatus {
            loaded: true,
            truncated: true,
            bytes_used: 32 * 1024 - 1
        }
    );
    assert!(system.ends_with("[Truncated: AGENTS.md exceeded 32 KB limit]"));
    assert!(!system.contains('�'));
    assert_eq!(fs::read_to_string(&agents).unwrap(), content);
}

#[test]
fn interactive_approval_remembers_only_allow_always_in_this_session() {
    let root = tempfile::tempdir().unwrap();
    let replies = ["once.md", "denied.md", "remembered.md", "automatic.md"]
        .into_iter()
        .flat_map(|path| {
            [
                json!({"body":call(path,"create_note",json!({"path":path,"content":"body"}))}),
                json!({"body":openai("done")}),
            ]
        })
        .collect();
    let session = ready(
        &mock(replies),
        config(root.path(), PermissionMode::Interactive, ApiFormat::OpenAi),
    );
    for (path, decision) in [
        ("once.md", ApprovalDecision::AllowOnce),
        ("denied.md", ApprovalDecision::Deny),
        ("remembered.md", ApprovalDecision::AllowAlways),
    ] {
        session.send_turn("request".into()).unwrap();
        let id = loop {
            if let Event::ApprovalRequested(request) = next(&session) {
                break request.id;
            }
        };
        assert_eq!(session.state(), SessionState::AwaitingApproval);
        assert!(!root.path().join(path).exists());
        session.resolve_approval(id, decision).unwrap();
        assert_eq!(
            session.resolve_approval(id, decision),
            Err(ApiError::ApprovalExpired)
        );
        assert_status(&complete(&session), TurnStatus::Completed);
        assert_eq!(
            root.path().join(path).exists(),
            decision != ApprovalDecision::Deny
        );
    }
    session.send_turn("use saved approval".into()).unwrap();
    let events = complete(&session);
    assert_status(&events, TurnStatus::Completed);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::ApprovalRequested(_)))
    );
    assert!(root.path().join("automatic.md").exists());

    let runtime = mock(vec![
        json!({"body":call("fresh","create_note",json!({"path":"fresh.md","content":"cancel"}))}),
    ]);
    let fresh = ready(
        &runtime,
        config(root.path(), PermissionMode::Interactive, ApiFormat::OpenAi),
    );
    let turn = fresh.send_turn("fresh session".into()).unwrap();
    let id = loop {
        if let Event::ApprovalRequested(request) = next(&fresh) {
            break request.id;
        }
    };
    fresh.cancel_turn(turn).unwrap();
    let events = complete(&fresh);
    assert!(events.contains(&Event::ApprovalResolved {
        id,
        disposition: ApprovalDisposition::Cancelled
    }));
    assert_status(&events, TurnStatus::Cancelled);
    assert!(!root.path().join("fresh.md").exists());
}

#[test]
fn read_only_hides_and_blocks_writes_auto_approve_executes_and_steps_stop() {
    let root = tempfile::tempdir().unwrap();
    for format in [ApiFormat::OpenAi, ApiFormat::Anthropic] {
        let read = definitions(format, PermissionMode::ReadOnly);
        assert_eq!(read.len(), 8);
        for name in [
            "create_note",
            "edit_note",
            "write_note",
            "move_note",
            "delete_note",
        ] {
            assert!(!json!(read).to_string().contains(name));
        }
        assert_eq!(definitions(format, PermissionMode::AutoApprove).len(), 13);
    }
    let input = json!({"path":"new.md","content":"body"});
    let vault = VaultTools::new(root.path().into(), None).unwrap();
    assert!(
        vault
            .execute(
                Tool::CreateNote,
                &input,
                PermissionMode::ReadOnly,
                &ApiCancellation::new()
            )
            .is_err()
    );
    for mode in [PermissionMode::ReadOnly, PermissionMode::AutoApprove] {
        let runtime = mock(vec![
            json!({"body":call("test","create_note",input.clone())}),
            json!({"body":openai("done")}),
        ]);
        let session = ready(&runtime, config(root.path(), mode, ApiFormat::OpenAi));
        session.send_turn("test".into()).unwrap();
        let events = complete(&session);
        assert_status(&events, TurnStatus::Completed);
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::ApprovalRequested(_)))
        );
        assert_eq!(
            root.path().join("new.md").exists(),
            mode == PermissionMode::AutoApprove
        );
    }
    let runtime = mock(
        (0..32)
            .map(|i| json!({"body":call(&format!("call-{i}"),"list_files",json!({}))}))
            .collect(),
    );
    let mut start = config(root.path(), PermissionMode::AutoApprove, ApiFormat::OpenAi);
    start.max_steps = Some(99);
    let session = ready(&runtime, start);
    session.send_turn("test the cap".into()).unwrap();
    let events = complete(&session);
    assert_status(&events, TurnStatus::Failed);
    assert!(events.contains(&Event::Error {
        turn: Some(crate::TurnId(1)),
        error: ApiError::StepLimit
    }));
    assert_eq!(events.iter().filter(|event| matches!(event, Event::ToolUpdated(update) if update.status.as_deref() == Some("completed"))).count(), 31);
}

#[test]
fn changes_model_and_reasoning_between_turns_and_resends_local_history() {
    let root = tempfile::tempdir().unwrap();
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    start.initial_messages = vec![
        ApiHistoryMessage::User {
            text: "previous".into(),
        },
        ApiHistoryMessage::Assistant {
            text: "answer".into(),
        },
    ];
    let messages = [
        json!({"role":"system","content":super::session::SYSTEM}),
        json!({"role":"user","content":"previous"}),
        json!({"role":"assistant","content":"answer"}),
        json!({"role":"user","content":"first"}),
        json!({"role":"assistant","content":"first answer"}),
        json!({"role":"user","content":"second"}),
    ];
    let runtime = mock(vec![
        json!({"body":openai("first answer"), "expect_json":{
            "model":"requested","stream":true,"stream_options":{"include_usage":true},
            "messages":messages[..4], "tools":definitions(ApiFormat::OpenAi, PermissionMode::ReadOnly)
        }}),
        json!({"body":openai("second answer"),"expect_json":{
            "model":"changed","stream":true,"stream_options":{"include_usage":true},"reasoning_effort":"high",
            "messages":messages, "tools":definitions(ApiFormat::OpenAi, PermissionMode::ReadOnly)
        }}),
    ]);
    let session = ready(&runtime, start);
    session.send_turn("first".into()).unwrap();
    assert_status(&complete(&session), TurnStatus::Completed);
    session.set_model("changed").unwrap();
    session.set_reasoning_effort(Some("high".into())).unwrap();
    session.send_turn("second".into()).unwrap();
    assert_status(&complete(&session), TurnStatus::Completed);
}

#[test]
fn invalid_generation_and_connection_config_do_not_contact_network() {
    let root = tempfile::tempdir().unwrap();
    let runtime = mock(vec![]);
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    start.model.clear();
    assert!(matches!(runtime.start(start), Err(ApiError::InvalidConfig)));
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    start.connection.api_key.clear();
    assert!(matches!(
        runtime.start(start.clone()),
        Err(ApiError::AuthRequired)
    ));
    start.connection.base_url = "http://[::1]:8080/".into();
    assert!(runtime.start(start).is_ok());
    let mut start = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    start.connection.proxy =
        ProxyPolicy::ForceProxy(ProxyEndpoint::new("socks5h://127.0.0.1:1080"));
    assert!(runtime.start(start).is_ok());
}

#[test]
fn read_tools_cover_visible_text_unicode_search_graph_and_diagrams() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::create_dir_all(dir.join("notes")).unwrap();
    fs::write(dir.join("notes/甲.md"), "# 甲🐈\n\n你好 Markdown #猫\n\n[[乙]] [[丢失]]\n\n```mermaid\nflowchart TD\nA --> B\n```\n").unwrap();
    fs::write(dir.join("乙.md"), "# 乙\n\n[[notes/甲]] #猫\n").unwrap();
    fs::write(dir.join("plain.txt"), "你好 plain text\n").unwrap();
    fs::write(dir.join("bad.mmd"), "this-is-not-a-valid-diagram\n").unwrap();
    fs::write(dir.join(".hidden.md"), "hidden").unwrap();
    let vault = VaultTools::new(dir.into(), None).unwrap();
    let cancel = ApiCancellation::new();
    let run = |tool, args| vault.execute(tool, &args, PermissionMode::ReadOnly, &cancel);

    assert_eq!(
        run(Tool::ListFiles, json!({"prefix":"notes/", "suffix":".md"})).unwrap(),
        "notes/甲.md"
    );
    let files = run(Tool::ListFiles, json!({})).unwrap();
    assert!(files.contains("plain.txt"));
    assert!(!files.contains(".hidden.md"));
    assert!(run(Tool::ListFiles, json!({"prefix":"plain.txt"})).is_err());
    assert_eq!(
        run(
            Tool::ReadNote,
            json!({"path":"notes/甲.md","start_line":2,"end_line":3})
        )
        .unwrap(),
        "2: \n3: 你好 Markdown #猫\n"
    );
    assert!(
        run(
            Tool::ReadNote,
            json!({"path":"notes/甲.md","start_line":3,"end_line":2})
        )
        .is_err()
    );

    let hits = run(Tool::SearchNotes, json!({"query":"你好"})).unwrap();
    assert!(hits.contains("notes/甲.md") && hits.contains("plain.txt"));
    assert!(run(Tool::SearchNotes, json!({"query":" "})).is_err());
    let links = run(Tool::Backlinks, json!({"path":"notes/甲.md"})).unwrap();
    assert!(links.contains("乙.md") && links.contains("丢失"));
    assert!(run(Tool::Backlinks, json!({"path":"missing.md"})).is_err());
    assert_eq!(
        run(Tool::Outline, json!({"path":"notes/甲.md"})).unwrap(),
        r#"[{"level":1,"line":1,"title":"甲🐈"}]"#
    );
    assert!(run(Tool::Outline, json!({"path":"plain.txt"})).is_err());
    let tags = run(Tool::Tags, json!({})).unwrap();
    assert!(tags.contains("\"count\":2"));
    assert_eq!(
        run(Tool::Tags, json!({"tag":"#猫"})).unwrap(),
        r#"["notes/甲.md","乙.md"]"#
    );
    assert_eq!(run(Tool::Tags, json!({"tag":"absent"})).unwrap(), "[]");
    assert!(run(Tool::Tags, json!({"tag":5})).is_err());
    let broken = run(Tool::BrokenLinks, json!({})).unwrap();
    assert!(broken.contains("丢失"));
    assert!(run(Tool::BrokenLinks, json!({"path":"ignored"})).is_err());
    assert!(
        run(
            Tool::MermaidCheck,
            json!({"source":"flowchart TD\nA --> B"})
        )
        .unwrap()
        .contains("\"valid\":true")
    );
    assert!(
        run(Tool::MermaidCheck, json!({"path":"notes/甲.md"}))
            .unwrap()
            .contains("\"valid\":true")
    );
    assert!(
        run(Tool::MermaidCheck, json!({"path":"bad.mmd"}))
            .unwrap()
            .contains("\"valid\":false")
    );
    assert!(
        run(
            Tool::MermaidCheck,
            json!({"path":"plain.txt","source":"flowchart TD"})
        )
        .is_err()
    );

    fs::write(dir.join("long.md"), "🍃".repeat(33_000)).unwrap();
    let output = run(Tool::ReadNote, json!({"path":"long.md"})).unwrap();
    assert!(output.len() <= 65_536);
    assert!(output.ends_with("[Tool output truncated at 64 KB]"));
    assert!(!output.contains('�'));
}

#[test]
fn write_tools_are_exclusive_rewrite_both_link_kinds_and_refuse_unsafe_paths() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("outside.md"), "outside").unwrap();
    fs::create_dir(dir.join("new")).unwrap();
    fs::create_dir(dir.join(".git")).unwrap();
    fs::create_dir(dir.join(".hidden")).unwrap();
    fs::create_dir(dir.join("directory.md")).unwrap();
    fs::write(dir.join(".git/secret.md"), "hidden").unwrap();
    fs::write(dir.join(".hidden/item.md"), "hidden").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(outside.path(), dir.join("outside")).unwrap();
        symlink(outside.path().join("outside.md"), dir.join("symlink.md")).unwrap();
    }
    let vault = VaultTools::new(dir.into(), None).unwrap();
    let cancel = ApiCancellation::new();
    let run = |tool, args| vault.execute(tool, &args, PermissionMode::AutoApprove, &cancel);
    for path in [
        "../outside.md",
        "/outside.md",
        ".git/secret.md",
        ".hidden/item.md",
        "new/../secret.md",
        "symlink.md",
        "outside/outside.md",
        "directory.md",
    ] {
        assert!(run(Tool::ReadNote, json!({"path":path})).is_err(), "{path}");
        assert!(
            run(Tool::DeleteNote, json!({"path":path})).is_err(),
            "{path}"
        );
        assert!(
            run(
                Tool::WriteNote,
                json!({"path":path,"content":"cannot write"})
            )
            .is_err(),
            "{path}"
        );
    }
    for path in ["../created.md", ".git/new.md", "outside/new.md", "bad.bin"] {
        assert!(
            run(Tool::CreateNote, json!({"path":path,"content":"refuse"})).is_err(),
            "{path}"
        );
    }
    assert!(
        run(
            Tool::CreateNote,
            json!({"path":"big.txt","content":"x".repeat(4 * 1024 * 1024 + 1)})
        )
        .is_err()
    );
    run(
        Tool::CreateNote,
        json!({"path":"old.md","content":"# Old\n\npart\npart\n[other](source.md)\n"}),
    )
    .unwrap();
    assert!(
        run(
            Tool::CreateNote,
            json!({"path":"old.md","content":"cannot overwrite"})
        )
        .is_err()
    );
    assert!(
        run(
            Tool::EditNote,
            json!({"path":"old.md","old_text":"part","new_text":"piece"})
        )
        .is_err()
    );
    assert!(
        run(
            Tool::EditNote,
            json!({"path":"old.md","old_text":"absent","new_text":"piece"})
        )
        .is_err()
    );
    let edit = run(
        Tool::EditNote,
        json!({"path":"old.md","old_text":"part","new_text":"piece","replace_all":true}),
    )
    .unwrap();
    assert!(edit.contains("\"start_line\":3") && edit.contains("\"end_line\":4"));
    run(
        Tool::EditNote,
        json!({"path":"old.md","old_text":"# Old","new_text":"# New"}),
    )
    .unwrap();
    assert!(
        fs::read_to_string(dir.join("old.md"))
            .unwrap()
            .starts_with("# New\n\npiece\npiece\n")
    );
    run(
        Tool::CreateNote,
        json!({"path":"source.md","content":"placeholder"}),
    )
    .unwrap();
    let links = "\u{feff}# Source\r\n\r\n[[old]] [Open](old.md#New \"title\") [Ref][old-link]\r\n\n[old-link]: <old.md#New> \"title\"\n";
    fs::write(dir.join("source.md"), links).unwrap();
    for new in [
        "source.md",
        ".git/hidden.md",
        "outside/new.md",
        "../outside.md",
    ] {
        assert!(run(Tool::MoveNote, json!({"path":"old.md","new_path":new})).is_err());
    }
    run(
        Tool::MoveNote,
        json!({"path":"old.md","new_path":"new/New name.md"}),
    )
    .unwrap();
    assert!(!dir.join("old.md").exists());
    let moved = fs::read_to_string(dir.join("new/New name.md")).unwrap();
    assert!(moved.contains("[other](../source.md)"));
    assert_eq!(
        fs::read_to_string(dir.join("source.md")).unwrap(),
        "\u{feff}# Source\r\n\r\n[[New name]] [Open](new/New%20name.md#New \"title\") [Ref][old-link]\r\n\n[old-link]: <new/New%20name.md#New> \"title\"\n"
    );
    run(
        Tool::WriteNote,
        json!({"path":"new/New name.md","content":"new body"}),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("new/New name.md")).unwrap(),
        "new body"
    );
    run(Tool::DeleteNote, json!({"path":"new/New name.md"})).unwrap();
    assert!(!dir.join("new/New name.md").exists());
    assert!(run(Tool::DeleteNote, json!({"path":"new/New name.md"})).is_err());
    assert_eq!(
        fs::read_to_string(outside.path().join("outside.md")).unwrap(),
        "outside"
    );
    assert!(!outside.path().join("new.md").exists());
}

#[test]
fn a_partial_move_rolls_back_links_when_a_later_note_cannot_be_written() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::write(dir.join("old.md"), "# Original").unwrap();
    let before = "[[old]] [old](old.md)\n";
    fs::write(dir.join("a.md"), before).unwrap();
    fs::write(dir.join("z.md"), before).unwrap();
    let mut permissions = fs::metadata(dir.join("z.md")).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(dir.join("z.md"), permissions).unwrap();
    let vault = VaultTools::new(dir.into(), None).unwrap();
    let result = vault.execute(
        Tool::MoveNote,
        &json!({"path":"old.md", "new_path":"new.md"}),
        PermissionMode::AutoApprove,
        &ApiCancellation::new(),
    );
    assert!(result.is_err());
    assert!(!dir.join("new.md").exists());
    assert_eq!(
        fs::read_to_string(dir.join("old.md")).unwrap(),
        "# Original"
    );
    assert_eq!(fs::read_to_string(dir.join("a.md")).unwrap(), before);
    assert_eq!(fs::read_to_string(dir.join("z.md")).unwrap(), before);
}

#[test]
fn sse_buffer_rejects_invalid_utf8_and_oversized_streams() {
    use super::sse::{MAX_BYTES, SseDecoder};
    let mut decoder = SseDecoder::default();
    assert_eq!(
        decoder.feed(b"data: \xff\n\n", |_, _| unreachable!()),
        Err(ApiError::ProtocolError)
    );
    let mut decoder = SseDecoder::default();
    assert_eq!(
        decoder.feed(&vec![b'a'; MAX_BYTES + 1], |_, _| unreachable!()),
        Err(ApiError::ProtocolError)
    );
}

#[test]
fn write_tools_protect_root_agents_md_case_insensitively_while_reads_stay_allowed() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::write(dir.join("AGENTS.md"), "keep me intact").unwrap();
    fs::write(dir.join("note.md"), "hello").unwrap();
    let vault = VaultTools::new(dir.into(), None).unwrap();
    let cancel = ApiCancellation::new();
    let run = |tool, args| vault.execute(tool, &args, PermissionMode::AutoApprove, &cancel);

    assert_eq!(
        run(Tool::ReadNote, json!({"path":"AGENTS.md"})).unwrap(),
        "keep me intact"
    );
    for variant in ["AGENTS.md", "agents.md", "AGENTS.MD", "Agents.Md"] {
        for (tool, args) in [
            (Tool::CreateNote, json!({"path":variant, "content":"bad"})),
            (Tool::WriteNote, json!({"path":variant, "content":"bad"})),
            (
                Tool::EditNote,
                json!({"path":variant, "old_text":"keep", "new_text":"drop"}),
            ),
            (
                Tool::MoveNote,
                json!({"path":variant, "new_path":"moved.md"}),
            ),
            (
                Tool::MoveNote,
                json!({"path":"note.md", "new_path":variant}),
            ),
            (Tool::DeleteNote, json!({"path":variant})),
        ] {
            assert_eq!(
                run(tool, args).unwrap_err().to_string(),
                "tool.protected_path",
                "{tool:?} {variant}"
            );
        }
    }
    assert_eq!(
        fs::read_to_string(dir.join("AGENTS.md")).unwrap(),
        "keep me intact"
    );
    assert_eq!(fs::read_to_string(dir.join("note.md")).unwrap(), "hello");
    assert!(!dir.join("moved.md").exists());
}

#[test]
fn remote_plaintext_http_with_api_key_is_rejected() {
    let root = tempfile::tempdir().unwrap();
    let runtime = mock(vec![]);
    let mut remote = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    remote.connection.base_url = "http://api.example.com/v1".into();
    assert!(matches!(
        runtime.start(remote),
        Err(ApiError::InvalidConfig)
    ));

    let mut local = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    local.connection.base_url = "http://127.0.0.1:11434/v1".into();
    assert!(runtime.start(local).is_ok());

    let mut localhost = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    localhost.connection.base_url = "http://localhost:11434/v1".into();
    assert!(runtime.start(localhost).is_ok());

    let mut ipv6 = config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi);
    ipv6.connection.base_url = "http://[::1]:11434/v1".into();
    assert!(runtime.start(ipv6).is_ok());
}

#[test]
fn sse_eof_flush_duplicate_tool_identity_stop_with_calls_and_reasoning_fallback() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("doc.md"), "ok").unwrap();
    let first = format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{
            "reasoning_content":"",
            "reasoning":"fallback thought",
            "tool_calls":[{"index":0,"id":"c1","function":{"name":"read_note","arguments":"{\"path\":"}}]
        }}]})
    ) + &format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{
            "tool_calls":[{"index":0,"id":"c1","function":{"name":"read_note","arguments":"\"doc.md\"}"}}]
        },"finish_reason":"stop"}]})
    ) + "data: [DONE]"; // No trailing blank line at EOF.
    let runtime = mock(vec![
        json!({"body":first}),
        json!({"body":format!("data: {}", json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}))}),
    ]);
    let session = ready(
        &runtime,
        config(root.path(), PermissionMode::ReadOnly, ApiFormat::OpenAi),
    );
    session.send_turn("go".into()).unwrap();
    let events = complete(&session);
    assert_status(&events, TurnStatus::Completed);
    assert!(events.iter().any(
        |event| matches!(event, Event::ThoughtDelta { delta, .. } if delta == "fallback thought")
    ));
    assert!(events.iter().any(|event| matches!(
        event,
        Event::ToolUpdated(update)
            if update.kind.as_deref() == Some("read_note")
                && update.status.as_deref() == Some("completed")
    )));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::TextDelta { delta, .. } if delta == "done"))
    );
}

#[test]
fn redact_delta_flush_redacts_api_key_prefix_without_leaking() {
    let key = "sk-live-1234567890";
    let mut pending = String::new();
    let out = model::redact_delta(&mut pending, "token: sk-live-", key, false);
    assert_eq!(out, "token: ");
    let flushed = model::redact_delta(&mut pending, "", key, true);
    assert_eq!(flushed, "[REDACTED]");
    assert!(!flushed.contains("sk-live-"));

    let mut short_pending = String::new();
    let short_out = model::redact_delta(&mut short_pending, "word sk", key, false);
    assert_eq!(short_out, "word ");
    assert_eq!(model::redact_delta(&mut short_pending, "", key, true), "sk");
}

#[test]
fn concurrent_close_waits_for_worker_exit_and_mode_switch_does_not_block() {
    use std::sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    struct ResetHooks;
    impl Drop for ResetHooks {
        fn drop(&mut self) {
            super::session::test_hooks::install(None);
            tools::test_hooks::install(None);
        }
    }
    let root = tempfile::tempdir().unwrap();
    let vault = root.path().join("core160a-close-vault");
    fs::create_dir(&vault).unwrap();
    let slow_path = "core160a-close-slow.md";
    fs::write(vault.join(slow_path), "before\n").unwrap();
    let runtime = mock(vec![
        json!({"body":call(
            "slow-write",
            "write_note",
            json!({"path":slow_path, "content":"after\n"})
        )}),
        json!({"body":openai("done")}),
    ]);
    let worker_exited = Arc::new(AtomicBool::new(false));
    let exit_flag = Arc::clone(&worker_exited);
    let exit_root = fs::canonicalize(&vault).unwrap();
    super::session::test_hooks::install(Some(Arc::new(move |root: &Path| {
        if root == exit_root {
            exit_flag.store(true, Ordering::Release);
        }
    })));
    let entered = Arc::new((Mutex::new(false), Condvar::new()));
    let entered_hook = Arc::clone(&entered);
    tools::test_hooks::install(Some(Arc::new(move |tool, input| {
        if tool == Tool::WriteNote && input["path"].as_str() == Some(slow_path) {
            let (lock, wake) = &*entered_hook;
            *lock.lock().unwrap_or_else(|error| error.into_inner()) = true;
            wake.notify_all();
            thread::sleep(Duration::from_millis(200));
        }
    })));
    let _reset = ResetHooks;
    let session = ready(
        &runtime,
        config(&vault, PermissionMode::AutoApprove, ApiFormat::OpenAi),
    );
    session.send_turn("slow write".into()).unwrap();
    assert!(matches!(next(&session), Event::TurnStarted { .. }));
    {
        let (lock, wake) = &*entered;
        let mut started = lock.lock().unwrap_or_else(|error| error.into_inner());
        while !*started {
            let (next, timeout) = wake
                .wait_timeout(started, Duration::from_secs(2))
                .unwrap_or_else(|error| error.into_inner());
            started = next;
            assert!(!timeout.timed_out(), "write tool hook never started");
        }
    }
    let start = Instant::now();
    session
        .set_permission_mode(PermissionMode::ReadOnly)
        .unwrap();
    assert!(
        start.elapsed() < Duration::from_millis(50),
        "set_permission_mode blocked behind synchronous tool I/O: {:?}",
        start.elapsed()
    );

    let c1 = session.control();
    let c2 = session.control();
    let flag1 = Arc::clone(&worker_exited);
    let flag2 = Arc::clone(&worker_exited);
    let t1 = thread::spawn(move || {
        let result = c1.close();
        (result, flag1.load(Ordering::Acquire))
    });
    let t2 = thread::spawn(move || {
        let result = c2.close();
        (result, flag2.load(Ordering::Acquire))
    });
    let (first, exited1) = t1.join().unwrap();
    let (second, exited2) = t2.join().unwrap();
    first.unwrap();
    second.unwrap();
    assert!(
        exited1,
        "first close returned before the worker thread exited"
    );
    assert!(
        exited2,
        "second close returned before the worker thread exited"
    );
    assert_eq!(session.state(), SessionState::Exited);
}

#[test]
fn vault_tools_write_operations_survive_cross_device_rename_errors() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("vault");
    let staging = root.path().join("staging");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&staging).unwrap();
    fs::write(dir.join("edit.md"), "alpha\nold\n").unwrap();
    fs::write(dir.join("write.md"), "old body\n").unwrap();
    fs::write(dir.join("old.md"), "moved body with [[ref]]\n").unwrap();
    fs::write(dir.join("ref.md"), "[[old]] [Open](old.md)\n").unwrap();
    let vault = VaultTools::new(dir.clone(), Some(staging.clone())).unwrap();
    let run = |tool, args| {
        vault
            .execute(
                tool,
                &args,
                PermissionMode::AutoApprove,
                &ApiCancellation::new(),
            )
            .unwrap()
    };
    let guard = XdevFaultGuard::enable();
    run(
        Tool::CreateNote,
        json!({"path":"created.md","content":"created\n"}),
    );
    run(
        Tool::EditNote,
        json!({"path":"edit.md","old_text":"old","new_text":"new"}),
    );
    run(
        Tool::WriteNote,
        json!({"path":"write.md","content":"updated body\n"}),
    );
    run(Tool::MoveNote, json!({"path":"old.md","new_path":"new.md"}));
    drop(guard);

    assert_eq!(
        fs::read_to_string(dir.join("created.md")).unwrap(),
        "created\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("edit.md")).unwrap(),
        "alpha\nnew\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("write.md")).unwrap(),
        "updated body\n"
    );
    assert!(!dir.join("old.md").exists());
    assert_eq!(
        fs::read_to_string(dir.join("new.md")).unwrap(),
        "moved body with [[ref]]\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("ref.md")).unwrap(),
        "[[new]] [Open](new.md)\n"
    );
    assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);
    let mut top: Vec<_> = fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    top.sort();
    assert_eq!(top, ["staging", "vault"].map(std::ffi::OsString::from));
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    files.sort();
    assert_eq!(
        files,
        ["created.md", "edit.md", "new.md", "ref.md", "write.md"].map(std::ffi::OsString::from)
    );
}

#[test]
fn move_note_rewrites_multiline_crlf_links_without_false_conflict() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::write(dir.join("old.md"), "body").unwrap();
    fs::write(dir.join("ref.md"), "start\r\n[line1\r\nline2](old.md)\r\n").unwrap();
    let vault = VaultTools::new(dir.into(), None).unwrap();
    vault
        .execute(
            Tool::MoveNote,
            &json!({"path":"old.md","new_path":"moved.md"}),
            PermissionMode::AutoApprove,
            &ApiCancellation::new(),
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("ref.md")).unwrap(),
        "start\r\n[line1\r\nline2](moved.md)\r\n"
    );
}
