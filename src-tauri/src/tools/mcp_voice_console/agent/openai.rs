use std::collections::HashMap;

use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};

/// Build `/v1/chat/completions` body for MCP tool loops (model-specific params).
pub fn build_chat_completions_body(
    model: &str,
    messages: &Value,
    tools: &Value,
    stream: bool,
) -> Value {
    let mut body = json!({
        "model": model.trim(),
        "stream": stream,
        "messages": messages,
        "tools": tools,
        "tool_choice": "auto",
    });

    let object = body.as_object_mut().expect("chat body object");

    if chat_completions_allows_custom_temperature(model) {
        object.insert("temperature".into(), json!(0.2));
    }

    if chat_completions_tools_need_reasoning_none(model) {
        object.insert("reasoning_effort".into(), json!("none"));
    }

    body
}

/// GPT-5.x often omits tool `arguments` in SSE chunks; use a single JSON response instead.
pub fn chat_completions_use_non_stream_for_tools(model: &str) -> bool {
    chat_completions_tools_need_reasoning_none(model)
}

pub fn chat_completions_tools_need_reasoning_none(model: &str) -> bool {
    normalized_model_id(model).starts_with("gpt-5")
}

/// Drop assistant `tool_calls` entries with empty `function.name` (OpenAI rejects them).
pub fn sanitize_openai_messages(messages: &mut [Value]) {
    for message in messages.iter_mut() {
        let Some(obj) = message.as_object_mut() else {
            continue;
        };
        if obj.get("role").and_then(|v| v.as_str()) != Some("assistant") {
            continue;
        }
        let Some(tool_calls) = obj.get_mut("tool_calls") else {
            continue;
        };
        let Some(arr) = tool_calls.as_array_mut() else {
            continue;
        };
        arr.retain(|call| {
            call.get("function")
                .and_then(|f| f.get("name"))
                .and_then(|n| n.as_str())
                .is_some_and(|name| !name.trim().is_empty())
        });
        if arr.is_empty() {
            obj.remove("tool_calls");
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChatToolCallAcc {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Default)]
pub struct ChatStepResult {
    pub content: String,
    pub tool_calls: Vec<ChatToolCallAcc>,
}

pub fn chat_step_tool_arguments_incomplete(calls: &[ChatToolCallAcc]) -> bool {
    calls.iter().any(|call| {
        if call.name.trim().is_empty() {
            return false;
        }
        let trimmed = call.arguments.trim();
        trimmed.is_empty() || trimmed == "{}" || serde_json::from_str::<Value>(trimmed).ok().and_then(|v| v.as_object().map(|m| m.is_empty())).unwrap_or(true)
    })
}

pub fn parse_chat_completion_json(response: &Value) -> ChatStepResult {
    let mut out = ChatStepResult::default();
    let Some(message) = response
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
    else {
        return out;
    };

    if let Some(content) = message.get("content").and_then(|c| c.as_str()) {
        out.content = content.to_string();
    }

    if let Some(calls) = message.get("tool_calls").and_then(|c| c.as_array()) {
        for (index, call) in calls.iter().enumerate() {
            out.tool_calls.push(parse_tool_call_value(call, index as u32));
        }
    }

    out
}

pub async fn parse_chat_completion_stream<S, E, B>(mut stream: S) -> Result<ChatStepResult, String>
where
    S: StreamExt<Item = Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
    E: std::fmt::Display,
{
    let mut out = ChatStepResult::default();
    let mut by_index: HashMap<u32, ChatToolCallAcc> = HashMap::new();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| error.to_string())?;
        for line in std::str::from_utf8(chunk.as_ref()).unwrap_or("").lines() {
            let line = line.trim();
            if !line.starts_with("data:") {
                continue;
            }
            let payload = line.trim_start_matches("data:").trim();
            if payload == "[DONE]" {
                break;
            }
            let Ok(parsed) = serde_json::from_str::<OpenAiStreamChunk>(payload) else {
                continue;
            };
            let Some(choice) = parsed.choices.first() else {
                continue;
            };
            if let Some(delta) = &choice.delta.content {
                out.content.push_str(delta);
            }
            if let Some(message) = &choice.message {
                if let Some(content) = message.content.as_deref() {
                    if !content.is_empty() {
                        out.content = content.to_string();
                    }
                }
                if let Some(calls) = &message.tool_calls {
                    for (index, call) in calls.iter().enumerate() {
                        merge_stream_tool_call(&mut by_index, call, index as u32);
                    }
                }
            }
            if let Some(calls) = &choice.delta.tool_calls {
                for call in calls {
                    merge_stream_tool_call(&mut by_index, call, call.index.unwrap_or(0));
                }
            }
        }
    }

    let mut entries: Vec<(u32, ChatToolCallAcc)> = by_index.into_iter().collect();
    entries.sort_by_key(|(index, _)| *index);
    out.tool_calls = entries.into_iter().map(|(_, call)| call).collect();
    Ok(out)
}

