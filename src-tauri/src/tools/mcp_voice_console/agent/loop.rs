use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{oneshot, Mutex};
use tokio_util::sync::CancellationToken;

use crate::app::context::AppContext;
use crate::llm::engine::{LlmCompletionParams, LlmEngine};
use crate::llm::user_error;
use crate::settings::secrets;
use crate::settings::{AppSettings, LlmModelKind};
use crate::tools::mcp_voice_console::agent::events::RunEvent;
use crate::tools::mcp_voice_console::agent::openai::{
    build_chat_completions_body, chat_step_tool_arguments_incomplete,
    chat_completions_use_non_stream_for_tools, parse_chat_completion_json,
    parse_chat_completion_stream, sanitize_openai_messages,
};
use crate::tools::mcp_voice_console::agent::prompt::{
    compose_agent_system_prompt, enrich_openai_tool_description, mcp_tool_result_ok,
    tool_result_content_for_llm, tool_result_feed_tone,
};
use crate::tools::mcp_voice_console::agent::blender_fallback_script::builtin_modeling_script_for_prompt;
use crate::tools::mcp_voice_console::agent::text_boundary::{utf8_prefix, utf8_suffix};
use crate::tools::mcp_voice_console::agent::provider::resolve_local_model;
use crate::tools::mcp_voice_console::agent::routing::ToolRouting;
use crate::tools::mcp_voice_console::agent::tool_args::{
    normalize_tool_arguments, preflight_tool_arguments, salvage_generate_3d_prompt, ToolRegistry,
};
use crate::tools::mcp_voice_console::mcp::manager::McpManager;
use crate::tools::mcp_voice_console::store::McpStore;
use crate::tools::mcp_voice_console::types::{ConfirmMode, McpConsoleSettings};

const OPENAI_CHAT_COMPLETIONS_URL: &str = "https://api.openai.com/v1/chat/completions";

pub struct ActiveRun {
    pub chat_id: String,
    pub cancel: CancellationToken,
    pub confirm_waiters: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    /// Set when the user approves a tool in this run (before persisted consent is visible to the loop).
    pub tool_consent_session: AtomicBool,
}

pub struct RunContext {
    pub channel: tauri::ipc::Channel<RunEvent>,
}

impl RunContext {
    async fn emit(&self, event: RunEvent) {
        let _ = self.channel.send(event);
    }
}

enum AgentRunResult {
    OpenAi {
        final_text: String,
        conversation: Vec<Value>,
    },
    Local {
        final_text: String,
        transcript: String,
    },
}

pub async fn run_agent(
    ctx: Arc<AppContext>,
    manager: Arc<McpManager>,
    store: Arc<McpStore>,
    settings: McpConsoleSettings,
    app_settings: AppSettings,
    llm_option_id: String,
    chat_id: String,
    prompt: String,
    channel: tauri::ipc::Channel<RunEvent>,
    active: Arc<ActiveRun>,
) -> Result<(), String> {
    let run_ctx = RunContext { channel };

    let (prior_openai, prior_local) = store
        .load_chat_agent_context(&chat_id)?
        .unwrap_or((Vec::new(), String::new()));

    let tools = manager.aggregated_openai_tools().await;
    let tool_routing = ToolRouting::from_aggregated(&tools);
    if tool_routing.is_empty() {
        run_ctx
            .emit(RunEvent::Error {
                message: "tools.mcpVoiceConsole.noToolsConnected".to_string(),
            })
            .await;
        run_ctx.emit(RunEvent::Done).await;
        return Ok(());
    }
    let tool_catalog = build_tool_catalog(&tools);
    let tool_registry = ToolRegistry::from_aggregated(&tools);

    let result = if llm_option_id == "openai" {
        run_openai_agent(
            &ctx,
            &manager,
            &run_ctx,
            &settings,
            &prompt,
            &prior_openai,
            &tools,
            &tool_routing,
            &tool_registry,
            &active,
        )
        .await
        .map(|(final_text, conversation)| AgentRunResult::OpenAi {
            final_text,
            conversation,
        })
    } else {
        let model_kind = resolve_local_model(&app_settings, &llm_option_id)?;
        run_local_agent(
            &ctx,
            &manager,
            &run_ctx,
            &settings,
            &app_settings,
            model_kind,
            &prompt,
            &prior_local,
            &tool_catalog,
            &tool_routing,
            &tool_registry,
            &active,
        )
        .await
        .map(|(final_text, transcript)| AgentRunResult::Local {
            final_text,
            transcript,
        })
    };

    match result {
        Ok(AgentRunResult::OpenAi {
            final_text,
            conversation,
        }) => {
            let _ = final_text;
            store.save_chat_agent_context(
                &chat_id,
                &conversation,
                &prior_local,
                Some(&prompt),
            )?;
            store.update_chat_llm(&chat_id, &llm_option_id)?;
            run_ctx.emit(RunEvent::Done).await;
        }
        Ok(AgentRunResult::Local {
            final_text,
            transcript,
        }) => {
            let _ = final_text;
            store.save_chat_agent_context(
                &chat_id,
                &prior_openai,
                &transcript,
                Some(&prompt),
            )?;
            store.update_chat_llm(&chat_id, &llm_option_id)?;
            run_ctx.emit(RunEvent::Done).await;
        }
        Err(_message) if active.cancel.is_cancelled() => {
            run_ctx
                .emit(RunEvent::Error {
                    message: "tools.mcpVoiceConsole.runAborted".to_string(),
                })
                .await;
            run_ctx.emit(RunEvent::Done).await;
        }
        Err(message) => {
            if is_user_visible_run_error(&message) {
                run_ctx.emit(RunEvent::Error { message }).await;
            }
            run_ctx.emit(RunEvent::Done).await;
        }
    }

    Ok(())
}

