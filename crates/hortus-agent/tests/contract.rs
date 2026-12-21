use hortus_agent::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy)]
enum Handshake {
    Acp {
        load: bool,
        resume: bool,
        close: bool,
        reject_resume: bool,
    },
    Codex,
    Silent,
}

const ACP: Handshake = Handshake::Acp {
    load: true,
    resume: true,
    close: true,
    reject_resume: false,
};

struct Mock {
    inbound: mpsc::Receiver<TransportEvent>,
    inject: mpsc::Sender<TransportEvent>,
    outbound: mpsc::Sender<Value>,
    polling: Option<mpsc::Sender<()>>,
    opening: Option<(&'static str, Value, Vec<Value>)>,
    handshake: Handshake,
}

struct Peer {
    inbound: mpsc::Sender<TransportEvent>,
    outbound: mpsc::Receiver<Value>,
    polling: mpsc::Receiver<()>,
}

fn mock(handshake: Handshake) -> (Mock, Peer) {
    let (inject, inbound) = mpsc::channel();
    let (outbound, output) = mpsc::channel();
    let (polling, polls) = mpsc::channel();
    (
        Mock {
            inbound,
            inject: inject.clone(),
            outbound,
            polling: Some(polling),
            opening: None,
            handshake,
        },
        Peer {
            inbound: inject,
            outbound: output,
            polling: polls,
        },
    )
}

impl Transport for Mock {
    fn send(&mut self, line: Vec<u8>) -> RuntimeResult<()> {
        let frame: Value = serde_json::from_slice(&line).unwrap();
        let _ = self.outbound.send(frame.clone());
        let method = frame["method"].as_str().unwrap_or_default();
        if self
            .opening
            .as_ref()
            .is_some_and(|(name, _, _)| *name == method)
        {
            let (_, result, frames) = self.opening.take().unwrap();
            for frame in frames {
                self.inject
                    .send(TransportEvent::Bytes(line_bytes(frame)))
                    .unwrap();
            }
            let mut reply = json!({"id":frame["id"],"result":result});
            if matches!(self.handshake, Handshake::Acp { .. }) {
                reply["jsonrpc"] = json!("2.0");
            }
            self.inject
                .send(TransportEvent::Bytes(line_bytes(reply)))
                .unwrap();
            return Ok(());
        }
        let reply = match (self.handshake, method) {
            (
                Handshake::Acp {
                    load,
                    resume,
                    close,
                    ..
                },
                "initialize",
            ) => {
                let mut capabilities = json!({});
                if resume {
                    capabilities["resume"] = json!({});
                }
                if close {
                    capabilities["close"] = json!({});
                }
                Some(json!({"result":{"protocolVersion":1,"agentCapabilities":{
                    "loadSession":load,"sessionCapabilities":capabilities,"mcpCapabilities":{"http":true}
                }}}))
            }
            (Handshake::Acp { .. }, "session/new") => Some(json!({"result":{
                "sessionId":"acp-engine","models":{"currentModelId":"selected-model"}
            }})),
            (
                Handshake::Acp {
                    reject_resume: true,
                    ..
                },
                "session/load" | "session/resume",
            ) => Some(json!({"error":{"code":-32601,"message":"unsupported"}})),
            (Handshake::Acp { .. }, "session/load" | "session/resume") => Some(json!({"result":{
                "configOptions":[{"category":"model","currentValue":"resumed-model","name":"Display name"}]
            }})),
            (Handshake::Acp { .. }, "session/close") => Some(json!({"result":{}})),
            (Handshake::Codex, "initialize") => Some(json!({"result":{"platformFamily":"unix"}})),
            (Handshake::Codex, "thread/start" | "thread/resume") => Some(json!({"result":{
                "thread":{"id":"codex-engine"},"model":"confirmed-model"
            }})),
            _ => None,
        };
        if let Some(mut reply) = reply {
            reply["id"] = frame["id"].clone();
            if matches!(self.handshake, Handshake::Acp { .. }) {
                reply["jsonrpc"] = json!("2.0");
            }
            let _ = self.inject.send(TransportEvent::Bytes(line_bytes(reply)));
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> RuntimeResult<Option<TransportEvent>> {
        if let Some(polling) = self.polling.take() {
            let _ = polling.send(());
        }
        match self.inbound.recv_timeout(timeout) {
            Ok(event) => Ok(Some(event)),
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

impl Peer {
    fn frame(&self, frame: Value) {
        self.bytes(line_bytes(frame));
    }

    fn bytes(&self, bytes: impl Into<Vec<u8>>) {
        self.inbound
            .send(TransportEvent::Bytes(bytes.into()))
            .unwrap();
    }

    fn call(&self, method: &str) -> Value {
        loop {
            let frame = self.outbound.recv_timeout(WAIT).unwrap();
            if method != "model/list" && frame["method"] == "model/list" {
                continue;
            }
            assert_eq!(frame["method"], method, "{frame}");
            return frame;
        }
    }

    fn init(&self, adapter: Adapter, opening: &str) -> Value {
        let frame = self.call("initialize");
        if adapter == Adapter::Acp {
            assert_eq!(frame["params"]["protocolVersion"], 1);
            assert_eq!(
                frame["params"]["clientCapabilities"],
                json!({
                    "fs":{"readTextFile":false,"writeTextFile":false},
                    "terminal":false,"elicitation":{"form":{}}
                })
            );
            assert_eq!(frame["jsonrpc"], "2.0");
        } else {
            assert_eq!(frame["params"]["capabilities"]["experimentalApi"], true);
            assert!(frame.get("jsonrpc").is_none());
            self.call("initialized");
        }
        self.call(opening)
    }

    fn approval(&self, id: Value, item: &str) {
        self.frame(json!({
            "jsonrpc":"2.0","method":"session/request_permission","id":id,"params":{
                "sessionId":"acp-engine","toolCall":{"toolCallId":item,"title":"Example"},
                "options":[
                    {"optionId":"approve-example","kind":"allow_once","name":"Allow"},
                    {"optionId":"deny-example","kind":"reject_once","name":"Deny"}
                ]
            }
        }));
    }

    fn update(&self, session: &str, update: Value) {
        self.frame(json!({
            "jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":update}
        }));
    }

    fn text(&self, text: &str) {
        self.update(
            "acp-engine",
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}),
        );
    }

    fn acp_finish(&self, prompt: &Value, reason: &str, usage: Option<Value>) {
        self.frame(
            json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":reason,"usage":usage}}),
        );
    }

    fn codex_ack(&self, prompt: &Value, external: &str) {
        self.frame(
            json!({"id":prompt["id"],"result":{"turn":{"id":external,"status":"inProgress"}}}),
        );
    }

    fn codex_finish(&self, external: &str, status: &str) {
        self.frame(json!({"method":"turn/completed","params":{
            "threadId":"codex-engine","turn":{"id":external,"status":status}
        }}));
    }

    fn close_acp(&self, session: &SessionHandle) {
        session.close().unwrap();
        self.call("session/close");
        assert!(
            matches!(next(session), AgentEvent::Exited(exit) if exit.requested && exit.group_reaped)
        );
        assert!(session.events().recv_timeout(WAIT).is_err());
    }
}

fn line_bytes(value: Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&value).unwrap();
    bytes.push(b'\n');
    bytes
}

fn runtime(mocks: impl IntoIterator<Item = Mock>) -> AgentRuntime {
    let mut mocks = mocks.into_iter().collect::<VecDeque<_>>();
    AgentRuntime::with_transport_factory(move |_: &SessionConfig| {
        Ok(Box::new(mocks.pop_front().unwrap()) as Box<dyn Transport>)
    })
}

fn config(adapter: Adapter) -> SessionConfig {
    SessionConfig {
        adapter,
        command: "user-configurable".into(),
        args: vec!["--literal".into()],
        cwd: std::env::temp_dir(),
        env: BTreeMap::new(),
        proxy: ProxyPolicy::Follow,
        home_mode: HomeMode::Native,
        permission_mode: PermissionMode::Interactive,
        mcp: vec![],
    }
}

fn next(session: &SessionHandle) -> AgentEvent {
    session.events().recv_timeout(WAIT).unwrap()
}

fn started(session: &SessionHandle, text: &str) -> TurnId {
    let turn = session.submit(text.into()).unwrap();
    assert_eq!(next(session), AgentEvent::TurnStarted { turn });
    turn
}

fn ready(session: &SessionHandle) -> (SessionIdentity, Capabilities) {
    let AgentEvent::Ready {
        identity,
        capabilities,
    } = next(session)
    else {
        panic!("expected Ready");
    };
    assert_eq!(session.state(), SessionState::Ready);
    assert_eq!(session.identity(), identity);
    (identity, capabilities)
}

fn acp() -> (SessionHandle, Peer) {
    let (mock, peer) = mock(ACP);
    let session = runtime([mock]).start(config(Adapter::Acp)).unwrap();
    peer.init(Adapter::Acp, "session/new");
    let (identity, caps) = ready(&session);
    assert_eq!(identity.engine_session_id.0, "acp-engine");
    assert!(caps.load_session && caps.close_session && caps.mcp_http && !caps.mcp_sse);
    (session, peer)
}

fn codex() -> (SessionHandle, Peer) {
    let (mock, peer) = mock(Handshake::Codex);
    let session = runtime([mock]).start(config(Adapter::Codex)).unwrap();
    let opening = peer.init(Adapter::Codex, "thread/start");
    assert_eq!(opening["params"]["sandbox"], "workspace-write");
    assert_eq!(opening["params"]["approvalPolicy"], "on-request");
    ready(&session);
    (session, peer)
}

fn finished(session: &SessionHandle, turn: TurnId, status: TurnStatus) -> Option<TurnUsage> {
    match next(session) {
        AgentEvent::TurnFinished {
            turn: actual,
            status: actual_status,
            usage,
            ..
        } => {
            assert_eq!((actual, actual_status), (turn, status));
            assert_eq!(session.state(), SessionState::Ready);
            usage
        }
        event => panic!("expected terminal event, got {event:?}"),
    }
}

fn approval(session: &SessionHandle, turn: TurnId) -> ApprovalRequest {
    let AgentEvent::ApprovalRequested(request) = next(session) else {
        panic!("expected approval");
    };
    assert_eq!(request.turn, turn);
    assert_eq!(session.state(), SessionState::AwaitingApproval);
    request
}

#[test]
fn split_utf8_bad_json_and_oversize_frames_recover_at_newline() {
    let (session, peer) = acp();
    let turn = started(&session, "hello");
    let prompt = peer.call("session/prompt");
    peer.bytes(b"not json\n");
    peer.frame(json!({"method":"missing ACP version"}));
    peer.bytes(vec![b'x'; 1024 * 1024 + 9]);
    peer.bytes(b"tail\n");
    let mut bytes = line_bytes(json!({
        "jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-engine","update":{
            "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"梨"}
        }}
    }));
    bytes.insert(bytes.len() - 1, b'\r');
    let between_utf8 = bytes.iter().position(|byte| !byte.is_ascii()).unwrap() + 1;
    peer.bytes(&bytes[..between_utf8]);
    peer.bytes(&bytes[between_utf8..]);
    for _ in 0..3 {
        assert!(
            matches!(next(&session), AgentEvent::Error(error) if error.code == ErrorCode::InvalidFrame)
        );
    }
    assert!(matches!(next(&session), AgentEvent::TextDelta { text, .. } if text == "梨"));
    peer.acp_finish(&prompt, "end_turn", None);
    finished(&session, turn, TurnStatus::Completed);
    peer.close_acp(&session);
}

#[derive(Clone)]
struct ManualClock {
    base: Instant,
    elapsed: Arc<Mutex<Duration>>,
}

impl ManualClock {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            elapsed: Arc::new(Mutex::new(Duration::ZERO)),
        }
    }
    fn advance(&self) {
        self.advance_by(120);
    }

    fn advance_by(&self, seconds: u64) {
        *self.elapsed.lock().unwrap() += Duration::from_secs(seconds);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Instant {
        self.base + *self.elapsed.lock().unwrap()
    }
}

