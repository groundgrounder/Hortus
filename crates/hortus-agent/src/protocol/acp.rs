use super::*;

pub(super) fn capabilities(result: &Value) -> RuntimeResult<Capabilities> {
    if result["protocolVersion"].as_u64() != Some(1) {
        return Err(RuntimeError::new(
            ErrorCode::UnsupportedCapability,
            "acp_version",
        ));
    }
    let agent = &result["agentCapabilities"];
    let session = &agent["sessionCapabilities"];
    let mcp = &agent["mcpCapabilities"];
    let supported = |value: &Value| value.is_object() || value.as_bool() == Some(true);
    Ok(Capabilities {
        load_session: supported(&agent["loadSession"]),
        resume_session: supported(&session["resume"]),
        close_session: supported(&session["close"]),
        mcp_stdio: true,
        mcp_http: supported(&mcp["http"]),
        mcp_sse: supported(&mcp["sse"]),
        interactive_approval: true,
        read_only: false,
    })
}

pub(super) fn open(
    protocol: &Protocol,
    resume: Option<&EngineSessionId>,
    caps: &Capabilities,
) -> RuntimeResult<(&'static str, Value)> {
    let mcp: Vec<_> = protocol.mcp.iter().map(|server| json!({
        "name":server.name,"command":server.command,"args":server.args,
        "env":server.env.iter().map(|(name,value)| json!({"name":name,"value":value})).collect::<Vec<_>>()
    })).collect();
    let mut params = json!({"cwd":protocol.cwd,"mcpServers":mcp});
    let method = match resume {
        None => "session/new",
        Some(id) => {
            params["sessionId"] = json!(id.0);
            if caps.load_session {
                "session/load"
            } else if caps.resume_session {
                "session/resume"
            } else {
                return Err(RuntimeError::new(
                    ErrorCode::ResumeUnavailable,
                    "acp_resume",
                ));
            }
        }
    };
    Ok((method, params))
}

pub(super) fn updates(params: &Value) -> Vec<Update> {
    let update = &params["update"];
    match update["sessionUpdate"].as_str() {
        Some(kind @ ("agent_message_chunk" | "agent_thought_chunk" | "user_message_chunk")) => {
            let thought = kind == "agent_thought_chunk";
            let item = string(&update["itemId"]).unwrap_or_else(|| kind.into());
            text_chunks(&update["content"])
                .map(|text| Update::Text {
                    item: item.clone(),
                    text: text.to_owned(),
                    thought,
                })
                .collect()
        }
        Some("tool_call" | "tool_call_update") => string(&update["toolCallId"])
            .map(|item| {
                let raw = &update["rawOutput"];
                let mut structured = Vec::new();
                capture(raw, &mut structured);
                capture(&raw["details"], &mut structured);
                if let Some(commands) = raw["details"]["toolCommands"].as_array() {
                    for command in commands {
                        capture(command, &mut structured);
                        capture(&command["inner"], &mut structured);
                    }
                }
                Update::Tool {
                    item,
                    tool: ToolFields {
                        kind: string(&update["kind"]),
                        title: string(&update["title"]),
                        status: string(&update["status"]),
                        structured,
                        content: tool_content(&update["content"]),
                    },
                }
            })
            .into_iter()
            .collect(),
        Some("usage_update") => {
            let scope = usage_scope(&update["scope"], UsageScope::Unspecified);
            usage(update, scope)
                .map(Update::Usage)
                .into_iter()
                .collect()
        }
        _ => vec![],
    }
}

pub(crate) fn tool_content(content: &Value) -> Vec<String> {
    const MAX_BLOCKS: usize = 256;
    const MAX_BYTES: usize = 1024 * 1024;
    const DIFF_FIELD_BYTES: usize = 16 * 1024;
    let mut bytes_left = MAX_BYTES;
    let mut output = Vec::new();
    for block in blocks(content) {
        let mut excerpt = String::new();
        match block["type"].as_str() {
            Some("diff") => {
                for (prefix, key) in [("", "path"), ("\n- ", "oldText"), ("\n+ ", "newText")] {
                    if let Some(text) = block[key].as_str() {
                        excerpt.push_str(prefix);
                        excerpt.push_str(
                            &text[..text.floor_char_boundary(text.len().min(DIFF_FIELD_BYTES))],
                        );
                    }
                }
            }
            _ => {
                let nested = &block["content"];
                let text = match block["type"].as_str() {
                    Some("terminal") => block["text"].as_str().or_else(|| nested["text"].as_str()),
                    Some("content") | None => text_block(nested),
                    _ => text_block(block),
                };
                if let Some(text) = text {
                    excerpt.push_str(&text[..text.floor_char_boundary(text.len().min(bytes_left))]);
                }
            }
        }
        if !excerpt.is_empty() {
            excerpt.truncate(excerpt.floor_char_boundary(excerpt.len().min(bytes_left)));
            bytes_left -= excerpt.len();
            output.push(excerpt);
            if bytes_left == 0 || output.len() == MAX_BLOCKS {
                break;
            }
        }
    }
    output
}