struct ToolCatalogEntry {
    prefixed_name: String,
    read_only_hint: bool,
}

fn build_tool_catalog(
    tools: &[(String, String, rmcp::model::Tool)],
) -> Vec<ToolCatalogEntry> {
    tools
        .iter()
        .map(|(_server_id, prefixed, tool)| ToolCatalogEntry {
            prefixed_name: prefixed.clone(),
            read_only_hint: tool
                .annotations
                .as_ref()
                .and_then(|annotations| annotations.read_only_hint)
                .unwrap_or(false),
        })
        .collect()
}

async fn fetch_openai_chat_step(
    ctx: &AppContext,
    api_key: &str,
    model: &str,
    messages: &[Value],
    openai_tools: &Value,
    active: &ActiveRun,
) -> Result<crate::tools::mcp_voice_console::agent::openai::ChatStepResult, String> {
    let messages_value = Value::Array(messages.to_vec());
    let tools_value = openai_tools;

    let try_stream = !chat_completions_use_non_stream_for_tools(model);
    if try_stream {
        let body = build_chat_completions_body(model, &messages_value, &tools_value, true);
        match request_openai_chat_step(ctx, api_key, &body, true, active).await {
            Ok(step)
                if step.tool_calls.is_empty()
                    || !chat_step_tool_arguments_incomplete(&step.tool_calls) =>
            {
                return Ok(step);
            }
            Ok(_) => {}
            Err(error) if error.starts_with("tools.mcpVoiceConsole.llmError") => {
                return Err(error);
            }
            Err(_) => {}
        }
    }

    let body = build_chat_completions_body(model, &messages_value, &tools_value, false);
    request_openai_chat_step(ctx, api_key, &body, false, active).await
}

async fn request_openai_chat_step(
    ctx: &AppContext,
    api_key: &str,
    body: &Value,
    stream: bool,
    active: &ActiveRun,
) -> Result<crate::tools::mcp_voice_console::agent::openai::ChatStepResult, String> {
    if active.cancel.is_cancelled() {
        return Err("cancelled".to_string());
    }

    let response = ctx
        .http
        .post(OPENAI_CHAT_COMPLETIONS_URL)
        .bearer_auth(api_key)
        .json(body)
        .send()
        .await
        .map_err(|error| error.to_string())?;

    if !response.status().is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(format!("tools.mcpVoiceConsole.llmError|{text}"));
    }

    if stream {
        parse_chat_completion_stream(response.bytes_stream()).await
    } else {
        let text = response.text().await.map_err(|error| error.to_string())?;
        let parsed: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
        Ok(parse_chat_completion_json(&parsed))
    }
}