fn merge_stream_tool_call(
    by_index: &mut HashMap<u32, ChatToolCallAcc>,
    call: &OpenAiStreamToolCall,
    index: u32,
) {
    let entry = by_index.entry(index).or_insert_with(|| ChatToolCallAcc {
        id: call
            .id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        name: String::new(),
        arguments: String::new(),
    });
    if let Some(id) = &call.id {
        entry.id = id.clone();
    }
    if let Some(name) = call
        .function
        .as_ref()
        .and_then(|f| f.name.clone())
        .or_else(|| call.name.clone())
    {
        entry.name = name;
    }
    if let Some(args) = &call.arguments {
        entry.arguments.push_str(args);
    }
    if let Some(args) = call.function.as_ref().and_then(|f| f.arguments.clone()) {
        entry.arguments.push_str(&args);
    }
}

fn parse_tool_call_value(call: &Value, index: u32) -> ChatToolCallAcc {
    let id = call
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("call")
        .to_string();
    let function = call.get("function");
    let name = function
        .and_then(|f| f.get("name"))
        .and_then(|n| n.as_str())
        .or_else(|| call.get("name").and_then(|n| n.as_str()))
        .unwrap_or_default()
        .to_string();
    let arguments = function
        .and_then(|f| f.get("arguments"))
        .and_then(|a| a.as_str())
        .or_else(|| call.get("arguments").and_then(|a| a.as_str()))
        .unwrap_or("{}")
        .to_string();
    let _ = index;
    ChatToolCallAcc {
        id,
        name,
        arguments,
    }
}

fn normalized_model_id(model: &str) -> String {
    model.trim().to_lowercase()
}

fn chat_completions_allows_custom_temperature(model: &str) -> bool {
    let id = normalized_model_id(model);
    !(id.starts_with("gpt-5")
        || id.starts_with("o1")
        || id.starts_with("o3")
        || id.starts_with("o4"))
}

#[derive(Deserialize)]
struct OpenAiStreamChunk {
    choices: Vec<OpenAiStreamChoice>,
}

#[derive(Deserialize)]
struct OpenAiStreamChoice {
    delta: OpenAiStreamDelta,
    message: Option<OpenAiStreamMessage>,
}

#[derive(Deserialize)]
struct OpenAiStreamDelta {
    content: Option<String>,
    tool_calls: Option<Vec<OpenAiStreamToolCall>>,
}

#[derive(Deserialize)]
struct OpenAiStreamMessage {
    content: Option<String>,
    tool_calls: Option<Vec<OpenAiStreamToolCall>>,
}

#[derive(Deserialize)]
struct OpenAiStreamToolCall {
    index: Option<u32>,
    id: Option<String>,
    name: Option<String>,
    arguments: Option<String>,
    function: Option<OpenAiStreamFunction>,
}

#[derive(Deserialize)]
struct OpenAiStreamFunction {
    name: Option<String>,
    arguments: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpt5_sets_reasoning_none_and_omits_temperature() {
        let body = build_chat_completions_body(
            "gpt-5.6",
            &json!([{"role":"user","content":"hi"}]),
            &json!([]),
            false,
        );
        assert_eq!(body.get("reasoning_effort"), Some(&json!("none")));
        assert!(body.get("temperature").is_none());
        assert_eq!(body.get("stream"), Some(&json!(false)));
    }

    #[test]
    fn gpt41_mini_uses_low_temperature() {
        let body = build_chat_completions_body(
            "gpt-4.1-mini",
            &json!([{"role":"user","content":"hi"}]),
            &json!([]),
            true,
        );
        assert_eq!(body.get("temperature"), Some(&json!(0.2)));
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn sanitize_strips_empty_tool_names() {
        let mut messages = vec![
            json!({"role":"user","content":"hi"}),
            json!({
                "role":"assistant",
                "tool_calls":[
                    {"id":"1","type":"function","function":{"name":"","arguments":"{}"}},
                    {"id":"2","type":"function","function":{"name":"srv__tool","arguments":"{}"}}
                ]
            }),
        ];
        sanitize_openai_messages(&mut messages);
        let calls = messages[1]["tool_calls"].as_array().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["function"]["name"], "srv__tool");
    }

    #[test]
    fn parses_non_stream_tool_arguments() {
        let response = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "tool_calls": [{
                        "id": "c1",
                        "type": "function",
                        "function": {
                            "name": "blender__execute_blender_code",
                            "arguments": "{\"code\":\"import bpy\"}"
                        }
                    }]
                }
            }]
        });
        let step = parse_chat_completion_json(&response);
        assert_eq!(step.tool_calls.len(), 1);
        assert!(step.tool_calls[0].arguments.contains("import bpy"));
    }
}
