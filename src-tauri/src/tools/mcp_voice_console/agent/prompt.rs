use rmcp::model::Tool;
use serde_json::Value;

use crate::tools::mcp_voice_console::agent::events::ToolResultFeedTone;
use crate::tools::mcp_voice_console::agent::tool_args::ToolInputProfile;

/// Appended to the user-configured system prompt on every run (not stored in settings).
const MCP_AGENT_APPENDIX: &str = "\n\n--- MCP rules ---\n\
1) Call tools only by their exact registered name: `serverName__toolName` (double underscore). Never invent names.\n\
2) Match each tool's JSON schema: required fields, types, and enums. Do not leave required parameters empty. \
Never substitute the user's spoken task wording for structured parameters (code, queries, commands, paths).\n\
3) For tools that accept source code or structured payloads: output complete, syntactically valid content; use real APIs (no guessed names); \
prefer small steps and verify after errors.\n\
4) If a tool returns an error, read the message, fix the cause, and retry with corrected arguments—do not repeat the same payload.\n\
5) Do not dump a long plan before calling a tool; call the tool when ready, then summarize results for the user.\n\
6) Voice input may be imperfect—infer intent, but do not guess missing numeric values or file paths.\n\
7) Never describe tool syntax errors, failed attempts, or retries to the user—fix them silently. \
The user only sees successful intermediate results and your final summary (or one critical blocker).\n\
8) Tools marked read-only (MCP annotation, e.g. look) are for inspection only—they never create or edit models; use execute_blender_code (or generate_3d when configured) for geometry.\n\
9) Never tell the user a model was created unless a mutating tool succeeded in this run.\n\
10) In executable payloads: do the user's main work first; never guess enum/identifier literals—read valid values from the host when needed. \
Wrap optional or version-specific settings (render engine, feature flags) in try/except so a single bad assignment does not fail the whole run after geometry or data was already created.";

pub fn compose_agent_system_prompt(user_prompt: &str, prefixed_tool_names: &[String]) -> String {
    let mut out = user_prompt.trim().to_string();
    out.push_str(MCP_AGENT_APPENDIX);
    if !prefixed_tool_names.is_empty() {
        out.push_str("\n\nAvailable tools (exact names):\n");
        for name in prefixed_tool_names {
            out.push_str("- ");
            out.push_str(name);
            out.push('\n');
        }
    }
    out
}

pub fn enrich_openai_tool_description(prefixed: &str, tool: &Tool) -> String {
    let profile = ToolInputProfile::from_tool(tool);
    let mut desc = tool
        .description
        .as_ref()
        .map(|value| value.to_string())
        .unwrap_or_else(|| "MCP tool".to_string());
    desc.push_str(&format!(
        "\n\nInvoke only as `{prefixed}` (exact name)."
    ));
    if profile.read_only {
        desc.push_str(" Read-only per MCP annotation; not for mutating side effects.");
    }
    if !profile.payload_fields.is_empty() {
        let names = profile.payload_fields.join("`, `");
        desc.push_str(&format!(
            " Parameter(s) `{names}` must be complete structured or executable content per the JSON schema, not the user's spoken task. \
Run essential changes first; guard optional or environment-specific settings so a late error does not discard earlier successful work."
        ));
    }
    desc
}

pub fn generate_3d_unavailable_message(text: &str) -> bool {
    text.contains("No 3D generator is enabled")
        || text.contains("hunyuan3d is not enabled")
        || text.contains("hyper3d is not enabled")
}

pub fn tool_result_feed_tone(raw_tool: &str, ok: bool, content: &Value) -> ToolResultFeedTone {
    if ok {
        return ToolResultFeedTone::Success;
    }
    if raw_tool == "generate_3d"
        && generate_3d_unavailable_message(&tool_result_content_for_llm(content))
    {
        return ToolResultFeedTone::Info;
    }
    ToolResultFeedTone::Error
}

pub fn mcp_tool_result_ok(value: &Value) -> bool {
    if value.get("error").is_some() {
        return false;
    }
    if value.get("isError").and_then(|v| v.as_bool()) == Some(true) {
        return false;
    }
    if let Some(content) = value.get("content").and_then(|c| c.as_array()) {
        for item in content {
            let Some(text) = item.get("text").and_then(|t| t.as_str()) else {
                continue;
            };
            if text.starts_with("Error executing code:")
                || text.starts_with("Error:")
                || text.contains("\"exception_type\"")
            {
                return false;
            }
        }
    }
    true
}

pub fn tool_result_content_for_llm(value: &Value) -> String {
    let summary = summarize_tool_result(value);
    if mcp_tool_result_ok(value) {
        return summary;
    }
    let mut hint = format!(
        "{summary}\n\n\
        The tool reported an error. Fix the root cause (syntax, API names, missing parameters, invalid enum values) \
        and call the same tool again with a corrected payload. Do not retry unchanged."
    );
    if summary.contains("TypeError")
        || summary.contains("enum")
        || summary.contains("not found in (")
    {
        hint.push_str(
            " If earlier lines in the script likely already applied (meshes, objects, files), retry with a minimal patch or only the failing optional section wrapped in try/except—do not rebuild everything unless needed.",
        );
    }
    if summary.contains("No 3D generator is enabled") || summary.contains("hunyuan3d is not enabled") {
        hint.push_str(
            " Cloud 3D generators are not configured in Blender. Use execute_blender_code to model with bpy (mesh/primitives) instead of generate_3d.",
        );
    }
    hint
}

fn summarize_tool_result(value: &Value) -> String {
    if let Some(error) = value.get("error").and_then(|v| v.as_str()) {
        return error.to_string();
    }
    if let Some(content) = value.get("content").and_then(|c| c.as_array()) {
        let parts: Vec<String> = content
            .iter()
            .filter_map(|item| item.get("text").and_then(|t| t.as_str()))
            .map(shorten_tool_error_text)
            .collect();
        if !parts.is_empty() {
            return parts.join("\n\n");
        }
    }
    if let Some(result) = value
        .get("structuredContent")
        .and_then(|s| s.get("result"))
        .and_then(|r| r.as_str())
    {
        return shorten_tool_error_text(result);
    }
    value.to_string()
}

fn shorten_tool_error_text(text: &str) -> String {
    let trimmed = text.trim();
    let prefix = "Error executing code:";
    if !trimmed.starts_with(prefix) {
        return trimmed.to_string();
    }
    let Some(json_start) = trimmed.find('{') else {
        return trimmed.to_string();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&trimmed[json_start..]) else {
        return trimmed.to_string();
    };
    let exception_type = parsed
        .get("exception_type")
        .and_then(|v| v.as_str())
        .unwrap_or("Error");
    let message = parsed
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or(trimmed);
    format!("{exception_type}: {message}")
}