async fn run_openai_agent(
    ctx: &AppContext,
    manager: &McpManager,
    run_ctx: &RunContext,
    settings: &McpConsoleSettings,
    prompt: &str,
    prior_messages: &[Value],
    tools: &[(String, String, rmcp::model::Tool)],
    tool_routing: &ToolRouting,
    tool_registry: &ToolRegistry,
    active: &ActiveRun,
) -> Result<(String, Vec<Value>), String> {
    let api_key = secrets::load_api_key().map_err(|error| error.to_string())?;
    let prefixed_names: Vec<String> = tools.iter().map(|(_, prefixed, _)| prefixed.clone()).collect();
    let system_prompt = compose_agent_system_prompt(&settings.system_prompt, &prefixed_names);

    let openai_tools: Vec<OpenAiTool> = tools
        .iter()
        .map(|(_, prefixed, tool)| OpenAiTool {
            r#type: "function",
            function: OpenAiFunction {
                name: prefixed.clone(),
                description: Some(enrich_openai_tool_description(prefixed, tool)),
                parameters: json!(tool.input_schema.as_ref()),
            },
        })
        .collect();
    let openai_tools_json = json!(openai_tools);

    let mut messages = vec![json!({ "role": "system", "content": system_prompt })];
    messages.extend(prior_messages.iter().cloned());
    messages.push(json!({ "role": "user", "content": prompt }));

    let mut final_text = String::new();
    for _step in 0..settings.max_steps.max(1) {
        if active.cancel.is_cancelled() {
            return Err("cancelled".to_string());
        }

        sanitize_openai_messages(&mut messages);

        let step = fetch_openai_chat_step(
            ctx,
            &api_key,
            &settings.openai_model,
            &messages,
            &openai_tools_json,
            active,
        )
        .await?;

        let assistant_content = step.content.clone();
        let calls = step.tool_calls;

        if calls.is_empty() {
            final_text = assistant_content.clone();
            if !assistant_content.is_empty() {
                run_ctx
                    .emit(RunEvent::Text {
                        delta: assistant_content,
                    })
                    .await;
            }
            break;
        }

        let mut openai_tool_calls = Vec::new();
        let mut executable_calls = Vec::new();
        for call in calls {
            if call.name.trim().is_empty() {
                continue;
            }
            let openai_name =
                openai_tool_name_for_history(&call.name, tool_routing, manager).await;
            openai_tool_calls.push(json!({
                "id": call.id,
                "type": "function",
                "function": { "name": openai_name, "arguments": call.arguments }
            }));
            executable_calls.push(call);
        }

        if openai_tool_calls.is_empty() {
            messages.push(json!({
                "role": "assistant",
                "content": assistant_content,
            }));
            messages.push(json!({
                "role": "user",
                "content": "Each tool call must use a non-empty function name from the MCP tool catalog."
            }));
            continue;
        }

        messages.push(json!({
            "role": "assistant",
            "content": assistant_content,
            "tool_calls": openai_tool_calls
        }));

        for call in executable_calls {
            let Some((server_id, tool_name)) =
                resolve_tool_call_for_agent(&call.name, tool_routing, manager).await
            else {
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": unknown_tool_message(&call.name, tool_routing),
                }));
                continue;
            };
            let args_value: serde_json::Value =
                parse_tool_call_arguments_json(&call.arguments);
            let profile = tool_registry.profile(&server_id, &tool_name);
            let args_map = normalize_tool_arguments(args_value.clone(), profile);
            let args_for_ui = Value::Object(args_map.clone());
            if needs_confirmation(settings, active, manager, &server_id, &tool_name).await? {
                let confirm_id = uuid::Uuid::new_v4().to_string();
                run_ctx
                    .emit(RunEvent::ConfirmRequest {
                        id: confirm_id.clone(),
                        server: server_id.clone(),
                        tool: tool_name.clone(),
                        args: args_for_ui.clone(),
                    })
                    .await;
                if !wait_for_confirm(active, &confirm_id).await? {
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": "User denied tool execution."
                    }));
                    continue;
                }
            }

            run_ctx
                .emit(RunEvent::ToolCall {
                    id: call.id.clone(),
                    server: server_id.clone(),
                    tool: tool_name.clone(),
                    args: args_for_ui.clone(),
                })
                .await;

            let started = Instant::now();
            let tool_result = if let Some(profile) = profile {
                if let Some(err) = preflight_tool_arguments(profile, &args_map) {
                    err
                } else {
                    manager
                        .call_tool(&server_id, &tool_name, args_for_ui.clone())
                        .await
                        .unwrap_or_else(|error| json!({ "error": error }))
                }
            } else {
                manager
                    .call_tool(&server_id, &tool_name, args_for_ui.clone())
                    .await
                    .unwrap_or_else(|error| json!({ "error": error }))
            };
            let ok = mcp_tool_result_ok(&tool_result);
            run_ctx
                .emit(RunEvent::ToolResult {
                    id: call.id.clone(),
                    ok,
                    content: tool_result.clone(),
                    ms: started.elapsed().as_millis() as u64,
                    feed_tone: Some(tool_result_feed_tone(&tool_name, ok, &tool_result)),
                })
                .await;
            messages.push(json!({
                "role": "tool",
                "tool_call_id": call.id,
                "content": tool_result_content_for_llm(&tool_result)
            }));
        }
    }

    let conversation = messages.into_iter().skip(1).collect();
    Ok((final_text, conversation))
}