#[test]
fn silent_handshake_and_first_turn_frame_expire_by_manual_clock() {
    let (engine, peer) = mock(Handshake::Silent);
    let clock = ManualClock::new();
    let runtime = runtime([engine]).with_clock(clock.clone());
    let join = std::thread::spawn(move || runtime.start(config(Adapter::Acp)));
    peer.call("initialize");
    peer.polling.recv_timeout(WAIT).unwrap();
    clock.advance();
    let error = join.join().unwrap().err().unwrap();
    assert_eq!(
        (error.code, error.stage),
        (ErrorCode::Timeout, "initialize")
    );

    let (engine, peer) = mock(ACP);
    let clock = ManualClock::new();
    let session = self::runtime([engine])
        .with_clock(clock.clone())
        .start(config(Adapter::Acp))
        .unwrap();
    peer.init(Adapter::Acp, "session/new");
    ready(&session);
    started(&session, "no response");
    peer.call("session/prompt");
    clock.advance();
    assert!(matches!(
        next(&session),
        AgentEvent::TurnFinished {
            status: TurnStatus::Failed,
            ..
        }
    ));
    assert!(matches!(next(&session), AgentEvent::Error(error)
        if error.code == ErrorCode::Timeout && error.stage == "first_response"));
    assert!(matches!(next(&session), AgentEvent::Exited(outcome) if !outcome.requested));
}

#[test]
fn adjacent_text_chunks_reassemble_mermaid_and_keep_thoughts_separate() {
    let (session, peer) = acp();
    let turn = started(&session, "draw");
    let prompt = peer.call("session/prompt");
    peer.update(
        "acp-engine",
        json!({"sessionUpdate":"agent_message_chunk","content":[
            {"text":"before\n`"},{"type":"image","text":"ignored"},{"type":"text","text":"``mer"},
            {"text":"maid\ngraph TD\n"},{"type":"text","text":"A-->B\n```\n"}
        ]}),
    );
    peer.update(
        "acp-engine",
        json!({"sessionUpdate":"agent_thought_chunk","content":[
            {"type":"image"},{"text":"separate"}
        ]}),
    );
    peer.acp_finish(&prompt, "end_turn", None);
    let mut body = String::new();
    let mut item = None;
    loop {
        match next(&session) {
            AgentEvent::TextDelta {
                turn: actual,
                text,
                item: current,
            } => {
                assert_eq!(actual, turn);
                assert_eq!(*item.get_or_insert(current), current);
                body.push_str(&text);
            }
            AgentEvent::ThoughtDelta {
                text,
                item: thought,
                ..
            } => {
                assert_eq!(text, "separate");
                assert_ne!(Some(thought), item);
            }
            AgentEvent::TurnFinished { turn: actual, .. } => {
                assert_eq!(actual, turn);
                break;
            }
            event => panic!("unexpected {event:?}"),
        }
    }
    assert_eq!(body, "before\n```mermaid\ngraph TD\nA-->B\n```\n");
    peer.close_acp(&session);
}

#[test]
fn acp_native_approval_round_trips_original_id_and_rejects_duplicate_decision() {
    let (session, peer) = acp();
    let turn = started(&session, "approve");
    let prompt = peer.call("session/prompt");
    peer.approval(json!("engine-approval"), "tool-1");
    let request = approval(&session, turn);
    session
        .decide(request.id, ApprovalDecision::AllowOnce)
        .unwrap();
    let result = peer.outbound.recv_timeout(WAIT).unwrap();
    assert_eq!(
        result,
        json!({"jsonrpc":"2.0","id":"engine-approval","result":{
            "outcome":{"outcome":"selected","optionId":"approve-example"}
        }})
    );
    assert_eq!(
        next(&session),
        AgentEvent::ApprovalResolved {
            id: request.id,
            disposition: ApprovalDisposition::Allowed
        }
    );
    assert_eq!(
        session
            .decide(request.id, ApprovalDecision::Deny)
            .unwrap_err()
            .code,
        ErrorCode::ApprovalExpired
    );
    peer.acp_finish(&prompt, "end_turn", None);
    finished(&session, turn, TurnStatus::Completed);
    peer.close_acp(&session);
}

#[test]
fn cancel_resolves_waiting_approval_before_notifying_engine() {
    let (session, peer) = acp();
    let turn = started(&session, "cancel permission");
    let prompt = peer.call("session/prompt");
    peer.approval(json!(51), "tool-1");
    let request = approval(&session, turn);
    session.cancel(turn).unwrap();
    let denial = peer.outbound.recv_timeout(WAIT).unwrap();
    assert_eq!(denial["id"], 51);
    assert_eq!(denial["result"]["outcome"], json!({"outcome":"cancelled"}));
    assert_eq!(
        peer.call("session/cancel")["params"]["sessionId"],
        "acp-engine"
    );
    assert_eq!(
        next(&session),
        AgentEvent::ApprovalResolved {
            id: request.id,
            disposition: ApprovalDisposition::Cancelled
        }
    );
    assert_eq!(
        session
            .decide(request.id, ApprovalDecision::AllowOnce)
            .unwrap_err()
            .code,
        ErrorCode::ApprovalExpired
    );
    peer.acp_finish(&prompt, "cancelled", None);
    assert_eq!(finished(&session, turn, TurnStatus::Cancelled), None);
    peer.close_acp(&session);
}

#[test]
fn a_cancelled_acp_turn_can_be_followed_by_a_new_prompt() {
    let (session, peer) = acp();
    let turn = started(&session, "first");
    let prompt = peer.call("session/prompt");
    assert_eq!(
        session.submit("busy".into()).unwrap_err().code,
        ErrorCode::TurnBusy
    );
    session.cancel(turn).unwrap();
    peer.call("session/cancel");
    peer.acp_finish(&prompt, "cancelled", None);
    finished(&session, turn, TurnStatus::Cancelled);
    let next_turn = started(&session, "next");
    let next_prompt = peer.call("session/prompt");
    peer.acp_finish(&prompt, "cancelled", None);
    peer.text("new turn");
    assert!(
        matches!(next(&session), AgentEvent::TextDelta { turn, text, .. } if turn == next_turn && text == "new turn")
    );
    peer.acp_finish(&next_prompt, "end_turn", None);
    finished(&session, next_turn, TurnStatus::Completed);
    peer.close_acp(&session);
}

#[test]
fn cold_resume_returns_same_session_and_can_prompt_from_new_process() {
    let (first, first_peer) = mock(ACP);
    let (second, second_peer) = mock(ACP);
    let runtime = runtime([first, second]);
    let cfg = config(Adapter::Acp);
    let session = runtime.start(cfg.clone()).unwrap();
    first_peer.init(Adapter::Acp, "session/new");
    let (identity, _) = ready(&session);
    first_peer.close_acp(&session);
    let resumed = runtime
        .resume(cfg, identity.engine_session_id.clone())
        .unwrap();
    let opening = second_peer.init(Adapter::Acp, "session/load");
    assert_eq!(opening["params"]["sessionId"], identity.engine_session_id.0);
    let (new_identity, _) = ready(&resumed);
    assert_eq!(new_identity.engine_session_id, identity.engine_session_id);
    assert_eq!(
        new_identity.model.session_confirmed,
        Some(ModelId("resumed-model".into()))
    );
    let turn = started(&resumed, "continue");
    let prompt = second_peer.call("session/prompt");
    second_peer.acp_finish(&prompt, "end_turn", None);
    finished(&resumed, turn, TurnStatus::Completed);
    second_peer.close_acp(&resumed);
}

