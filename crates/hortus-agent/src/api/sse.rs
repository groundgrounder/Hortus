use super::{ApiError, ApiFormat, ApiResult};
use crate::{TurnUsage, UsageScope};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Buffer bytes until an entire line is available. Network chunks can end inside a code point.
#[derive(Default)]
pub(super) struct SseDecoder {
    seen: usize,
    line: Vec<u8>,
    event: String,
    data: String,
    has_data: bool,
    after_cr: bool,
    first_line: bool,
}

impl SseDecoder {
    pub(super) fn feed(
        &mut self,
        bytes: &[u8],
        mut dispatch: impl FnMut(&str, &str) -> ApiResult<bool>,
    ) -> ApiResult<bool> {
        self.seen = self.seen.saturating_add(bytes.len());
        if self.seen > MAX_BYTES {
            return Err(ApiError::ProtocolError);
        }
        for &byte in bytes {
            if std::mem::take(&mut self.after_cr) && byte == b'\n' {
                continue;
            }
            if !matches!(byte, b'\r' | b'\n') {
                self.line.push(byte);
                continue;
            }
            self.after_cr = byte == b'\r';
            if !self.process_line(&mut dispatch)? {
                self.line.clear();
                return Ok(false);
            }
            self.line.clear();
        }
        Ok(true)
    }

    pub(super) fn finish(
        &mut self,
        mut dispatch: impl FnMut(&str, &str) -> ApiResult<bool>,
    ) -> ApiResult<()> {
        if !self.line.is_empty() {
            let keep_going = self.process_line(&mut dispatch)?;
            self.line.clear();
            if !keep_going {
                return Ok(());
            }
        }
        if self.has_data || self.event == "error" {
            let _ = dispatch(&self.event, &self.data)?;
            self.data.clear();
            self.has_data = false;
            self.event.clear();
        }
        Ok(())
    }

    fn process_line(
        &mut self,
        dispatch: &mut impl FnMut(&str, &str) -> ApiResult<bool>,
    ) -> ApiResult<bool> {
        let mut line = std::str::from_utf8(&self.line).map_err(|_| ApiError::ProtocolError)?;
        if !self.first_line {
            self.first_line = true;
            line = line.trim_start_matches('\u{feff}');
        }
        if line.is_empty() {
            if self.has_data || self.event == "error" {
                let keep_going = dispatch(&self.event, &self.data)?;
                self.data.clear();
                self.has_data = false;
                if !keep_going {
                    return Ok(false);
                }
            }
            self.event.clear();
        } else {
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => self.event = value.to_owned(),
                "data" => {
                    if self.has_data {
                        self.data.push('\n');
                    }
                    self.data.push_str(value);
                    self.has_data = true;
                }
                _ => {}
            }
        }
        Ok(true)
    }
}

#[derive(Default)]
pub(super) struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
    input: Option<Value>,
}

impl ToolCall {
    pub(super) fn input(&self) -> ApiResult<Value> {
        let input = if self.arguments.is_empty() {
            self.input.clone().unwrap_or_else(|| json!({}))
        } else {
            serde_json::from_str(&self.arguments).map_err(|_| ApiError::ProtocolError)?
        };
        if !input.is_object() {
            return Err(ApiError::ProtocolError);
        }
        Ok(input)
    }

    fn wire(&self, format: ApiFormat) -> Value {
        match format {
            ApiFormat::OpenAi => json!({
                "id": self.id, "type": "function",
                "function": { "name": self.name, "arguments": self.arguments }
            }),
            ApiFormat::Anthropic => json!({
                "type": "tool_use", "id": self.id, "name": self.name,
                "input": self.input().unwrap_or_else(|_| json!({}))
            }),
        }
    }
}

enum Block {
    Text(String),
    Thinking { text: String, signature: String },
    RedactedThinking(String),
    Tool(ToolCall),
}