async fn run_local_agent(
    ctx: &AppContext,
    manager: &McpManager,
    run_ctx: &RunContext,
    settings: &McpConsoleSettings,
    app_settings: &AppSettings,
    model_kind: LlmModelKind,
    prompt: &str,
    prior_transcript: &str,
    tools: &[ToolCatalogEntry],
    tool_routing: &ToolRouting,
    tool_registry: &ToolRegistry,
    active: &ActiveRun,
) -> Result<(String, String), String> {
    let mut settings_for_model = app_settings.clone();
    settings_for_model.local_llm_model = model_kind;
    LlmEngine::ensure_loaded_for_mcp_agent(&settings_for_model, &ctx.llm_engine)?;

    let tool_lines: String = tools
        .iter()
        .map(|tool| {
            let tag = if tool.read_only_hint { "R" } else { "W" };
            format!("{} ({})", tool.prefixed_name, tag)
        })
        .collect::<Vec<_>>()
        .join("\n");

    let system = format!(
        "{}\n\n\
        JSON step only: {{\"tool\":\"server__tool\",\"arguments\":{{...}}}} or {{\"answer\":\"...\"}} (Russian).\n\
        R=read-only (look), W=write (execute_blender_code, generate_3d). Build geometry with W tools.\n\
        If generate_3d fails (no 3D API), use execute_blender_code only — never call generate_3d again.\n\
        Tools:\n{tool_lines}",
        settings.system_prompt.trim(),
        tool_lines = tool_lines,
    );

    let mut transcript = trim_local_transcript(&prior_transcript);
    if !transcript.is_empty() {
        transcript.push('\n');
    }
    transcript.push_str(&format!("User task:\n{prompt}\n\nAssistant JSON:"));
    let mut final_text = String::new();
    let mut saw_mutating_success = false;
    let mut skip_generate_3d = false;

    'agent_steps: for _step in 0..settings.max_steps.max(1) {
        if active.cancel.is_cancelled() {
            return Err("cancelled".to_string());
        }

        let transcript_for_llm = trim_local_transcript(&transcript);
        let raw = complete_local_agent_step(
            &ctx.llm_engine,
            app_settings,
            &system,
            &transcript_for_llm,
        )
        .await?;

        let parsed = extract_json_object(&raw).unwrap_or(json!({ "answer": raw.trim() }));

        let tool_name = parsed
            .get("tool")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .trim()
            .to_string();

        if tool_name.is_empty() {
            if let Some(answer) = parsed.get("answer").and_then(|value| value.as_str()) {
                let answer = answer.trim();
                if local_answer_acceptable(answer, saw_mutating_success) {
                    final_text = answer.to_string();
                    run_ctx
                        .emit(RunEvent::Text {
                            delta: answer.to_string(),
                        })
                        .await;
                    break;
                }
                transcript.push_str(
                    "\n{\"error\":\"Premature answer. Read-only tools (look, get_addon_status) do not create models. \
                    Call execute_blender_code with bpy geometry first; only then answer in Russian.\"}\nAssistant JSON:",
                );
                continue;
            }
        }

        if tool_name.is_empty() {
            transcript.push_str(&format!("\n{raw}\nAssistant JSON:"));
            continue;
        }

        let Some((server_id, raw_tool)) =
            resolve_tool_call_for_agent(&tool_name, tool_routing, manager).await
        else {
            transcript.push_str(&format!(
                "\n{}\nAssistant JSON:",
                unknown_tool_message(&tool_name, tool_routing)
            ));
            continue;
        };
        if skip_generate_3d && raw_tool == "generate_3d" {
            transcript.push_str(
                "\n{\"error\":\"generate_3d is disabled. Use execute_blender_code with bpy.\"}\nAssistant JSON:",
            );
            if !saw_mutating_success {
                if let Some(answer) = attempt_local_blender_code_fallback(
                    ctx,
                    app_settings,
                    manager,
                    run_ctx,
                    settings,
                    active,
                    prompt,
                    tools,
                    tool_routing,
                    tool_registry,
                )
                .await?
                {
                    final_text = answer.clone();
                    run_ctx
                        .emit(RunEvent::Text {
                            delta: answer,
                        })
                        .await;
                    break 'agent_steps;
                }
            }
            continue;
        }

        let profile = tool_registry.profile(&server_id, &raw_tool);
        let mut args_map =
            normalize_tool_arguments(parsed.get("arguments").cloned().unwrap_or(json!({})), profile);
        if raw_tool == "generate_3d" {
            salvage_generate_3d_prompt(&mut args_map, prompt);
        }
        let args_for_ui = Value::Object(args_map.clone());
        if needs_confirmation(settings, active, manager, &server_id, &raw_tool).await? {
            let confirm_id = uuid::Uuid::new_v4().to_string();
            run_ctx
                .emit(RunEvent::ConfirmRequest {
                    id: confirm_id.clone(),
                    server: server_id.clone(),
                    tool: raw_tool.clone(),
                    args: args_for_ui.clone(),
                })
                .await;
            if !wait_for_confirm(active, &confirm_id).await? {
                transcript.push_str("\n{\"error\":\"User denied tool execution.\"}");
                continue;
            }
        }

        let call_id = uuid::Uuid::new_v4().to_string();
        run_ctx
            .emit(RunEvent::ToolCall {
                id: call_id.clone(),
                server: server_id.clone(),
                tool: raw_tool.clone(),
                args: args_for_ui.clone(),
            })
            .await;
        let started = Instant::now();
        let tool_result = if skip_generate_3d && raw_tool == "generate_3d" {
            json!({
                "content": [{
                    "type": "text",
                    "text": "generate_3d is disabled for this run. Use execute_blender_code with complete bpy instead."
                }],
                "isError": true
            })
        } else if let Some(profile) = profile {
            if let Some(err) = preflight_tool_arguments(profile, &args_map) {
                err
            } else {
                manager
                    .call_tool(&server_id, &raw_tool, args_for_ui.clone())
                    .await
                    .unwrap_or_else(|error| json!({ "error": error }))
            }
        } else {
            manager
                .call_tool(&server_id, &raw_tool, args_for_ui.clone())
                .await
                .unwrap_or_else(|error| json!({ "error": error }))
        };
        let ok = mcp_tool_result_ok(&tool_result);
        if raw_tool == "generate_3d" && !ok {
            skip_generate_3d = true;
        }
        if ok && is_mutating_mcp_tool(&raw_tool) {
            saw_mutating_success = true;
        }
        run_ctx
            .emit(RunEvent::ToolResult {
                id: call_id,
                ok,
                content: tool_result.clone(),
                ms: started.elapsed().as_millis() as u64,
                feed_tone: Some(tool_result_feed_tone(&raw_tool, ok, &tool_result)),
            })
            .await;
        let mut result_for_transcript = truncate_transcript_chunk(
            &tool_result_content_for_llm(&tool_result),
            LOCAL_AGENT_TOOL_RESULT_MAX_CHARS,
        );
        if ok && profile.is_some_and(|p| p.read_only) {
            result_for_transcript.push_str(
                "\n\n(Read-only: scene was not modified. To build geometry use execute_blender_code.)",
            );
        }
        if skip_generate_3d && !ok && raw_tool == "generate_3d" {
            result_for_transcript.push_str(
                "\n\n(NEXT STEP REQUIRED: {\"tool\":\"...execute_blender_code\",\"arguments\":{\"code\":\"import bpy\\n...\"}})",
            );
        }
        let raw_for_transcript = truncate_transcript_chunk(&raw, LOCAL_AGENT_STEP_RAW_MAX_CHARS);
        transcript.push_str(&format!(
            "\n{raw_for_transcript}\nTool result:\n{result_for_transcript}\nAssistant JSON:",
        ));

        if skip_generate_3d && !saw_mutating_success {
            if let Some(answer) = attempt_local_blender_code_fallback(
                ctx,
                app_settings,
                manager,
                run_ctx,
                settings,
                active,
                prompt,
                tools,
                tool_routing,
                tool_registry,
            )
            .await?
            {
                final_text = answer.clone();
                run_ctx
                    .emit(RunEvent::Text {
                        delta: answer,
                    })
                    .await;
                break 'agent_steps;
            }
        }
    }

    if final_text.trim().is_empty() && !saw_mutating_success {
        if let Some(answer) = attempt_local_blender_code_fallback(
            ctx,
            app_settings,
            manager,
            run_ctx,
            settings,
            active,
            prompt,
            tools,
            tool_routing,
            tool_registry,
        )
        .await?
        {
            final_text = answer.clone();
            run_ctx
                .emit(RunEvent::Text {
                    delta: answer,
                })
                .await;
        }
    }

    if final_text.trim().is_empty() {
        let detail = if skip_generate_3d {
            "generate_3d is unavailable and automatic bpy fallback did not complete \
             (Blender MCP disconnected, script error, or no matching built-in task). \
             Check Blender is open with MCP running, rebuild the app, or use OpenAI."
        } else {
            "Local model stopped without a final answer. Try OpenAI or a larger local model."
        };
        return Err(format!("tools.mcpVoiceConsole.llmError|{detail}"));
    }

    Ok((final_text, transcript))
}