#[test]
fn absent_resume_capability_and_unsupported_rpc_return_resume_unavailable() {
    for resume in [false, true] {
        let (engine, peer) = mock(Handshake::Acp {
            load: false,
            resume,
            close: false,
            reject_resume: true,
        });
        let error = runtime([engine])
            .resume(config(Adapter::Acp), EngineSessionId("acp-engine".into()))
            .err()
            .unwrap();
        assert_eq!(error.code, ErrorCode::ResumeUnavailable);
        peer.call("initialize");
        if resume {
            assert_eq!(error.protocol_code, Some(-32601));
            peer.call("session/resume");
        } else {
            assert!(peer.outbound.try_recv().is_err());
        }
    }
}

#[test]
fn mcp_parameters_and_read_only_structured_results_use_both_wire_shapes() {
    for adapter in [Adapter::Acp, Adapter::Codex] {
        let (engine, peer) = mock(if adapter == Adapter::Acp {
            ACP
        } else {
            Handshake::Codex
        });
        let mut cfg = config(adapter);
        cfg.mcp = vec![McpServer::Stdio {
            name: "example".into(),
            command: "synthetic-mcp".into(),
            args: vec!["--stdio".into()],
            env: BTreeMap::from([("SAMPLE".into(), "value".into())]),
        }];
        if adapter == Adapter::Codex {
            cfg.permission_mode = PermissionMode::ReadOnly;
        }
        let session = runtime([engine]).start(cfg).unwrap();
        let opening = peer.init(
            adapter,
            if adapter == Adapter::Acp {
                "session/new"
            } else {
                "thread/start"
            },
        );
        ready(&session);
        let turn = started(&session, "search");
        let result = json!({"matches":["example"],"count":1});
        if adapter == Adapter::Acp {
            assert_eq!(
                opening["params"]["mcpServers"][0],
                json!({
                    "name":"example","command":"synthetic-mcp","args":["--stdio"],
                    "env":[{"name":"SAMPLE","value":"value"}]
                })
            );
            let prompt = peer.call("session/prompt");
            peer.update("acp-engine", json!({
                "sessionUpdate":"tool_call","toolCallId":"tool-1","kind":"read","title":"Lookup","status":"pending"
            }));
            peer.update("acp-engine", json!({
                "sessionUpdate":"tool_call_update","toolCallId":"tool-1","status":"completed",
                "content":[{"content":{"type":"text","text":"output"}},{"content":{"type":"text","text":""}},
                    {"type":"text","text":"direct"},{"type":"diff","path":"note.md","oldText":"one","newText":"two"},
                    {"type":"terminal","content":{"text":"terminal"}},{"type":"terminal","terminalId":"t2"}],
                "rawOutput":{"details":{"toolCommands":[{"inner":{"structuredContent":result}}]}}
            }));
            let AgentEvent::ToolUpdated(begin) = next(&session) else {
                panic!()
            };
            let AgentEvent::ToolUpdated(end) = next(&session) else {
                panic!()
            };
            assert_eq!(begin.item, end.item);
            assert_eq!(end.kind.as_deref(), Some("read"));
            assert_eq!(end.title.as_deref(), Some("Lookup"));
            assert_eq!(
                end.content,
                ["output", "direct", "note.md\n- one\n+ two", "terminal"]
            );
            assert_eq!(
                end.structured_content,
                [StructuredContent(result.to_string())]
            );
            peer.acp_finish(&prompt, "end_turn", None);
            finished(&session, turn, TurnStatus::Completed);
            peer.close_acp(&session);
        } else {
            assert_eq!(opening["params"]["sandbox"], "read-only");
            assert_eq!(opening["params"]["approvalPolicy"], "never");
            assert_eq!(
                opening["params"]["config"]["mcp_servers"]["example"]["env"]["SAMPLE"],
                "value"
            );
            let prompt = peer.call("turn/start");
            peer.codex_ack(&prompt, "tool-turn");
            peer.frame(json!({
                "method":"item/completed","params":{"threadId":"codex-engine","turnId":"tool-turn",
                "item":{"type":"mcpToolCall","id":"call","tool":"search","status":"completed",
                "result":{"structuredContent":result}}}
            }));
            assert!(matches!(next(&session), AgentEvent::ToolUpdated(update)
                if update.turn == turn && update.structured_content == [StructuredContent(result.to_string())]));
            peer.codex_finish("tool-turn", "completed");
            finished(&session, turn, TurnStatus::Completed);
        }
    }
}

#[test]
fn missing_usage_and_turn_model_stay_missing_even_with_a_confirmed_session_model() {
    let (session, peer) = acp();
    let turn = started(&session, "plain");
    let prompt = peer.call("session/prompt");
    peer.update(
        "acp-engine",
        json!({"sessionUpdate":"usage_update","used":123,"size":1000}),
    );
    peer.acp_finish(&prompt, "end_turn", None);
    assert_eq!(finished(&session, turn, TurnStatus::Completed), None);
    assert_eq!(
        session.identity().model.session_confirmed,
        Some(ModelId("selected-model".into()))
    );
    assert_eq!(session.identity().model.turn_confirmed, None);
    peer.close_acp(&session);
}

#[test]
fn codex_usage_keeps_last_and_total_as_separate_snapshots_per_turn() {
    let (session, peer) = codex();
    for (index, external) in ["engine-turn-1", "engine-turn-2"].into_iter().enumerate() {
        let turn = started(&session, "count");
        let prompt = peer.call("turn/start");
        peer.codex_ack(&prompt, external);
        let usage = |id: &str, input, output, total| {
            json!({
                "method":"thread/tokenUsage/updated","params":{"threadId":"codex-engine","turnId":id,
                    "tokenUsage":{
                        "last":{"inputTokens":input,"outputTokens":output,"cachedInputTokens":0,
                            "cacheWriteInputTokens":2,"reasoningOutputTokens":1,"totalTokens":total},
                        "total":{"totalTokens":total as u64 + 200 * index as u64}
                    }}
            })
        };
        if index == 1 {
            peer.frame(usage("engine-turn-1", 999, 999, 999));
        }
        let frame = usage(external, 8, 2, 10);
        peer.frame(frame.clone());
        peer.frame(frame);
        peer.frame(usage(external, 14, 3, 17));
        for (scope, total) in [
            (UsageScope::Turn, 10),
            (UsageScope::Session, 10 + 200 * index as u64),
            (UsageScope::Turn, 17),
            (UsageScope::Session, 17 + 200 * index as u64),
        ] {
            assert!(
                matches!(next(&session), AgentEvent::UsageUpdated { turn:Some(actual),usage }
                if actual == turn && usage.scope == scope && usage.total == Some(total))
            );
        }
        peer.codex_finish(external, "completed");
        let usage = finished(&session, turn, TurnStatus::Completed).unwrap();
        assert_eq!(
            (usage.input, usage.output, usage.total),
            (Some(14), Some(3), Some(17))
        );
        assert_eq!(
            (usage.cache_read, usage.cache_write, usage.reasoning),
            (Some(0), Some(2), Some(1))
        );
    }
}

#[test]
fn independent_sessions_can_interleave_without_cross_delivery() {
    let (engine_a, peer_a) = mock(ACP);
    let (engine_b, peer_b) = mock(Handshake::Codex);
    let runtime = runtime([engine_a, engine_b]);
    let a = runtime.start(config(Adapter::Acp)).unwrap();
    let b = runtime.start(config(Adapter::Codex)).unwrap();
    peer_a.init(Adapter::Acp, "session/new");
    peer_b.init(Adapter::Codex, "thread/start");
    ready(&a);
    ready(&b);
    let a_turn = started(&a, "session A");
    let a_prompt = peer_a.call("session/prompt");
    let b_turn = started(&b, "session B");
    peer_b.codex_ack(&peer_b.call("turn/start"), "b-turn");
    peer_a.update(
        "wrong-engine",
        json!({"sessionUpdate":"agent_message_chunk","content":{"text":"wrong"}}),
    );
    peer_b.frame(json!({"method":"item/reasoning/summaryTextDelta","params":{
        "threadId":"codex-engine","turnId":"b-turn","itemId":"thought","delta":"B"
    }}));
    peer_a.text("A");
    assert!(matches!(next(&a), AgentEvent::TextDelta { text,.. } if text == "A"));
    assert!(matches!(next(&b), AgentEvent::ThoughtDelta { text,.. } if text == "B"));
    peer_b.codex_finish("b-turn", "completed");
    finished(&b, b_turn, TurnStatus::Completed);
    peer_a.acp_finish(&a_prompt, "end_turn", None);
    finished(&a, a_turn, TurnStatus::Completed);
    peer_a.close_acp(&a);
}

#[test]
fn eof_delivers_error_and_one_exited_then_closes_the_command_barrier() {
    let (session, peer) = acp();
    let turn = started(&session, "stop unexpectedly");
    peer.call("session/prompt");
    peer.inbound.send(TransportEvent::Eof).unwrap();
    assert!(
        matches!(next(&session), AgentEvent::TurnFinished { turn:actual,status:TurnStatus::Failed,.. } if actual == turn)
    );
    assert!(
        matches!(next(&session), AgentEvent::Error(error) if error.code == ErrorCode::TransportClosed)
    );
    assert!(matches!(next(&session), AgentEvent::Exited(exit) if !exit.requested));
    assert!(session.events().recv_timeout(WAIT).is_err());
    assert_eq!(session.state(), SessionState::Exited);
    assert_eq!(
        session.submit("too late".into()).unwrap_err().code,
        ErrorCode::TransportClosed
    );
    assert_eq!(
        session.cancel(turn).unwrap_err().code,
        ErrorCode::TransportClosed
    );
}

fn form(peer: &Peer, id: i32, choices: Value) {
    peer.frame(json!({
        "jsonrpc":"2.0","method":"elicitation/create","id":id,"params":{
            "sessionId":"acp-engine","mode":"form","message":"Allow the read-only tool?",
            "requestedSchema":{"type":"object","properties":{"value":{"type":"string","enum":choices}}}
        }
    }));
}

