use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum McpTransportKind {
    Stdio,
    Http,
    Sse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmMode {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum McpServerStatus {
    Off,
    Connecting,
    Connected,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub id: String,
    pub name: String,
    pub transport: McpTransportKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub header_keys: Vec<String>,
    pub enabled: bool,
    pub confirm_mode: ConfirmMode,
    #[serde(default)]
    pub disabled_tools: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigInput {
    pub name: String,
    pub transport: McpTransportKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Vec<SecretPairInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub headers: Vec<SecretPairInput>,
    pub enabled: bool,
    pub confirm_mode: ConfirmMode,
    #[serde(default)]
    pub disabled_tools: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SecretPairInput {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpServerSetupGuide {
    pub guide_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpServerListItem {
    #[serde(flatten)]
    pub config: ServerConfig,
    pub status: McpServerStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_message: Option<String>,
    pub tool_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpToolInfo {
    pub name: String,
    pub description: Option<String>,
    pub read_only_hint: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum McpAgentLlmKind {
    Openai,
    Local,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpAgentLlmOption {
    pub id: String,
    pub label: String,
    pub kind: McpAgentLlmKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_kind: Option<crate::settings::LlmModelKind>,
    /// When false, show in MCP UI but do not allow runs (rewrite / grammar locals).
    #[serde(default = "default_true")]
    pub mcp_agent_capable: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpLlmAgentProfile {
    pub max_steps: u32,
    pub openai_model: String,
    pub system_prompt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpConsoleSharedSettings {
    pub auto_submit_enabled: bool,
    pub auto_submit_pause_ms: u32,
    pub focus_hotkey: String,
    pub tool_call_timeout_sec: u32,
    pub connect_timeout_sec: u32,
    /// After the user approves one MCP tool call, further calls skip the confirm modal.
    #[serde(default)]
    pub tool_consent_granted: bool,
}

impl Default for McpConsoleSharedSettings {
    fn default() -> Self {
        Self {
            auto_submit_enabled: false,
            auto_submit_pause_ms: 2500,
            focus_hotkey: "CommandOrControl+Shift+Space".to_string(),
            tool_call_timeout_sec: 60,
            connect_timeout_sec: 30,
            tool_consent_granted: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpConsoleSettingsStore {
    #[serde(flatten)]
    pub shared: McpConsoleSharedSettings,
    #[serde(default)]
    pub llm_profiles: std::collections::HashMap<String, McpLlmAgentProfile>,
    #[serde(default)]
    pub llm_profiles_saved: std::collections::HashSet<String>,
}

impl Default for McpConsoleSettingsStore {
    fn default() -> Self {
        Self {
            shared: McpConsoleSharedSettings::default(),
            llm_profiles: std::collections::HashMap::new(),
            llm_profiles_saved: std::collections::HashSet::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpConsoleSettings {
    pub system_prompt: String,
    pub max_steps: u32,
    pub openai_model: String,
    pub auto_submit_enabled: bool,
    pub auto_submit_pause_ms: u32,
    pub focus_hotkey: String,
    pub tool_call_timeout_sec: u32,
    pub connect_timeout_sec: u32,
    /// After the user approves one MCP tool call, further calls skip the confirm modal.
    #[serde(default)]
    pub tool_consent_granted: bool,
}

impl Default for McpConsoleSettings {
    fn default() -> Self {
        Self::from_profile_and_shared(
            McpLlmAgentProfile {
                max_steps: 20,
                openai_model: "gpt-4.1-mini".to_string(),
                system_prompt: DEFAULT_SYSTEM_PROMPT.to_string(),
            },
            McpConsoleSharedSettings::default(),
        )
    }
}

impl McpConsoleSettings {
    pub fn from_profile_and_shared(
        profile: McpLlmAgentProfile,
        shared: McpConsoleSharedSettings,
    ) -> Self {
        Self {
            system_prompt: profile.system_prompt,
            max_steps: profile.max_steps,
            openai_model: profile.openai_model,
            auto_submit_enabled: shared.auto_submit_enabled,
            auto_submit_pause_ms: shared.auto_submit_pause_ms,
            focus_hotkey: shared.focus_hotkey,
            tool_call_timeout_sec: shared.tool_call_timeout_sec,
            connect_timeout_sec: shared.connect_timeout_sec,
            tool_consent_granted: shared.tool_consent_granted,
        }
    }

    pub fn llm_profile(&self) -> McpLlmAgentProfile {
        McpLlmAgentProfile {
            max_steps: self.max_steps,
            openai_model: self.openai_model.clone(),
            system_prompt: self.system_prompt.clone(),
        }
    }

    pub fn shared_settings(&self) -> McpConsoleSharedSettings {
        McpConsoleSharedSettings {
            auto_submit_enabled: self.auto_submit_enabled,
            auto_submit_pause_ms: self.auto_submit_pause_ms,
            focus_hotkey: self.focus_hotkey.clone(),
            tool_call_timeout_sec: self.tool_call_timeout_sec,
            connect_timeout_sec: self.connect_timeout_sec,
            tool_consent_granted: self.tool_consent_granted,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpConsoleSettingsResponse {
    #[serde(flatten)]
    pub settings: McpConsoleSettings,
    pub using_model_defaults: bool,
    /// Recommended profile for the current LLM option (reset / first-run defaults).
    pub recommended: McpLlmAgentProfile,
}

pub const DEFAULT_SYSTEM_PROMPT: &str = "Ты агент Veyro MCP: выполняешь задачу пользователя через подключённые MCP-серверы. \
Речь может быть с ошибками распознавания — восстанавливай смысл. \
Выбирай инструменты по описанию и аннотациям MCP; не выдумывай имена tools. \
Если инструмент недоступен или вернул ошибку, смени подход (другой tool или параметры), не повторяй тот же вызов. \
Если задача опасна или неясна, задай один короткий уточняющий вопрос. \
После успешного выполнения дай краткий итог по-русски.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Done,
    Error,
    Aborted,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpChatSummary {
    pub id: String,
    pub title: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub llm_option_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct McpChatDetail {
    #[serde(flatten)]
    pub summary: McpChatSummary,
    pub feed: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub id: String,
    pub prompt: String,
    pub created_at_ms: i64,
    pub status: RunStatus,
    #[serde(default)]
    pub server_ids: Vec<String>,
    pub llm_option_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_text: Option<String>,
}