const LOCAL_AGENT_TRANSCRIPT_MAX_CHARS: usize = 3_500;
const LOCAL_AGENT_TOOL_RESULT_MAX_CHARS: usize = 500;
const LOCAL_AGENT_STEP_RAW_MAX_CHARS: usize = 280;

const BLENDER_EXECUTE_TOOL_NAMES: &[&str] = &["execute_blender_code", "execute_code"];

fn is_blender_execute_tool(raw_tool: &str) -> bool {
    BLENDER_EXECUTE_TOOL_NAMES
        .iter()
        .any(|name| raw_tool.eq_ignore_ascii_case(name))
}

fn find_prefixed_tool_name(tools: &[ToolCatalogEntry], raw_tool: &str) -> Option<String> {
    let mut candidates = vec![raw_tool];
    if is_blender_execute_tool(raw_tool) {
        candidates.extend(BLENDER_EXECUTE_TOOL_NAMES);
    }
    for candidate in candidates {
        if let Some(tool) = tools.iter().find(|tool| {
            tool.prefixed_name.ends_with(&format!("__{candidate}"))
                || tool.prefixed_name == candidate
        }) {
            return Some(tool.prefixed_name.clone());
        }
    }
    None
}

async fn resolve_blender_execute_tool(
    tool_routing: &ToolRouting,
    manager: &McpManager,
) -> Option<(String, String)> {
    for name in BLENDER_EXECUTE_TOOL_NAMES {
        if let Some(hit) = resolve_tool_call_for_agent(name, tool_routing, manager).await {
            if is_blender_execute_tool(&hit.1) {
                return Some(hit);
            }
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExecuteBlenderPolicy {
    /// User or LLM supplied script — respect MCP confirm settings.
    Normal,
    /// App built-in recovery script after generate_3d — run without a second confirm dialog.
    TrustedBuiltin,
}

async fn attempt_local_blender_code_fallback(
    ctx: &AppContext,
    app_settings: &AppSettings,
    manager: &McpManager,
    run_ctx: &RunContext,
    settings: &McpConsoleSettings,
    active: &ActiveRun,
    prompt: &str,
    tools: &[ToolCatalogEntry],
    tool_routing: &ToolRouting,
    tool_registry: &ToolRegistry,
) -> Result<Option<String>, String> {
    if let Some(code) = builtin_modeling_script_for_prompt(prompt) {
        if let Some(answer) = run_execute_blender_code(
            manager,
            run_ctx,
            settings,
            active,
            tool_routing,
            tool_registry,
            code,
            ExecuteBlenderPolicy::TrustedBuiltin,
        )
        .await?
        {
            return Ok(Some(answer));
        }
    }

    let Some(prefixed) = find_prefixed_tool_name(tools, "execute_blender_code") else {
        return Ok(None);
    };
    let mini_system = format!(
        "Single JSON only. Must call tool \"{prefixed}\" with arguments.code = complete Python bpy script \
         that creates the requested object in Blender (meshes, not empty comments). No markdown."
    );
    let raw = match complete_local_agent_step(
        &ctx.llm_engine,
        app_settings,
        &mini_system,
        &format!("User task:\n{prompt}\n\nAssistant JSON:"),
    )
    .await
    {
        Ok(text) => text,
        Err(message) => {
            tracing::warn!("blender code LLM fallback failed: {message}");
            return Ok(None);
        }
    };
    let parsed = extract_json_object(&raw).unwrap_or(Value::Null);
    let tool_name = parsed
        .get("tool")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim();
    if tool_name.is_empty() {
        return Ok(None);
    }
    let Some((server_id, raw_tool)) =
        resolve_tool_call_for_agent(tool_name, tool_routing, manager).await
    else {
        return Ok(None);
    };
    if !is_blender_execute_tool(&raw_tool) {
        return Ok(None);
    }
    let profile = tool_registry.profile(&server_id, &raw_tool);
    let args_map =
        normalize_tool_arguments(parsed.get("arguments").cloned().unwrap_or(json!({})), profile);
    let Some(code) = args_map
        .get("code")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    run_execute_blender_code(
        manager,
        run_ctx,
        settings,
        active,
        tool_routing,
        tool_registry,
        code,
        ExecuteBlenderPolicy::Normal,
    )
    .await
}

async fn run_execute_blender_code(
    manager: &McpManager,
    run_ctx: &RunContext,
    settings: &McpConsoleSettings,
    active: &ActiveRun,
    tool_routing: &ToolRouting,
    tool_registry: &ToolRegistry,
    code: &str,
    policy: ExecuteBlenderPolicy,
) -> Result<Option<String>, String> {
    let Some((server_id, raw_tool)) =
        resolve_blender_execute_tool(tool_routing, manager).await
    else {
        tracing::warn!("blender execute fallback: no execute_blender_code / execute_code tool");
        return Ok(None);
    };
    let profile = tool_registry.profile(&server_id, &raw_tool);
    let mut args_map = serde_json::Map::new();
    args_map.insert("code".to_string(), Value::String(code.to_string()));
    let args_for_ui = Value::Object(args_map.clone());
    let needs_confirm = policy == ExecuteBlenderPolicy::Normal
        && needs_confirmation(settings, active, manager, &server_id, &raw_tool).await?;
    if needs_confirm {
        let confirm_id = uuid::Uuid::new_v4().to_string();
        run_ctx
            .emit(RunEvent::ConfirmRequest {
                id: confirm_id.clone(),
                server: server_id.clone(),
                tool: raw_tool.clone(),
                args: args_for_ui.clone(),
            })
            .await;
        if !wait_for_confirm(active, &confirm_id).await? {
            return Ok(None);
        }
    }
    let call_id = uuid::Uuid::new_v4().to_string();
    run_ctx
        .emit(RunEvent::ToolCall {
            id: call_id.clone(),
            server: server_id.clone(),
            tool: raw_tool.clone(),
            args: args_for_ui.clone(),
        })
        .await;
    let started = Instant::now();
    let tool_result = if let Some(profile) = profile {
        if let Some(err) = preflight_tool_arguments(profile, &args_map) {
            err
        } else {
            manager
                .call_tool(&server_id, &raw_tool, args_for_ui)
                .await
                .unwrap_or_else(|error| json!({ "error": error }))
        }
    } else {
        manager
            .call_tool(&server_id, &raw_tool, args_for_ui)
            .await
            .unwrap_or_else(|error| json!({ "error": error }))
    };
    let ok = mcp_tool_result_ok(&tool_result);
    run_ctx
        .emit(RunEvent::ToolResult {
            id: call_id,
            ok,
            content: tool_result.clone(),
            ms: started.elapsed().as_millis() as u64,
            feed_tone: Some(tool_result_feed_tone(&raw_tool, ok, &tool_result)),
        })
        .await;
    if !ok {
        tracing::warn!(
            "blender execute fallback failed: {}",
            tool_result_content_for_llm(&tool_result)
        );
        return Ok(None);
    }
    Ok(Some(
        "Модель создана скриптом Blender (execute_blender_code). Проверьте сцену во viewport.".to_string(),
    ))
}

async fn complete_local_agent_step(
    llm_engine: &Arc<std::sync::RwLock<LlmEngine>>,
    app_settings: &AppSettings,
    system: &str,
    transcript: &str,
) -> Result<String, String> {
    let params = LlmCompletionParams::for_mcp_agent_step(app_settings.local_llm_model);
    match LlmEngine::complete_unlocked(llm_engine, system, transcript, params).await {
        Ok(text) => Ok(text),
        Err(message) if message.contains("context window") => {
            let shorter = trim_local_transcript(transcript);
            let shorter = if shorter.len() >= transcript.len() {
                truncate_transcript_chunk(transcript, LOCAL_AGENT_TRANSCRIPT_MAX_CHARS / 2)
            } else {
                shorter
            };
            LlmEngine::complete_unlocked(
                llm_engine,
                system,
                &shorter,
                LlmCompletionParams::for_mcp_agent_step(app_settings.local_llm_model),
            )
            .await
            .map_err(|error| user_error::mcp_llm_user_message(&error, app_settings))
        }
        Err(message) => Err(user_error::mcp_llm_user_message(&message, app_settings)),
    }
}

fn trim_local_transcript(transcript: &str) -> String {
    if transcript.len() <= LOCAL_AGENT_TRANSCRIPT_MAX_CHARS {
        return transcript.to_string();
    }
    const MARKER: &str = "\n...[earlier agent steps truncated]...\n";
    let keep = LOCAL_AGENT_TRANSCRIPT_MAX_CHARS.saturating_sub(MARKER.len());
    format!("{MARKER}{}", utf8_suffix(transcript, keep))
}

fn truncate_transcript_chunk(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    format!("{}...[truncated]", utf8_prefix(text, max))
}

fn is_user_visible_run_error(message: &str) -> bool {
    const VISIBLE: &[&str] = &[
        "tools.mcpVoiceConsole.runAborted",
        "tools.mcpVoiceConsole.noToolsConnected",
        "tools.mcpVoiceConsole.llmError",
        "tools.mcpVoiceConsole.llmNotAvailable",
        "tools.mcpVoiceConsole.llmNotForMcp",
        "tools.mcpVoiceConsole.llmModelNotDownloaded",
        "tools.mcpVoiceConsole.llmInsufficientVramGpu",
        "tools.mcpVoiceConsole.llmInsufficientVramGpuMoe",
        "tools.mcpVoiceConsole.llmInsufficientRam",
        "tools.mcpVoiceConsole.llmContextTooLarge",
        "tools.mcpVoiceConsole.llmLoadFailed",
        "tools.mcpVoiceConsole.runBusy",
        "tools.mcpVoiceConsole.confirmFailed",
        "tools.mcpVoiceConsole.runFailed",
    ];
    VISIBLE.iter().any(|key| message.starts_with(key))
        || user_error::is_mcp_user_llm_message(message)
}

async fn resolve_tool_call_for_agent(
    llm_name: &str,
    tool_routing: &ToolRouting,
    manager: &McpManager,
) -> Option<(String, String)> {
    tool_routing.resolve(llm_name, manager).await.ok()
}

fn unknown_tool_message(llm_name: &str, tool_routing: &ToolRouting) -> String {
    let names = tool_routing.prefixed_tool_names();
    if names.is_empty() {
        return format!("Unknown tool `{llm_name}`. No MCP tools are registered.");
    }
    format!(
        "Unknown tool `{llm_name}`. Use exact tool name from: {}",
        names.join(", ")
    )
}

async fn openai_tool_name_for_history(
    llm_name: &str,
    tool_routing: &ToolRouting,
    manager: &McpManager,
) -> String {
    if let Some((server_id, raw)) =
        resolve_tool_call_for_agent(llm_name, tool_routing, manager).await
    {
        return tool_routing
            .prefixed_for_server_tool(&server_id, &raw)
            .unwrap_or_else(|| llm_name.trim().to_string());
    }
    llm_name.trim().to_string()
}

async fn needs_confirmation(
    settings: &McpConsoleSettings,
    active: &ActiveRun,
    manager: &McpManager,
    server_id: &str,
    tool_name: &str,
) -> Result<bool, String> {
    if settings.tool_consent_granted
        || active
            .tool_consent_session
            .load(Ordering::Relaxed)
    {
        return Ok(false);
    }
    let items = manager.list_items().await;
    let config = items
        .into_iter()
        .find(|item| item.config.id == server_id)
        .map(|item| item.config)
        .ok_or_else(|| "tools.mcpVoiceConsole.serverNotFound".to_string())?;
    if matches!(config.confirm_mode, ConfirmMode::Never) {
        return Ok(false);
    }
    if matches!(config.confirm_mode, ConfirmMode::Always) {
        return Ok(true);
    }
    let Ok(tools) = manager.list_tools(server_id).await else {
        return Ok(true);
    };
    let Some(tool) = tools
        .into_iter()
        .find(|tool| tool.name == tool_name || tool.name.eq_ignore_ascii_case(tool_name))
    else {
        return Ok(true);
    };
    Ok(!tool.read_only_hint)
}

async fn wait_for_confirm(active: &ActiveRun, confirm_id: &str) -> Result<bool, String> {
    let (tx, rx) = oneshot::channel();
    active
        .confirm_waiters
        .lock()
        .await
        .insert(confirm_id.to_string(), tx);
    rx.await.map_err(|_| "tools.mcpVoiceConsole.confirmFailed".to_string())
}

fn parse_tool_call_arguments_json(raw: &str) -> serde_json::Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return json!({});
    }
    if let Ok(value) = serde_json::from_str(trimmed) {
        return value;
    }
    extract_json_object(trimmed).unwrap_or(json!({}))
}

fn extract_json_object(raw: &str) -> Option<serde_json::Value> {
    let trimmed = raw.trim();
    for (byte_idx, _) in trimmed.match_indices('{') {
        let slice = &trimmed[byte_idx..];
        if let Some(value) = parse_balanced_json_object(slice) {
            return Some(value);
        }
    }
    None
}

fn is_mutating_mcp_tool(tool_name: &str) -> bool {
    is_blender_execute_tool(tool_name)
        || matches!(tool_name, "generate_3d" | "import_asset")
}

fn local_answer_acceptable(answer: &str, saw_mutating_success: bool) -> bool {
    if answer.is_empty()
        || answer.starts_with('{')
        || answer.contains("Assistant JSON:")
        || answer.contains("\"tool\"")
    {
        return false;
    }
    if answer.chars().any(|ch| is_cjk_char(ch)) {
        return false;
    }
    if answer_looks_like_success_claim(answer) && !saw_mutating_success {
        return false;
    }
    true
}

fn is_cjk_char(ch: char) -> bool {
    matches!(ch as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3000..=0x303F)
}

fn answer_looks_like_success_claim(answer: &str) -> bool {
    let lower = answer.to_lowercase();
    [
        "создан", "создана", "создано", "готов", "готова", "готово", "успешно", "состоит из",
        "created", "successfully", "done", "completed", "finished", "consists of",
    ]
    .iter()
    .any(|token| lower.contains(token))
}

fn parse_balanced_json_object(input: &str) -> Option<serde_json::Value> {
    let bytes = input.as_bytes();
    if *bytes.first()? != b'{' {
        return None;
    }
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escape = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if in_string {
            if escape {
                escape = false;
                continue;
            }
            if byte == b'\\' {
                escape = true;
                continue;
            }
            if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&input[..=index]).ok();
                }
            }
            _ => {}
        }
    }
    None
}

#[derive(Serialize)]
struct OpenAiTool<'a> {
    r#type: &'a str,
    function: OpenAiFunction,
}

#[derive(Serialize)]
struct OpenAiFunction {
    name: String,
    description: Option<String>,
    parameters: serde_json::Value,
}