#[test]
fn acp_approval_forms_allow_decline_and_reject_unrelated_enums() {
    let (session, peer) = acp();
    let turn = started(&session, "form");
    let prompt = peer.call("session/prompt");
    for (id, choice, expected) in [
        (
            0,
            ApprovalDecision::Select(0),
            json!({"action":"accept","content":{"value":"Approve"}}),
        ),
        (1, ApprovalDecision::Deny, json!({"action":"decline"})),
    ] {
        form(&peer, id, json!(["Approve", "Approve Always", "Deny"]));
        let request = approval(&session, turn);
        session.decide(request.id, choice).unwrap();
        let reply = peer.outbound.recv_timeout(WAIT).unwrap();
        assert_eq!(reply["id"], id);
        assert_eq!(reply["result"], expected);
        assert!(
            matches!(next(&session), AgentEvent::ApprovalResolved { id,.. } if id == request.id)
        );
    }
    form(&peer, 2, json!(["Green", "Blue"]));
    let reply = peer.outbound.recv_timeout(WAIT).unwrap();
    assert_eq!(reply["result"], json!({"action":"decline"}));
    peer.acp_finish(&prompt, "end_turn", None);
    finished(&session, turn, TurnStatus::Completed);
    peer.close_acp(&session);
}

#[test]
fn close_and_timeout_decline_pending_acp_forms() {
    let (engine, peer) = mock(ACP);
    let clock = ManualClock::new();
    let timeouts = Timeouts {
        approval: Some(Duration::from_secs(10)),
        ..Timeouts::default()
    };
    let session = runtime([engine])
        .with_clock(clock.clone())
        .with_timeouts(timeouts)
        .start(config(Adapter::Acp))
        .unwrap();
    peer.init(Adapter::Acp, "session/new");
    ready(&session);
    let turn = started(&session, "forms");
    peer.call("session/prompt");
    form(&peer, 4, json!(["Approve", "Deny"]));
    let request = approval(&session, turn);
    clock.advance();
    assert_eq!(
        peer.outbound.recv_timeout(WAIT).unwrap()["result"],
        json!({"action":"decline"})
    );
    assert_eq!(
        next(&session),
        AgentEvent::ApprovalResolved {
            id: request.id,
            disposition: ApprovalDisposition::Expired
        }
    );
    assert_eq!(
        session
            .decide(request.id, ApprovalDecision::AllowOnce)
            .unwrap_err()
            .code,
        ErrorCode::ApprovalExpired
    );
    form(&peer, 5, json!(["Approve", "Deny"]));
    let request = approval(&session, turn);
    session.close().unwrap();
    assert_eq!(
        peer.outbound.recv_timeout(WAIT).unwrap()["result"],
        json!({"action":"decline"})
    );
    peer.call("session/close");
    assert_eq!(
        next(&session),
        AgentEvent::ApprovalResolved {
            id: request.id,
            disposition: ApprovalDisposition::Cancelled
        }
    );
    assert!(matches!(
        next(&session),
        AgentEvent::TurnFinished {
            status: TurnStatus::Cancelled,
            ..
        }
    ));
    assert!(matches!(next(&session), AgentEvent::Exited(_)));
}

#[test]
fn codex_command_and_file_approvals_and_interrupt_route_by_turn_and_request_id() {
    let (session, peer) = codex();
    let turn = started(&session, "first");
    let prompt = peer.call("turn/start");
    peer.codex_ack(&prompt, "first-id");
    for (id, method, decision, response) in [
        (
            json!(3),
            "item/commandExecution/requestApproval",
            ApprovalDecision::AllowOnce,
            "accept",
        ),
        (
            json!("edit-id"),
            "item/fileChange/requestApproval",
            ApprovalDecision::Deny,
            "decline",
        ),
    ] {
        peer.frame(json!({
            "method":method,"id":id,"params":{
                "threadId":"codex-engine","turnId":"first-id","itemId":"item","reason":"synthetic",
                "availableDecisions":["accept","decline"]
            }
        }));
        let request = approval(&session, turn);
        session.decide(request.id, decision).unwrap();
        assert_eq!(
            peer.outbound.recv_timeout(WAIT).unwrap(),
            json!({"id":id,"result":{"decision":response}})
        );
        assert!(
            matches!(next(&session), AgentEvent::ApprovalResolved { id,.. } if id == request.id)
        );
    }
    session.cancel(turn).unwrap();
    let interrupt = peer.call("turn/interrupt");
    assert_eq!(
        interrupt["params"],
        json!({"threadId":"codex-engine","turnId":"first-id"})
    );
    peer.codex_finish("first-id", "interrupted");
    finished(&session, turn, TurnStatus::Cancelled);
    let next_turn = started(&session, "second");
    let prompt = peer.call("turn/start");
    peer.frame(json!({"id":interrupt["id"],"result":{}}));
    peer.codex_ack(&prompt, "second-id");
    peer.codex_finish("first-id", "interrupted");
    peer.codex_finish("second-id", "completed");
    finished(&session, next_turn, TurnStatus::Completed);
}

#[test]
fn codex_cold_resume_preserves_thread_id_and_mcp_mount() {
    let (one, one_peer) = mock(Handshake::Codex);
    let (two, two_peer) = mock(Handshake::Codex);
    let runtime = runtime([one, two]);
    let mut config = config(Adapter::Codex);
    config.mcp.push(McpServer::Stdio {
        name: "sample".into(),
        command: "offline-tool".into(),
        args: vec![],
        env: BTreeMap::new(),
    });
    let first = runtime.start(config.clone()).unwrap();
    one_peer.init(Adapter::Codex, "thread/start");
    let (id, _) = ready(&first);
    first.close().unwrap();
    let second = runtime
        .resume(config, id.engine_session_id.clone())
        .unwrap();
    let open = two_peer.init(Adapter::Codex, "thread/resume");
    assert_eq!(open["params"]["threadId"], id.engine_session_id.0);
    assert_eq!(
        open["params"]["config"]["mcp_servers"]["sample"]["command"],
        "offline-tool"
    );
    assert_eq!(ready(&second).0, id);
    let turn = started(&second, "again");
    let prompt = two_peer.call("turn/start");
    two_peer.codex_ack(&prompt, "resumed-turn");
    two_peer.codex_finish("resumed-turn", "completed");
    finished(&second, turn, TurnStatus::Completed);
}

#[test]
fn acp_keeps_cost_scope_and_explicit_turn_model_separate() {
    let (session, peer) = acp();
    let turn = started(&session, "usage and model");
    let prompt = peer.call("session/prompt");
    peer.update(
        "acp-engine",
        json!({"sessionUpdate":"usage_update","scope":"session",
            "cost":{"amount":0.25,"currency":"USD"},"used":321
        }),
    );
    peer.frame(json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":"end_turn",
        "modelId":"turn-specific","usage":{"inputTokens":3,"outputTokens":2,"cachedReadTokens":1,
            "cachedWriteTokens":0,"thoughtTokens":4,"totalTokens":5,
            "cost":{"amount":0.25,"currency":"USD","scope":"session"}}
    }}));
    assert!(
        matches!(next(&session), AgentEvent::UsageUpdated { usage,.. }
        if usage.scope == UsageScope::Session && usage.input.is_none()
            && usage.cost == Some(ReportedCost {amount:0.25,currency:"USD".into(),scope:UsageScope::Session}))
    );
    assert!(
        matches!(next(&session), AgentEvent::UsageUpdated { usage,.. }
        if usage.scope == UsageScope::Turn && usage.input == Some(3) && usage.reasoning == Some(4)
            && usage.cache_write == Some(0) && usage.cost.is_none())
    );
    assert!(
        matches!(next(&session), AgentEvent::TurnFinished { turn:actual,resolved_model,.. }
        if actual == turn && resolved_model == Some(ModelId("turn-specific".into())))
    );
    assert_eq!(
        session.identity().model,
        ModelProvenance {
            session_confirmed: Some(ModelId("selected-model".into())),
            turn_confirmed: Some(ModelId("turn-specific".into())),
        }
    );
    peer.close_acp(&session);
}

fn control_update(session: &SessionHandle) -> SessionControls {
    let AgentEvent::ControlsUpdated(controls) = next(session) else {
        panic!("expected ControlsUpdated");
    };
    assert_eq!(controls, session.controls());
    controls
}