pub(crate) fn text_chunks(value: &Value) -> impl Iterator<Item = &str> {
    blocks(value).iter().filter_map(text_block)
}

fn blocks(value: &Value) -> &[Value] {
    value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(value))
}

fn text_block(value: &Value) -> Option<&str> {
    if value.get("type").is_none() || value["type"] == "text" {
        value["text"].as_str()
    } else {
        None
    }
}

fn capture(value: &Value, out: &mut Vec<StructuredContent>) {
    if let Some(content) = value
        .get("structuredContent")
        .filter(|content| !content.is_null())
    {
        out.push(StructuredContent(content.to_string()));
    }
}

fn usage(value: &Value, scope: UsageScope) -> Option<TurnUsage> {
    let fields = value.get("usage").unwrap_or(value);
    let reported_cost = cost(value.get("cost").unwrap_or(&fields["cost"]), scope);
    let usage = TurnUsage {
        input: fields["inputTokens"].as_u64(),
        output: fields["outputTokens"].as_u64(),
        cache_read: fields["cachedReadTokens"].as_u64(),
        cache_write: fields["cachedWriteTokens"].as_u64(),
        reasoning: fields["thoughtTokens"].as_u64(),
        total: fields["totalTokens"].as_u64(),
        cost: reported_cost,
        scope,
    };
    (!usage.is_empty()).then_some(usage)
}

pub(super) fn finished(result: &Value) -> RuntimeResult<Finish> {
    let status = match result["stopReason"].as_str() {
        Some("end_turn" | "max_tokens" | "max_turn_requests" | "refusal") => TurnStatus::Completed,
        Some("cancelled") => TurnStatus::Cancelled,
        _ => return Err(error("acp_stop_reason")),
    };
    Ok(Finish {
        status,
        usage: usage(
            &result["usage"],
            usage_scope(&result["usage"]["scope"], UsageScope::Turn),
        ),
        model: model_id(&result["modelId"]).or_else(|| model_id(&result["model"])),
    })
}

pub(super) fn approval(method: &str, params: &Value) -> Option<Approval> {
    match method {
        "session/request_permission" => {
            let tool = &params["toolCall"];
            let choices = params["options"]
                .as_array()?
                .iter()
                .filter_map(|option| {
                    let id = option["optionId"].as_str()?;
                    let kind = match option["kind"].as_str()? {
                        "allow_once" => ApprovalOptionKind::AllowOnce,
                        "allow_always" => ApprovalOptionKind::AllowAlways,
                        "reject_once" => ApprovalOptionKind::RejectOnce,
                        "reject_always" => ApprovalOptionKind::RejectAlways,
                        _ => return None,
                    };
                    Some(Choice::new(id, option["name"].as_str().unwrap_or(id), kind))
                })
                .collect();
            Some(Approval {
                route: ApprovalRoute::AcpPermission,
                title: string(&tool["title"]),
                item: string(&tool["toolCallId"]),
                choices,
            })
        }
        "elicitation/create" => form(params),
        _ => None,
    }
}

fn form(params: &Value) -> Option<Approval> {
    let schema = &params["requestedSchema"];
    let properties = schema["properties"].as_object()?;
    if params.get("mode").is_some_and(|mode| mode != "form") || properties.len() != 1 {
        return None;
    }
    let choices: Vec<_> = properties.get("value")?["enum"]
        .as_array()?
        .iter()
        .map(|value| {
            let value = value.as_str()?;
            let normalized = value.trim().to_ascii_lowercase().replace([' ', '-'], "_");
            let kind = match normalized.as_str() {
                "approve" | "allow" | "accept" | "approve_once" | "allow_once" | "accept_once"
                | "once" => ApprovalOptionKind::AllowOnce,
                "always" | "approve_always" | "allow_always" | "accept_always" | "always_allow"
                | "always_approve" => ApprovalOptionKind::AllowAlways,
                "deny" | "reject" | "decline" | "deny_once" | "reject_once" => {
                    ApprovalOptionKind::RejectOnce
                }
                "deny_always" | "reject_always" | "always_deny" => ApprovalOptionKind::RejectAlways,
                _ => return None,
            };
            Some(Choice::new(value, value, kind))
        })
        .collect::<Option<_>>()?;
    if !choices.iter().any(allowed) || !choices.iter().any(|choice| !allowed(choice)) {
        return None;
    }
    Some(Approval {
        route: ApprovalRoute::AcpForm,
        title: string(&params["message"]),
        item: None,
        choices,
    })
}
