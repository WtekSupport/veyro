use crate::llm::model_store::{list_models, model_exists, resolve_model_path};
use crate::settings::{has_api_key, AppSettings, LlmModelKind};
use crate::tools::mcp_voice_console::types::{McpAgentLlmKind, McpAgentLlmOption};

pub fn list_llm_options(settings: &AppSettings) -> Result<Vec<McpAgentLlmOption>, String> {
    let mut options = Vec::new();
    if has_api_key() {
        options.push(McpAgentLlmOption {
            id: "openai".to_string(),
            label: "OpenAI".to_string(),
            kind: McpAgentLlmKind::Openai,
            model_kind: None,
            mcp_agent_capable: true,
        });
    }

    if cfg!(feature = "local-llm") {
        let models = list_models(settings).map_err(|error| error.to_string())?;
        for model in models {
            if !model.exists {
                continue;
            }
            options.push(McpAgentLlmOption {
                id: format!("local:{}", model_kind_slug(model.kind)),
                label: format!("Local · {}", model.kind.file_name()),
                kind: McpAgentLlmKind::Local,
                model_kind: Some(model.kind),
                mcp_agent_capable: model.kind.mcp_agent_capable(),
            });
        }
    }

    Ok(options)
}

pub fn resolve_local_model(
    settings: &AppSettings,
    option_id: &str,
) -> Result<LlmModelKind, String> {
    let suffix = option_id
        .strip_prefix("local:")
        .ok_or_else(|| "tools.mcpVoiceConsole.llmNotAvailable".to_string())?;
    let kind = parse_model_kind_slug(suffix)?;
    if !kind.mcp_agent_capable() {
        return Err("tools.mcpVoiceConsole.llmNotForMcp".to_string());
    }
    let path = resolve_model_path(settings).map_err(|error| error.to_string())?;
    if settings.local_llm_model != kind {
        let path = crate::llm::model_store::model_path_for(settings, kind)
            .map_err(|error| error.to_string())?;
        if !model_exists(&path) {
            return Err("tools.mcpVoiceConsole.llmNotAvailable".to_string());
        }
    } else if !model_exists(&path) {
        return Err("tools.mcpVoiceConsole.llmNotAvailable".to_string());
    }
    Ok(kind)
}

fn model_kind_slug(kind: LlmModelKind) -> String {
    kind.as_str().to_string()
}

fn parse_model_kind_slug(raw: &str) -> Result<LlmModelKind, String> {
    LlmModelKind::all()
        .into_iter()
        .find(|kind| kind.as_str() == raw)
        .ok_or_else(|| "tools.mcpVoiceConsole.llmNotAvailable".to_string())
}