#[test]
fn acp_model_and_thought_controls_follow_returned_config_options() {
    let (mut engine, peer) = mock(ACP);
    let grouped = json!({"id":"model-choice","category":"model","currentValue":"one",
    "options":[{"group":"main","options":[
        {"name":"One","value":"one"},{"name":"Two","value":"two"}
    ]}]});
    let levels = json!({"id":"effort-choice","category":"thought_level","currentValue":"low",
        "options":[{"name":"Low","value":"low"},{"name":"High","value":"high"}]});
    engine.opening = Some((
        "session/new",
        json!({"sessionId":"acp-engine",
            "configOptions":[grouped.clone(), levels.clone()],
            "models":{"currentModelId":"legacy","availableModels":[{"modelId":"legacy"}]}
        }),
        vec![],
    ));
    let session = runtime([engine]).start(config(Adapter::Acp)).unwrap();
    peer.init(Adapter::Acp, "session/new");
    assert_eq!(
        ready(&session).0.model.session_confirmed,
        Some(ModelId("one".into()))
    );
    let controls = session.controls();
    assert_eq!(controls.models[1].name, "Two");
    assert_eq!(controls.thought_levels[1].id, "high");
    assert_eq!(controls.model_config_id.as_deref(), Some("model-choice"));
    assert_eq!(
        controls.thought_level_config_id.as_deref(),
        Some("effort-choice")
    );
    assert_eq!(
        session.set_model("legacy").unwrap_err().code,
        ErrorCode::InvalidInput
    );

    let mut next_model = grouped.clone();
    next_model["currentValue"] = json!("two");
    // Server replies are driven on a peer thread while the client waits for its RPC.
    let peer = std::thread::scope(|scope| {
        let worker = scope.spawn(move || {
            let call = peer.call("session/set_config_option");
            assert_eq!(call["params"], json!({"sessionId":"acp-engine","configId":"model-choice","value":"two"}));
            peer.update("another-session", json!({"sessionUpdate":"config_option_update","configOptions":[]}));
            peer.frame(json!({"jsonrpc":"2.0","id":call["id"],"result":{
                "configOptions":[next_model.clone(),levels.clone()]
            }}));
            let call = peer.call("session/set_config_option");
            assert_eq!(call["params"], json!({"sessionId":"acp-engine","configId":"effort-choice","value":"high"}));
            // Confirm the server clamped the requested setting and publishes its new choices.
            let clamped = json!({"id":"effort-choice","category":"thought_level","currentValue":"low",
                "options":[{"name":"Low","value":"low"}]});
            let options = json!([next_model,clamped]);
            peer.update("acp-engine", json!({"sessionUpdate":"config_option_update","configOptions":options}));
            peer.frame(json!({"jsonrpc":"2.0","id":call["id"],"result":{"configOptions": options}}));
            peer
        });
        session.set_model("two").unwrap();
        assert_eq!(
            control_update(&session).current_model_id.as_deref(),
            Some("two")
        );
        session.set_thought_level("high").unwrap();
        let clamped = control_update(&session);
        assert_eq!(clamped.current_thought_level_id.as_deref(), Some("low"));
        assert_eq!(clamped.thought_levels.len(), 1);
        worker.join().unwrap()
    });
    peer.update(
        "acp-engine",
        json!({"sessionUpdate":"config_options_update","configOptions":[grouped]}),
    );
    let refreshed = control_update(&session);
    assert_eq!(refreshed.current_model_id.as_deref(), Some("one"));
    assert!(refreshed.thought_levels.is_empty());
    assert_eq!(
        session.set_thought_level("low").unwrap_err().code,
        ErrorCode::UnsupportedCapability
    );
    let turn = started(&session, "wait for completion");
    let prompt = peer.call("session/prompt");
    assert_eq!(
        session.set_model("two").unwrap_err().code,
        ErrorCode::TurnBusy
    );
    assert_eq!(
        session.set_thought_level("low").unwrap_err().code,
        ErrorCode::TurnBusy
    );
    peer.acp_finish(&prompt, "end_turn", None);
    finished(&session, turn, TurnStatus::Completed);
    peer.close_acp(&session);
}

#[test]
fn acp_uses_legacy_set_model_when_only_available_models_are_advertised() {
    let (mut engine, peer) = mock(ACP);
    engine.opening = Some((
        "session/new",
        json!({"sessionId":"acp-engine","models":{
            "currentModelId":"first","availableModels":[{"modelId":"first"},{"modelId":"second"}]
        }}),
        vec![],
    ));
    let session = runtime([engine]).start(config(Adapter::Acp)).unwrap();
    peer.init(Adapter::Acp, "session/new");
    ready(&session);
    let peer = std::thread::scope(|scope| {
        let worker = scope.spawn(move || {
            let call = peer.call("session/set_model");
            assert_eq!(
                call["params"],
                json!({"sessionId":"acp-engine","modelId":"second"})
            );
            peer.frame(json!({"jsonrpc":"2.0","id":call["id"],"result":{}}));
            peer
        });
        session.set_model("second").unwrap();
        worker.join().unwrap()
    });
    assert_eq!(
        control_update(&session).current_model_id.as_deref(),
        Some("second")
    );
    assert_eq!(
        session.identity().model.session_confirmed,
        Some(ModelId("second".into()))
    );
    peer.close_acp(&session);
}

#[test]
fn codex_discovery_is_async_and_control_changes_apply_to_the_next_turn() {
    let (mut engine, peer) = mock(Handshake::Codex);
    engine.opening = Some((
        "thread/start",
        json!({"thread":{"id":"codex-engine"},
            "model":"first","reasoningEffort":"low"
        }),
        vec![],
    ));
    let session = runtime([engine]).start(config(Adapter::Codex)).unwrap();
    peer.init(Adapter::Codex, "thread/start");
    ready(&session);
    assert_eq!(
        session.controls().current_thought_level_id.as_deref(),
        Some("low")
    );
    let list = peer.call("model/list");
    assert_eq!(
        session.set_model("second").unwrap_err().code,
        ErrorCode::UnsupportedCapability
    );

    let first = started(&session, "works before the listing response");
    let prompt = peer.call("turn/start");
    assert!(prompt["params"].get("effort").is_none());
    peer.codex_ack(&prompt, "before-list");
    peer.codex_finish("before-list", "completed");
    finished(&session, first, TurnStatus::Completed);

    peer.frame(json!({"id":list["id"],"result":{"data":[
        {"id":"first-alias","model":"first","displayName":"First","defaultReasoningEffort":"medium",
            "supportedReasoningEfforts":[{"reasoningEffort":"low","description":"Faster"},{"reasoningEffort":"medium"}]},
        {"id":"second","model":"second","displayName":"Second","defaultReasoningEffort":"high",
            "supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"xhigh"}]}
    ],"nextCursor":null}}));
    let controls = control_update(&session);
    assert_eq!(controls.models[0].id, "first");
    assert_eq!(
        controls.thought_levels[0].description.as_deref(),
        Some("Faster")
    );
    assert_eq!(controls.current_thought_level_id.as_deref(), Some("low"));
    session.set_model("second").unwrap();
    let controls = control_update(&session);
    assert_eq!(controls.current_model_id.as_deref(), Some("second"));
    assert_eq!(controls.current_thought_level_id.as_deref(), Some("high"));
    assert_eq!(
        controls
            .thought_levels
            .iter()
            .map(|level| level.id.as_str())
            .collect::<Vec<_>>(),
        ["high", "xhigh"]
    );
    session.set_thought_level("xhigh").unwrap();
    assert_eq!(
        control_update(&session).current_thought_level_id.as_deref(),
        Some("xhigh")
    );
    let turn = started(&session, "use the selected controls");
    let prompt = peer.call("turn/start");
    assert_eq!(prompt["params"]["model"], "second");
    assert_eq!(prompt["params"]["effort"], "xhigh");
    assert_eq!(
        session.set_model("first").unwrap_err().code,
        ErrorCode::TurnBusy
    );
    peer.codex_ack(&prompt, "after-list");
    peer.codex_finish("after-list", "completed");
    finished(&session, turn, TurnStatus::Completed);
}

fn replay_frame(session_id: &str, update: Value) -> Value {
    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session_id,"update":update}})
}

fn replay_text(session_id: &str, kind: &str, text: &str) -> Value {
    replay_frame(
        session_id,
        json!({"sessionUpdate":kind,"content":{"type":"text","text":text}}),
    )
}

fn resume_with_replay(frames: Vec<Value>) -> (SessionHandle, Peer) {
    let (mut engine, peer) = mock(ACP);
    engine.opening = Some(("session/load", json!({}), frames));
    let session = runtime([engine])
        .resume(config(Adapter::Acp), EngineSessionId("acp-engine".into()))
        .unwrap();
    let opening = peer.init(Adapter::Acp, "session/load");
    assert_eq!(opening["params"]["sessionId"], "acp-engine");
    ready(&session);
    (session, peer)
}

#[test]
fn acp_replays_user_messages_but_ignores_live_echoes() {
    let sid = "acp-engine";
    let prompt_text = "echoed user prompt";
    let user_message = replay_text(sid, "user_message_chunk", prompt_text);
    let (session, peer) = resume_with_replay(vec![user_message.clone()]);
    let entries = session.replayed_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, ReplayedEntryKind::UserMessage);
    assert_eq!(entries[0].text.as_deref(), Some(prompt_text));

    let turn = started(&session, prompt_text);
    let prompt = peer.call("session/prompt");
    peer.frame(user_message);
    peer.acp_finish(&prompt, "end_turn", None);
    finished(&session, turn, TurnStatus::Completed);
    peer.close_acp(&session);
}

#[test]
fn acp_tool_content_stops_when_the_next_utf8_character_does_not_fit() {
    let (session, peer) = acp();
    let turn = started(&session, "show tool output");
    let prompt = peer.call("session/prompt");
    let prefix = "x".repeat(1024 * 1024 - 2);
    let mut block_lengths = Vec::new();
    for (kind, block) in [
        (
            "diff",
            json!({"type":"diff","path":"笔记.md","oldText":"a","newText":"b"}),
        ),
        ("text", json!({"type":"text","text":"笔记"})),
    ] {
        peer.update(
            "acp-engine",
            json!({"sessionUpdate":"tool_call_update","toolCallId":kind,"content":[
                {"type":"text","text":prefix},
                {"type":"text","text":""},
                {"type":"text","text":"y"},
                block,
                {"type":"text","text":"z"}
            ]}),
        );
        let AgentEvent::ToolUpdated(update) = next(&session) else {
            panic!("expected tool update for {kind}");
        };
        assert_eq!(update.turn, turn);
        assert!(update.content[0] == prefix);
        assert_eq!(update.content[1], "y");
        block_lengths.push(update.content.iter().map(String::len).collect::<Vec<_>>());
    }
    assert_eq!(block_lengths, [[prefix.len(), 1]; 2]);
    peer.acp_finish(&prompt, "end_turn", None);
    finished(&session, turn, TurnStatus::Completed);
    peer.close_acp(&session);
}