pub(super) enum Delta<'a> {
    Text(&'a str),
    Thought(&'a str),
    Usage,
}

pub(super) struct Reply {
    pub model: Option<String>,
    pub usage: TurnUsage,
    pub stop_reason: Option<String>,
    text: String,
    thought: String,
    reasoning_field: Option<&'static str>,
    blocks: BTreeMap<u64, Block>,
    open_calls: BTreeMap<u64, ToolCall>,
    done: bool,
}

impl Default for Reply {
    fn default() -> Self {
        Self {
            model: None,
            usage: TurnUsage::empty(UsageScope::Turn),
            stop_reason: None,
            text: String::new(),
            thought: String::new(),
            reasoning_field: None,
            blocks: BTreeMap::new(),
            open_calls: BTreeMap::new(),
            done: false,
        }
    }
}

impl Reply {
    pub(super) fn apply(
        &mut self,
        format: ApiFormat,
        event: &str,
        data: &str,
        emit: &mut impl FnMut(Delta<'_>),
    ) -> ApiResult<bool> {
        if format == ApiFormat::OpenAi && data.trim() == "[DONE]" && event != "error" {
            self.done = true;
            return Ok(false);
        }
        let value: Value = serde_json::from_str(data).map_err(|_| ApiError::ProtocolError)?;
        if event == "error" || value.get("error").is_some_and(|error| !error.is_null()) {
            return Err(stream_error(&value));
        }
        match format {
            ApiFormat::OpenAi => self.openai(&value, emit)?,
            ApiFormat::Anthropic => self.anthropic(event, &value, emit)?,
        }
        Ok(!self.done)
    }

    pub(super) fn finish(&self, format: ApiFormat) -> ApiResult<()> {
        let calls = self.calls();
        let ended = self.done || (format == ApiFormat::OpenAi && self.stop_reason.is_some());
        let expected_calls = match self.stop_reason.as_deref() {
            Some("tool_calls" | "tool_use") => !calls.is_empty(),
            Some("stop") if format == ApiFormat::OpenAi => true,
            Some(_) => calls.is_empty(),
            None => true,
        };
        if ended
            && expected_calls
            && calls
                .iter()
                .all(|call| !call.id.is_empty() && !call.name.is_empty())
        {
            Ok(())
        } else {
            Err(ApiError::ProtocolError)
        }
    }

    fn openai(&mut self, value: &Value, emit: &mut impl FnMut(Delta<'_>)) -> ApiResult<()> {
        if let Some(model) = value["model"].as_str() {
            self.model = Some(model.to_owned());
        }
        if let Some(choices) = value["choices"].as_array() {
            if let Some(choice) = choices
                .iter()
                .find(|choice| choice["index"].as_u64().unwrap_or(0) == 0)
            {
                if let Some(reason) = choice["finish_reason"].as_str() {
                    self.stop_reason = Some(reason.to_owned());
                }
                let delta = &choice["delta"];
                if let Some(text) = delta["content"].as_str() {
                    self.text.push_str(text);
                    emit(Delta::Text(text));
                }
                for key in ["reasoning_content", "reasoning"] {
                    if let Some(thought) = delta[key].as_str().filter(|text| !text.is_empty()) {
                        self.thought.push_str(thought);
                        self.reasoning_field.get_or_insert(key);
                        emit(Delta::Thought(thought));
                        break;
                    }
                }
                if let Some(calls) = delta["tool_calls"].as_array() {
                    for call in calls {
                        let index = call["index"].as_u64().ok_or(ApiError::ProtocolError)?;
                        let entry = self.open_calls.entry(index).or_default();
                        append_call_identity(&mut entry.id, &call["id"]);
                        append_call_identity(&mut entry.name, &call["function"]["name"]);
                        append(&mut entry.arguments, &call["function"]["arguments"]);
                    }
                }
            }
        } else if !value["usage"].is_object() {
            return Err(ApiError::ProtocolError);
        }
        self.update_usage(&value["usage"], format_usage_openai, emit);
        Ok(())
    }

    fn anthropic(
        &mut self,
        event: &str,
        value: &Value,
        emit: &mut impl FnMut(Delta<'_>),
    ) -> ApiResult<()> {
        let kind = value["type"].as_str().unwrap_or(event);
        match kind {
            "message_start" => {
                let message = &value["message"];
                self.model = message["model"].as_str().map(str::to_owned);
                self.update_usage(&message["usage"], format_usage_anthropic, emit);
            }
            "content_block_start" => {
                let index = index(value)?;
                let block = &value["content_block"];
                let block = match block["type"].as_str() {
                    Some("text") => {
                        let text = block["text"].as_str().unwrap_or_default();
                        emit(Delta::Text(text));
                        Block::Text(text.to_owned())
                    }
                    Some("thinking") => {
                        let thinking = block["thinking"].as_str().unwrap_or_default();
                        emit(Delta::Thought(thinking));
                        Block::Thinking {
                            text: thinking.to_owned(),
                            signature: block["signature"].as_str().unwrap_or_default().to_owned(),
                        }
                    }
                    Some("redacted_thinking") => Block::RedactedThinking(
                        block["data"].as_str().unwrap_or_default().to_owned(),
                    ),
                    Some("tool_use") => Block::Tool(ToolCall {
                        id: block["id"].as_str().unwrap_or_default().to_owned(),
                        name: block["name"].as_str().unwrap_or_default().to_owned(),
                        input: block.get("input").cloned(),
                        ..ToolCall::default()
                    }),
                    _ => return Ok(()),
                };
                if self.blocks.insert(index, block).is_some() {
                    return Err(ApiError::ProtocolError);
                }
            }
            "content_block_delta" => {
                let delta = &value["delta"];
                match (self.blocks.get_mut(&index(value)?), delta["type"].as_str()) {
                    (Some(Block::Text(text)), Some("text_delta")) => {
                        let part = delta["text"].as_str().ok_or(ApiError::ProtocolError)?;
                        text.push_str(part);
                        emit(Delta::Text(part));
                    }
                    (Some(Block::Thinking { text, .. }), Some("thinking_delta")) => {
                        let part = delta["thinking"].as_str().ok_or(ApiError::ProtocolError)?;
                        text.push_str(part);
                        emit(Delta::Thought(part));
                    }
                    (Some(Block::Thinking { signature, .. }), Some("signature_delta")) => {
                        append(signature, &delta["signature"]);
                    }
                    (Some(Block::Tool(call)), Some("input_json_delta")) => {
                        append(&mut call.arguments, &delta["partial_json"]);
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                self.stop_reason = value["delta"]["stop_reason"].as_str().map(str::to_owned);
                self.update_usage(&value["usage"], format_usage_anthropic, emit);
            }
            "message_stop" => self.done = true,
            "content_block_stop" | "ping" => {}
            _ => {} // Anthropic can introduce additional event types.
        }
        Ok(())
    }

    fn update_usage(
        &mut self,
        value: &Value,
        map: fn(&Value) -> TurnUsage,
        emit: &mut impl FnMut(Delta<'_>),
    ) {
        let update = map(value);
        if !update.is_empty() {
            self.usage.merge(update);
            emit(Delta::Usage);
        }
    }

    pub(super) fn calls(&self) -> Vec<&ToolCall> {
        self.open_calls
            .values()
            .chain(self.blocks.values().filter_map(|block| match block {
                Block::Tool(call) => Some(call),
                _ => None,
            }))
            .collect()
    }

    pub(super) fn assistant(&self, format: ApiFormat) -> Value {
        match format {
            ApiFormat::OpenAi => {
                let mut message = json!({ "role": "assistant", "content": self.text });
                if !self.open_calls.is_empty() {
                    if self.text.is_empty() {
                        message["content"] = Value::Null;
                    }
                    message["tool_calls"] = Value::Array(
                        self.open_calls
                            .values()
                            .map(|call| call.wire(format))
                            .collect(),
                    );
                }
                if let Some(field) = self.reasoning_field {
                    message[field] = json!(self.thought);
                }
                message
            }
            ApiFormat::Anthropic => {
                let mut content: Vec<_> = self.blocks.values().filter_map(|block| {
                    Some(match block {
                        Block::Text(text) if text.is_empty() => return None,
                        Block::Text(text) => json!({ "type": "text", "text": text }),
                        Block::Thinking { text, signature } if !signature.is_empty() => {
                            json!({ "type": "thinking", "thinking": text, "signature": signature })
                        }
                        Block::Thinking { .. } => return None,
                        Block::RedactedThinking(data) => json!({ "type": "redacted_thinking", "data": data }),
                        Block::Tool(call) => call.wire(format),
                    })
                }).collect();
                if content.is_empty() {
                    content.push(json!({ "type": "text", "text": " " }));
                }
                json!({ "role": "assistant", "content": content })
            }
        }
    }
}

fn index(value: &Value) -> ApiResult<u64> {
    value["index"].as_u64().ok_or(ApiError::ProtocolError)
}

fn append(text: &mut String, value: &Value) {
    if let Some(part) = value.as_str() {
        text.push_str(part);
    }
}

fn append_call_identity(text: &mut String, value: &Value) {
    let Some(part) = value.as_str() else {
        return;
    };
    if part.is_empty() || (!text.is_empty() && text == part) {
        return;
    }
    text.push_str(part);
}

fn format_usage_openai(value: &Value) -> TurnUsage {
    TurnUsage {
        input: value["prompt_tokens"].as_u64(),
        output: value["completion_tokens"].as_u64(),
        cache_read: value["prompt_tokens_details"]["cached_tokens"].as_u64(),
        reasoning: value["completion_tokens_details"]["reasoning_tokens"].as_u64(),
        total: value["total_tokens"].as_u64(),
        ..TurnUsage::empty(UsageScope::Turn)
    }
}

fn format_usage_anthropic(value: &Value) -> TurnUsage {
    TurnUsage {
        input: value["input_tokens"].as_u64(),
        output: value["output_tokens"].as_u64(),
        cache_read: value["cache_read_input_tokens"].as_u64(),
        cache_write: value["cache_creation_input_tokens"].as_u64(),
        ..TurnUsage::empty(UsageScope::Turn)
    }
}

fn stream_error(value: &Value) -> ApiError {
    match value["error"]["type"]
        .as_str()
        .or_else(|| value["error"]["code"].as_str())
    {
        Some("authentication_error" | "permission_error" | "invalid_api_key") => {
            ApiError::AuthRequired
        }
        Some("rate_limit_error" | "rate_limit_exceeded") => ApiError::RateLimited,
        Some("overloaded_error" | "api_error") => ApiError::NetworkError,
        _ => ApiError::ProtocolError,
    }
}
