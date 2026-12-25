use serde_json::Value;
use std::io;

const RETAINED_TEXT_BYTES: usize = 4096;

/// Preserve valid transcripts within the budget byte for byte. For oversized
/// timelines, shorten older tool output and thoughts before removing entries.
pub fn trim_transcript_json(json: &str, max_bytes: usize) -> io::Result<(String, bool)> {
    if json.len() <= max_bytes {
        serde_json::from_str::<serde::de::IgnoredAny>(json)
            .map_err(|_| io::Error::other("history.invalid_transcript"))?;
        return Ok((json.to_owned(), false));
    }
    let mut value: Value =
        serde_json::from_str(json).map_err(|_| io::Error::other("history.invalid_transcript"))?;
    let object = value.as_object_mut().ok_or_else(too_large)?;
    if !object.get("items").is_some_and(Value::is_array) {
        return Err(too_large());
    }
    object.insert("truncated".into(), Value::Bool(true));
    let mut size = encoded_len(&value)?;
    let items = value["items"].as_array_mut().unwrap();

    for (kind, field) in [("tool", "output"), ("thought", "text")] {
        for item in items.iter_mut() {
            if size <= max_bytes {
                break;
            }
            let Some(steps) = trace_steps(item) else {
                continue;
            };
            for step in steps {
                if size <= max_bytes {
                    break;
                }
                let Some(text) = trace_text(step, kind, field) else {
                    continue;
                };
                let Some(original) = text
                    .as_str()
                    .filter(|text| text.len() > RETAINED_TEXT_BYTES + '…'.len_utf8())
                else {
                    continue;
                };
                let end = original.floor_char_boundary(RETAINED_TEXT_BYTES);
                let shortened = Value::String(format!("{}…", &original[..end]));
                let delta = encoded_len(text)?.saturating_sub(encoded_len(&shortened)?);
                size = size.saturating_sub(delta);
                *text = shortened;
            }
        }
    }

    let mut discard = 0;
    while size > max_bytes && discard < items.len() {
        size = size
            .saturating_sub(encoded_len(&items[discard])? + usize::from(discard + 1 < items.len()));
        discard += 1;
    }
    if size > max_bytes {
        return Err(too_large());
    }
    items.drain(..discard);
    let result = serde_json::to_string(&value).map_err(io::Error::other)?;
    Ok((result, true))
}

fn trace_steps(item: &mut Value) -> Option<&mut Vec<Value>> {
    if item["kind"] == "trace_group" {
        item.get_mut("steps")?.as_array_mut()
    } else {
        // Swift Codable represents associated values as {"traceGroup":{"_0":{...}}}.
        item.get_mut("traceGroup")?
            .get_mut("_0")?
            .get_mut("steps")?
            .as_array_mut()
    }
}

fn trace_text<'a>(step: &'a mut Value, kind: &str, field: &str) -> Option<&'a mut Value> {
    if step["step_kind"] == kind {
        step.get_mut(field)
    } else {
        step.get_mut(kind)?.get_mut("_0")?.get_mut(field)
    }
}

fn encoded_len(value: &Value) -> io::Result<usize> {
    Ok(serde_json::to_vec(value).map_err(io::Error::other)?.len())
}

fn too_large() -> io::Error {
    io::Error::other("history.transcript_too_large")
}

/// Extract human-readable user and assistant messages from either desktop transcript
/// format (macOS Swift `Codable` or Linux Rust `serde_json`), ignoring JSON field names
/// and internal trace/approval metadata.
pub(crate) fn extract_conversation_texts(json: &str) -> Option<Vec<String>> {
    let value: Value = serde_json::from_str(json).ok()?;
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| value.as_array())?;
    let mut texts = Vec::new();
    for item in items {
        let Some(object) = item.as_object() else {
            continue;
        };
        if let Some(kind) = object.get("kind").and_then(Value::as_str) {
            if matches!(kind, "user" | "assistant")
                && let Some(text) = object.get("text").and_then(Value::as_str)
                && !text.trim().is_empty()
            {
                texts.push(text.to_owned());
            }
            continue;
        }
        // Swift Codable encodes enum associated values as {"user":{"_0":{"text":...}}}
        // and {"assistant":{"_0":{"text":...}}}.
        for variant in ["user", "assistant"] {
            let Some(payload) = object.get(variant) else {
                continue;
            };
            let text = payload
                .get("_0")
                .and_then(|inner| inner.get("text"))
                .and_then(Value::as_str)
                .or_else(|| payload.get("text").and_then(Value::as_str));
            if let Some(text) = text
                && !text.trim().is_empty()
            {
                texts.push(text.to_owned());
            }
        }
    }
    Some(texts)
}