#[test]
fn acp_load_replays_session_text_and_merges_tool_frames_before_ready() {
    let sid = "acp-engine";
    let frames = vec![
        replay_frame(
            sid,
            json!({"sessionUpdate":"user_message_chunk","content":[{"text":"first"},{"type":"image","text":"ignore"}]}),
        ),
        replay_text("unrelated", "agent_message_chunk", "ignore me"),
        replay_text(sid, "user_message_chunk", " question"),
        replay_frame(
            sid,
            json!({"sessionUpdate":"agent_thought_chunk","content":[{"type":"text","text":"Think"},{"text":"ing"}]}),
        ),
        replay_frame(
            sid,
            json!({"sessionUpdate":"tool_call","toolCallId":"tool-a","kind":"search",
            "title":"Look up","status":"in_progress","rawInput":{"hidden":"omitted"}}),
        ),
        replay_text(sid, "agent_message_chunk", "The "),
        replay_frame(
            sid,
            json!({"sessionUpdate":"agent_message_chunk","content":[{"type":"text","text":"an"},{"text":"swer"}]}),
        ),
        replay_frame(
            sid,
            json!({"sessionUpdate":"tool_call_update","toolCallId":"tool-a","status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":"Result"}},
                {"type":"text","text":"Direct"},{"type":"diff","path":"note.md","oldText":"before","newText":"after"},
                {"type":"terminal","text":"Console"},{"type":"terminal","terminalId":"t1"}]}),
        ),
    ];
    let (session, peer) = resume_with_replay(frames);
    let entries = session.replayed_entries();
    assert_eq!(
        entries.iter().map(|entry| entry.kind).collect::<Vec<_>>(),
        [
            ReplayedEntryKind::UserMessage,
            ReplayedEntryKind::AgentThought,
            ReplayedEntryKind::Tool,
            ReplayedEntryKind::AgentMessage,
        ]
    );
    assert_eq!(entries[0].text.as_deref(), Some("first question"));
    assert_eq!(entries[1].text.as_deref(), Some("Thinking"));
    assert_eq!(entries[2].id, "tool-a");
    assert_eq!(entries[2].tool_kind.as_deref(), Some("search"));
    assert_eq!(entries[2].title.as_deref(), Some("Look up"));
    assert_eq!(entries[2].status.as_deref(), Some("completed"));
    assert_eq!(
        entries[2].content,
        ["Result", "Direct", "note.md\n- before\n+ after", "Console"]
    );
    assert_eq!(entries[3].text.as_deref(), Some("The answer"));
    peer.close_acp(&session);
}

#[test]
fn acp_load_replay_limits_entries_and_total_utf8_text() {
    let sid = "acp-engine";
    let frames = (0..4100)
        .map(|number| {
            let kind = if number % 2 == 0 {
                "user_message_chunk"
            } else {
                "agent_message_chunk"
            };
            replay_text(sid, kind, "内容")
        })
        .collect();
    let (session, peer) = resume_with_replay(frames);
    assert_eq!(session.replayed_entries().len(), 4096);
    peer.close_acp(&session);

    let chunk = "界".repeat(300_000);
    let frames = (0..20)
        .map(|_| replay_text(sid, "agent_message_chunk", &chunk))
        .collect();
    let (session, peer) = resume_with_replay(frames);
    let entries = session.replayed_entries();
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    let bytes = entry.text.as_ref().unwrap().len() + entry.id.len();
    assert!((16 * 1024 * 1024 - 2..=16 * 1024 * 1024).contains(&bytes));
    assert!(entry.text.as_ref().unwrap().ends_with('界'));
    peer.close_acp(&session);
}

#[test]
fn codex_transient_retry_is_suppressed_and_terminal_errors_are_classified() {
    let (session, peer) = codex();

    // 1) Transient willRetry: true notifications must NOT emit Error; retries succeed normally.
    let turn1 = started(&session, "transient reconnect");
    let prompt1 = peer.call("turn/start");
    peer.codex_ack(&prompt1, "turn-retry");
    for attempt in 1..=2 {
        peer.frame(json!({
            "method": "error",
            "params": {
                "threadId": "codex-engine",
                "turnId": "turn-retry",
                "willRetry": true,
                "error": {
                    "message": format!("Reconnecting... {attempt}/5"),
                    "codexErrorInfo": "responseStreamDisconnected",
                    "additionalDetails": "Connection reset by peer"
                }
            }
        }));
    }
    peer.frame(json!({
        "method": "item/agentMessage/delta",
        "params": {
            "threadId": "codex-engine",
            "turnId": "turn-retry",
            "itemId": "msg-1",
            "delta": "Back online."
        }
    }));
    peer.codex_finish("turn-retry", "completed");
    assert!(matches!(next(&session), AgentEvent::TextDelta { text, .. } if text == "Back online."));
    finished(&session, turn1, TurnStatus::Completed);

    // 2) Terminal willRetry: false with network codexErrorInfo emits codex_network (and does not duplicate on turn/completed).
    let turn2 = started(&session, "network disconnect");
    let prompt2 = peer.call("turn/start");
    peer.codex_ack(&prompt2, "turn-net");
    peer.frame(json!({
        "method": "error",
        "params": {
            "threadId": "codex-engine",
            "turnId": "turn-net",
            "willRetry": false,
            "error": {
                "message": "Stream disconnected before completion",
                "codexErrorInfo": { "httpConnectionFailed": { "httpStatusCode": null } },
                "additionalDetails": "Connection reset by peer (os error 54)"
            }
        }
    }));
    peer.frame(json!({
        "method": "turn/completed",
        "params": {
            "threadId": "codex-engine",
            "turn": {
                "id": "turn-net",
                "status": "failed",
                "error": {
                    "message": "Stream disconnected before completion",
                    "codexErrorInfo": "responseStreamDisconnected"
                }
            }
        }
    }));
    assert!(matches!(
        next(&session),
        AgentEvent::Error(error)
            if error.code == ErrorCode::ProtocolError && error.stage == "codex_network"
    ));
    finished(&session, turn2, TurnStatus::Failed);

    // 3) Only willRetry: true followed by turn/completed failed with network error emits codex_network before TurnFinished.
    let turn3 = started(&session, "failed after retries");
    let prompt3 = peer.call("turn/start");
    peer.codex_ack(&prompt3, "turn-after-retry");
    peer.frame(json!({
        "method": "error",
        "params": {
            "threadId": "codex-engine",
            "turnId": "turn-after-retry",
            "willRetry": true,
            "error": {
                "message": "Reconnecting... 5/5",
                "additionalDetails": "Proxy timed out while connecting"
            }
        }
    }));
    peer.frame(json!({
        "method": "turn/completed",
        "params": {
            "threadId": "codex-engine",
            "turn": {
                "id": "turn-after-retry",
                "status": "failed",
                "error": {
                    "message": "Request failed",
                    "additionalDetails": "DNS lookup failed to connect to upstream"
                }
            }
        }
    }));
    assert!(matches!(
        next(&session),
        AgentEvent::Error(error)
            if error.code == ErrorCode::ProtocolError && error.stage == "codex_network"
    ));
    finished(&session, turn3, TurnStatus::Failed);

    // 4) Non-network Codex error stays codex_notification (both via error notification and via turn/completed fallback).
    let turn4 = started(&session, "non network error");
    let prompt4 = peer.call("turn/start");
    peer.codex_ack(&prompt4, "turn-proto");
    peer.frame(json!({
        "method": "error",
        "params": {
            "threadId": "codex-engine",
            "turnId": "turn-proto",
            "willRetry": false,
            "error": {
                "message": "Context window exceeded",
                "codexErrorInfo": "contextWindowExceeded"
            }
        }
    }));
    peer.codex_finish("turn-proto", "failed");
    assert!(matches!(
        next(&session),
        AgentEvent::Error(error)
            if error.code == ErrorCode::ProtocolError && error.stage == "codex_notification"
    ));
    finished(&session, turn4, TurnStatus::Failed);

    let turn5 = started(&session, "turn failed non network");
    let prompt5 = peer.call("turn/start");
    peer.codex_ack(&prompt5, "turn-proto-fallback");
    peer.frame(json!({
        "method": "turn/completed",
        "params": {
            "threadId": "codex-engine",
            "turn": {
                "id": "turn-proto-fallback",
                "status": "failed",
                "error": {
                    "message": "Invalid schema argument",
                    "codexErrorInfo": "badRequest"
                }
            }
        }
    }));
    assert!(matches!(
        next(&session),
        AgentEvent::Error(error)
            if error.code == ErrorCode::ProtocolError && error.stage == "codex_notification"
    ));
    finished(&session, turn5, TurnStatus::Failed);
}

