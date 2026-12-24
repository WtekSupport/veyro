use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, specta::Type, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ToolResultFeedTone {
    Success,
    Error,
    Info,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunEvent {
    Text {
        delta: String,
    },
    Reasoning {
        delta: String,
    },
    ToolCall {
        id: String,
        server: String,
        tool: String,
        args: serde_json::Value,
    },
    ToolResult {
        id: String,
        ok: bool,
        content: serde_json::Value,
        ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feed_tone: Option<ToolResultFeedTone>,
    },
    ConfirmRequest {
        id: String,
        server: String,
        tool: String,
        args: serde_json::Value,
    },
    Error {
        message: String,
    },
    Done,
}