#[test]
fn acp_partial_config_option_update_preserves_switched_model_and_never_reverts_to_legacy() {
    let (mut engine, peer) = mock(ACP);
    let model_opt = |current: &str| {
        json!({
            "id": "model",
            "category": "model",
            "currentValue": current,
            "options": [
                {"value": "gemini-4-neon", "name": "Gemini Neon"},
                {"value": "gemini-helium", "name": "Gemini Helium"}
            ]
        })
    };
    let thought_opt = |current: &str| {
        json!({
            "id": "thought_level",
            "category": "thought_level",
            "currentValue": current,
            "options": [
                {"value": "low", "name": "Low"},
                {"value": "high", "name": "High"},
                {"value": "xhigh", "name": "Extra"}
            ]
        })
    };
    let mode_opt = |current: &str| {
        json!({
            "id": "mode",
            "category": "mode",
            "currentValue": current,
            "options": [
                {"value": "default", "name": "Default"},
                {"value": "auto", "name": "Auto"}
            ]
        })
    };
    engine.opening = Some((
        "session/new",
        json!({
            "sessionId": "acp-engine",
            "models": {
                "currentModelId": "gemini-4-neon-high",
                "availableModels": [
                    {"modelId": "gemini-4-neon-high", "name": "Gemini Neon (High)"},
                    {"modelId": "gemini-helium-high", "name": "Gemini Helium (High)"}
                ]
            },
            "configOptions": [model_opt("gemini-4-neon"), thought_opt("high"), mode_opt("default")]
        }),
        vec![],
    ));
    let session = runtime([engine]).start(config(Adapter::Acp)).unwrap();
    peer.init(Adapter::Acp, "session/new");
    ready(&session);
    assert_eq!(
        session.controls().current_model_id.as_deref(),
        Some("gemini-4-neon")
    );

    let peer = std::thread::scope(|scope| {
        let worker = scope.spawn(move || {
            let call = peer.call("session/set_config_option");
            assert_eq!(call["params"]["value"], "gemini-helium");
            peer.frame(json!({
                "jsonrpc": "2.0",
                "id": call["id"],
                "result": {
                    "configOptions": [model_opt("gemini-helium"), thought_opt("high"), mode_opt("default")]
                }
            }));
            let call = peer.call("session/set_config_option");
            assert_eq!(call["params"]["value"], "xhigh");
            peer.frame(json!({
                "jsonrpc": "2.0",
                "id": call["id"],
                "result": {
                    "configOptions": [model_opt("gemini-helium"), thought_opt("xhigh"), mode_opt("default")]
                }
            }));
            peer
        });
        session.set_model("gemini-helium").unwrap();
        assert_eq!(
            control_update(&session).current_model_id.as_deref(),
            Some("gemini-helium")
        );
        session.set_thought_level("xhigh").unwrap();
        assert_eq!(
            control_update(&session).current_thought_level_id.as_deref(),
            Some("xhigh")
        );
        worker.join().unwrap()
    });

    // 1) mode-only partial config_option_update must keep switched model and thought level.
    peer.update(
        "acp-engine",
        json!({
            "sessionUpdate": "config_option_update",
            "configOptions": [mode_opt("auto")]
        }),
    );
    // 2) empty configOptions array must keep both model and thought level.
    peer.update(
        "acp-engine",
        json!({
            "sessionUpdate": "config_option_update",
            "configOptions": []
        }),
    );
    // 3) thought_level-only update must keep switched model (never reverting to legacy gemini-4-neon-high).
    peer.update(
        "acp-engine",
        json!({
            "sessionUpdate": "config_option_update",
            "configOptions": [thought_opt("low")]
        }),
    );
    let updated = control_update(&session);
    assert_eq!(updated.current_model_id.as_deref(), Some("gemini-helium"));
    assert_eq!(updated.current_thought_level_id.as_deref(), Some("low"));
    assert_eq!(updated.models.len(), 2);
    assert_eq!(
        session.identity().model.session_confirmed,
        Some(ModelId("gemini-helium".into()))
    );
    peer.close_acp(&session);
}

#[test]
fn set_permission_mode_hot_switches_interactive_auto_approve_and_rejects_read_only() {
    // 1) ACP Interactive <-> AutoApprove in-place switch + auto-allowing pending AllowOnce approval
    let (session, peer) = acp();
    assert_eq!(
        session
            .set_permission_mode(PermissionMode::Interactive)
            .unwrap(),
        ()
    );
    assert_eq!(
        session
            .set_permission_mode(PermissionMode::ReadOnly)
            .unwrap_err(),
        RuntimeError::new(ErrorCode::UnsupportedCapability, "set_permission_mode")
    );

    let turn = started(&session, "run tool requiring approval");
    let prompt = peer.call("session/prompt");
    peer.approval(json!("perm-1"), "tool-1");
    let req1 = approval(&session, turn);
    assert_eq!(session.state(), SessionState::AwaitingApproval);

    // Hot-switch to AutoApprove while pending: immediately allows perm-1 without tearing down session.
    session
        .set_permission_mode(PermissionMode::AutoApprove)
        .unwrap();
    let allow_reply = peer.outbound.recv_timeout(WAIT).unwrap();
    assert_eq!(allow_reply["id"], "perm-1");
    assert_eq!(
        allow_reply["result"]["outcome"]["optionId"],
        "approve-example"
    );
    assert_eq!(
        next(&session),
        AgentEvent::ApprovalResolved {
            id: req1.id,
            disposition: ApprovalDisposition::Allowed,
        }
    );
    assert_eq!(session.state(), SessionState::Running);

    // Subsequent approval while AutoApprove is auto-allowed immediately.
    peer.approval(json!("perm-2"), "tool-2");
    let req2 = match next(&session) {
        AgentEvent::ApprovalRequested(request) => request,
        other => panic!("expected ApprovalRequested, got {other:?}"),
    };
    let auto_reply = peer.outbound.recv_timeout(WAIT).unwrap();
    assert_eq!(auto_reply["id"], "perm-2");
    assert_eq!(
        auto_reply["result"]["outcome"]["optionId"],
        "approve-example"
    );
    assert_eq!(
        next(&session),
        AgentEvent::ApprovalResolved {
            id: req2.id,
            disposition: ApprovalDisposition::Allowed,
        }
    );

    // Hot-switch back to Interactive mid-turn: approval without AllowOnce stays pending when switched again.
    session
        .set_permission_mode(PermissionMode::Interactive)
        .unwrap();
    peer.frame(json!({
        "jsonrpc": "2.0",
        "id": "perm-always-only",
        "method": "session/request_permission",
        "params": {
            "sessionId": "acp-engine",
            "toolCall": {"toolCallId": "tool-3", "title": "Always-only tool"},
            "options": [
                {"optionId": "always-id", "name": "Always", "kind": "allow_always"},
                {"optionId": "deny-id", "name": "Deny", "kind": "reject_once"}
            ]
        }
    }));
    let req3 = approval(&session, turn);
    assert_eq!(session.state(), SessionState::AwaitingApproval);
    session
        .set_permission_mode(PermissionMode::AutoApprove)
        .unwrap();
    // Must NOT mistakenly deny a pending approval that lacks AllowOnce; still awaits manual decision.
    assert!(
        peer.outbound
            .recv_timeout(Duration::from_millis(60))
            .is_err()
    );
    assert_eq!(session.state(), SessionState::AwaitingApproval);
    session
        .decide(req3.id, ApprovalDecision::AllowAlways)
        .unwrap();
    let always_reply = peer.outbound.recv_timeout(WAIT).unwrap();
    assert_eq!(always_reply["id"], "perm-always-only");
    assert_eq!(always_reply["result"]["outcome"]["optionId"], "always-id");
    assert_eq!(
        next(&session),
        AgentEvent::ApprovalResolved {
            id: req3.id,
            disposition: ApprovalDisposition::Allowed,
        }
    );

    peer.acp_finish(&prompt, "end_turn", None);
    finished(&session, turn, TurnStatus::Completed);
    peer.close_acp(&session);

    // 2) Codex: ReadOnly <-> Interactive/AutoApprove rejected; same mode ReadOnly -> ReadOnly ok;
    // Interactive <-> AutoApprove ok.
    let (codex_ro_engine, codex_ro_peer) = mock(Handshake::Codex);
    let mut ro_cfg = config(Adapter::Codex);
    ro_cfg.permission_mode = PermissionMode::ReadOnly;
    let ro_session = runtime([codex_ro_engine]).start(ro_cfg).unwrap();
    codex_ro_peer.init(Adapter::Codex, "thread/start");
    ready(&ro_session);
    ro_session
        .set_permission_mode(PermissionMode::ReadOnly)
        .unwrap();
    assert_eq!(
        ro_session
            .set_permission_mode(PermissionMode::Interactive)
            .unwrap_err(),
        RuntimeError::new(ErrorCode::UnsupportedCapability, "set_permission_mode")
    );
    assert_eq!(
        ro_session
            .set_permission_mode(PermissionMode::AutoApprove)
            .unwrap_err(),
        RuntimeError::new(ErrorCode::UnsupportedCapability, "set_permission_mode")
    );
    ro_session.close().unwrap();

    let (codex_session, _codex_peer) = codex();
    codex_session
        .set_permission_mode(PermissionMode::AutoApprove)
        .unwrap();
    codex_session
        .set_permission_mode(PermissionMode::Interactive)
        .unwrap();
    assert_eq!(
        codex_session
            .set_permission_mode(PermissionMode::ReadOnly)
            .unwrap_err(),
        RuntimeError::new(ErrorCode::UnsupportedCapability, "set_permission_mode")
    );
    codex_session.close().unwrap();
}

#[test]
fn idle_clock_refreshes_and_pauses_for_manual_approval_then_interrupts_before_exit() {
    let (engine, peer) = mock(ACP);
    let clock = ManualClock::new();
    assert_eq!(Timeouts::default().approval, None);
    assert_eq!(Timeouts::default().turn, Duration::from_secs(300));
    let session = runtime([engine])
        .with_clock(clock.clone())
        .start(config(Adapter::Acp))
        .unwrap();
    peer.init(Adapter::Acp, "session/new");
    ready(&session);

    let turn = started(&session, "steady stream");
    let prompt = peer.call("session/prompt");
    peer.text("start");
    assert!(matches!(next(&session), AgentEvent::TextDelta { .. }));
    for output_tokens in 1..=3 {
        clock.advance_by(299);
        peer.update(
            "acp-engine",
            json!({"sessionUpdate":"usage_update","outputTokens":output_tokens}),
        );
        assert!(matches!(next(&session), AgentEvent::UsageUpdated { .. }));
    }
    peer.approval(json!("unlimited"), "tool");
    let request = approval(&session, turn);
    clock.advance_by(3600);
    assert!(
        peer.outbound
            .recv_timeout(Duration::from_millis(35))
            .is_err()
    );
    session
        .decide(request.id, ApprovalDecision::AllowOnce)
        .unwrap();
    assert_eq!(peer.outbound.recv_timeout(WAIT).unwrap()["id"], "unlimited");
    assert!(matches!(
        next(&session),
        AgentEvent::ApprovalResolved { .. }
    ));
    clock.advance_by(299);
    assert!(
        peer.outbound
            .recv_timeout(Duration::from_millis(35))
            .is_err()
    );
    clock.advance_by(1);
    peer.call("session/cancel");
    clock.advance_by(4);
    assert_eq!(session.state(), SessionState::Cancelling);
    peer.acp_finish(&prompt, "cancelled", None);
    assert_eq!(
        next(&session),
        AgentEvent::Error(RuntimeError::new(ErrorCode::Timeout, "turn"))
    );
    finished(&session, turn, TurnStatus::Failed);

    let turn = started(&session, "unresponsive");
    peer.call("session/prompt");
    peer.text("initial response");
    assert!(matches!(next(&session), AgentEvent::TextDelta { .. }));
    clock.advance_by(300);
    peer.call("session/cancel");
    clock.advance_by(5);
    assert!(
        matches!(next(&session), AgentEvent::TurnFinished { turn: id, status: TurnStatus::Failed, .. } if id == turn)
    );
    assert_eq!(
        next(&session),
        AgentEvent::Error(RuntimeError::new(ErrorCode::Timeout, "turn"))
    );
    assert!(matches!(next(&session), AgentEvent::Exited(exit) if exit.group_reaped));
}

#[test]
fn auto_approve_never_resolves_an_always_only_request_on_arrival_or_hot_switch() {
    for existing_mode in [PermissionMode::Interactive, PermissionMode::AutoApprove] {
        let (engine, peer) = mock(ACP);
        let mut config = config(Adapter::Acp);
        config.permission_mode = existing_mode;
        let session = runtime([engine]).start(config).unwrap();
        peer.init(Adapter::Acp, "session/new");
        ready(&session);
        let turn = started(&session, "manual permanent permission");
        let prompt = peer.call("session/prompt");
        peer.frame(
            json!({"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{
                "sessionId":"acp-engine",
                "toolCall":{"toolCallId":"tool"},
                "options":[{"optionId":"remember","name":"Remember","kind":"allow_always"}]
            }}),
        );
        let request = approval(&session, turn);
        session
            .set_permission_mode(PermissionMode::AutoApprove)
            .unwrap();
        assert!(
            peer.outbound
                .recv_timeout(Duration::from_millis(35))
                .is_err()
        );
        assert_eq!(session.state(), SessionState::AwaitingApproval);
        session
            .decide(request.id, ApprovalDecision::AllowAlways)
            .unwrap();
        assert_eq!(
            peer.outbound.recv_timeout(WAIT).unwrap()["result"]["outcome"]["optionId"],
            "remember"
        );
        assert!(matches!(
            next(&session),
            AgentEvent::ApprovalResolved { .. }
        ));
        peer.acp_finish(&prompt, "end_turn", None);
        finished(&session, turn, TurnStatus::Completed);
        peer.close_acp(&session);
    }
}

#[test]
fn large_frames_and_per_turn_text_budget_allow_multiple_long_turns() {
    let (session, peer) = acp();
    let text = "x".repeat(2 * 1024 * 1024);
    for _ in 0..2 {
        let turn = started(&session, "large output");
        let prompt = peer.call("session/prompt");
        for _ in 0..5 {
            peer.text(&text);
            assert!(
                matches!(next(&session), AgentEvent::TextDelta { text: body, .. } if body == text)
            );
        }
        peer.acp_finish(&prompt, "end_turn", None);
        finished(&session, turn, TurnStatus::Completed);
    }
    peer.close_acp(&session);
}

#[test]
fn acp_open_notifications_and_empty_config_response_update_controls_and_replay() {
    let model = |id, current| {
        json!({"sessionUpdate":"config_option_update","configOptions":[{
            "id":id,"category":"model","currentValue":current,
            "options":[{"value":"initial"},{"value":"selected"},{"value":"normalized"}]
        }]})
    };
    for method in ["session/new", "session/resume"] {
        let handshake = Handshake::Acp {
            load: false,
            resume: true,
            close: true,
            reject_resume: false,
        };
        let (mut engine, peer) = mock(handshake);
        let update = |session, update| json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":update}});
        engine.opening = Some((
            method,
            json!({"sessionId":"acp-engine"}),
            vec![
                update("unrelated", model("other", "normalized")),
                update("acp-engine", model("model", "initial")),
                update(
                    "acp-engine",
                    json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"replay"}}),
                ),
            ],
        ));
        let runtime = runtime([engine]);
        let session = if method == "session/new" {
            runtime.start(config(Adapter::Acp))
        } else {
            runtime.resume(config(Adapter::Acp), EngineSessionId("acp-engine".into()))
        }
        .unwrap();
        peer.init(Adapter::Acp, method);
        ready(&session);
        assert_eq!(
            session.controls().current_model_id.as_deref(),
            Some("initial")
        );
        if method == "session/resume" {
            assert_eq!(
                session.replayed_entries()[0].text.as_deref(),
                Some("replay")
            );
        } else {
            assert!(session.replayed_entries().is_empty());
        }
        let (control, events) = session.split();
        for (requested, reported, expected) in [
            ("selected", None, "selected"),
            ("initial", Some("normalized"), "normalized"),
        ] {
            std::thread::scope(|scope| {
                let task = scope.spawn(|| control.set_model(requested));
                let rpc = peer.call("session/set_config_option");
                assert_eq!(rpc["params"]["configId"], "model");
                if let Some(reported) = reported {
                    peer.frame(update("acp-engine", model("model", reported)));
                }
                peer.frame(json!({"jsonrpc":"2.0","id":rpc["id"],"result":{}}));
                task.join().unwrap().unwrap();
                assert_eq!(
                    control.controls().current_model_id.as_deref(),
                    Some(expected)
                );
                assert!(matches!(
                    events.recv_timeout(WAIT).unwrap(),
                    AgentEvent::ControlsUpdated(_)
                ));
            });
        }
        control.close().unwrap();
    }
}

#[test]
fn codex_resume_replays_items_and_discovers_paginated_models_with_default_effort() {
    let (mut engine, peer) = mock(Handshake::Codex);
    engine.opening = Some((
        "thread/resume",
        json!({"model":"confirmed-model","thread":{"id":"codex-engine","turns":[
            {"items":[
                {"type":"userMessage","content":[{"type":"text","text":"question"},{"type":"image","url":"ignored"}]},
                {"type":"reasoning","summary":["thinking"],"content":["details"]},
                {"type":"commandExecution","id":"tool-1","command":"echo","aggregatedOutput":"result","status":"completed"},
                {"type":"agentMessage","text":"answer"}
            ]},
            {"items":[{"type":"agentMessage","text":"next turn"},{"type":"unknown"}]}
        ]}}),
        vec![],
    ));
    let session = runtime([engine])
        .resume(
            config(Adapter::Codex),
            EngineSessionId("codex-engine".into()),
        )
        .unwrap();
    peer.init(Adapter::Codex, "thread/resume");
    ready(&session);
    let entries = session.replayed_entries();
    assert_eq!(
        entries.iter().map(|e| e.kind).collect::<Vec<_>>(),
        vec![
            ReplayedEntryKind::UserMessage,
            ReplayedEntryKind::AgentThought,
            ReplayedEntryKind::Tool,
            ReplayedEntryKind::AgentMessage,
            ReplayedEntryKind::AgentMessage,
        ]
    );
    assert_eq!(entries[0].text.as_deref(), Some("question"));
    assert_eq!(entries[1].text.as_deref(), Some("thinking\ndetails"));
    assert_eq!(entries[2].content, ["result"]);
    assert_eq!(entries[3].text.as_deref(), Some("answer"));
    assert_eq!(entries[4].text.as_deref(), Some("next turn"));
    let first = peer.call("model/list");
    peer.frame(
        json!({"id":first["id"],"result":{"data":[{"id":"other"}],"nextCursor":"page-two"}}),
    );
    assert!(control_update(&session).current_thought_level_id.is_none());
    let second = peer.call("model/list");
    assert_eq!(second["params"]["cursor"], "page-two");
    peer.frame(
        json!({"id":second["id"],"result":{"data":[{"id":"other"},{"model":"confirmed-model",
            "defaultReasoningEffort":"high","supportedReasoningEfforts":[{"reasoningEffort":"high"}]
        }]}}),
    );
    let controls = control_update(&session);
    assert_eq!(controls.models.len(), 2);
    assert_eq!(controls.current_thought_level_id.as_deref(), Some("high"));
    session.close().unwrap();
}

#[test]
fn probes_use_only_initialize_and_distinguish_handshake_errors() {
    for (frame, expected) in [
        (
            json!({"error":{"code":-32000,"message":"private"}}),
            Some((ErrorCode::ProtocolError, "auth_required")),
        ),
        (
            json!({"result":{"protocolVersion":9}}),
            Some((ErrorCode::UnsupportedCapability, "acp_version")),
        ),
        (Value::Null, Some((ErrorCode::TransportClosed, "eof"))),
        (
            json!({"result":{"protocolVersion":1,"agentInfo":{"name":"  Vendor  ","title":"  ","version":"1.0"},
            "agentCapabilities":{"loadSession":true,"mcpCapabilities":{"http":true}},
            "authMethods":[{"name":" ","id":"browser","secret":"hidden"},{"name":"Device"}]}}),
            None,
        ),
    ] {
        let (engine, peer) = mock(Handshake::Silent);
        let worker = std::thread::spawn(move || runtime([engine]).probe(config(Adapter::Acp)));
        let initialize = peer.call("initialize");
        if frame.is_null() {
            peer.inbound.send(TransportEvent::Eof).unwrap();
        } else {
            if expected.is_none() {
                peer.frame(json!({"jsonrpc":"2.0","id":20,"method":"session/request_permission"}));
            }
            let mut frame = frame;
            frame["id"] = initialize["id"].clone();
            frame["jsonrpc"] = json!("2.0");
            peer.frame(frame);
        }
        let result = worker.join().unwrap();
        if let Some((code, stage)) = expected {
            let error = result.unwrap_err();
            assert_eq!((error.code, error.stage), (code, stage));
            if stage == "auth_required" {
                assert_eq!(error.protocol_code, Some(-32000));
            }
        } else {
            let result = result.unwrap();
            assert_eq!(result.server.name.as_deref(), Some("Vendor"));
            assert_eq!(result.server.version.as_deref(), Some("1.0"));
            assert_eq!(result.server.title, None);
            assert_eq!(result.auth_methods, ["browser", "Device"]);
            assert!(result.capabilities.load_session && result.capabilities.mcp_http);
        }
        assert!(peer.outbound.try_recv().is_err());
    }
}
