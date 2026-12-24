use std::collections::HashMap;

use rmcp::model::{CallToolRequestParams, Tool};
use tauri::Emitter;
use rmcp::service::ServiceError;
use tokio::sync::Mutex;

use crate::tools::mcp_voice_console::mcp::transport::{connect_server, McpClient};
use crate::tools::mcp_voice_console::types::{
    ConfirmMode, McpServerListItem, McpServerStatus, McpToolInfo, ServerConfig,
};

const MAX_RECONNECT_ATTEMPTS: u32 = 3;

struct ConnectedServer {
    client: McpClient,
    tools: Vec<Tool>,
    status_message: Option<String>,
}

pub struct McpManager {
    inner: Mutex<McpManagerInner>,
    connect_timeout_sec: u32,
}

struct McpManagerInner {
    configs: HashMap<String, ServerConfig>,
    live: HashMap<String, ConnectedServer>,
    last_errors: HashMap<String, String>,
}

impl McpManager {
    pub fn new(connect_timeout_sec: u32) -> Self {
        Self {
            inner: Mutex::new(McpManagerInner {
                configs: HashMap::new(),
                live: HashMap::new(),
                last_errors: HashMap::new(),
            }),
            connect_timeout_sec,
        }
    }

    pub async fn reload_configs(&self, configs: Vec<ServerConfig>) {
        let mut inner = self.inner.lock().await;
        inner.configs = configs
            .into_iter()
            .map(|config| (config.id.clone(), config))
            .collect();
        let enabled: std::collections::HashSet<String> = inner
            .configs
            .values()
            .filter(|config| config.enabled)
            .map(|config| config.id.clone())
            .collect();
        let stale: Vec<String> = inner
            .live
            .keys()
            .filter(|id| !enabled.contains(*id) || !inner.configs.contains_key(*id))
            .cloned()
            .collect();
        for id in &stale {
            inner.live.remove(id);
            inner.last_errors.remove(id);
        }
    }

    /// Drop stale live entries so list UI shows error when the MCP process or HTTP endpoint is gone.
    pub async fn refresh_live_health(&self) {
        let ids: Vec<String> = {
            let inner = self.inner.lock().await;
            inner.live.keys().cloned().collect()
        };
        for id in ids {
            if self.list_tools(&id).await.is_err() {
                self.disconnect(&id).await;
                let mut inner = self.inner.lock().await;
                inner.last_errors
                    .entry(id)
                    .or_insert_with(|| "tools.mcpVoiceConsole.notConnected".to_string());
            }
        }
    }

    pub async fn list_items(&self) -> Vec<McpServerListItem> {
        let inner = self.inner.lock().await;
        let mut items: Vec<_> = inner
            .configs
            .values()
            .map(|config| {
                let live = inner.live.get(&config.id);
                let (status, message, tool_count) = if !config.enabled {
                    (McpServerStatus::Off, None, 0)
                } else if let Some(entry) = live {
                    (
                        McpServerStatus::Connected,
                        entry.status_message.clone(),
                        entry.tools.len() as u32,
                    )
                } else {
                    let message = inner
                        .last_errors
                        .get(&config.id)
                        .cloned()
                        .or_else(|| Some("tools.mcpVoiceConsole.notConnected".to_string()));
                    (McpServerStatus::Error, message, 0)
                };
                McpServerListItem {
                    config: config.clone(),
                    status,
                    status_message: message,
                    tool_count,
                }
            })
            .collect();
        items.sort_by(|left, right| left.config.name.cmp(&right.config.name));
        items
    }

    pub async fn set_enabled(
        &self,
        app: &tauri::AppHandle,
        server_id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        {
            let mut inner = self.inner.lock().await;
            let config = inner
                .configs
                .get_mut(server_id)
                .ok_or_else(|| "tools.mcpVoiceConsole.serverNotFound".to_string())?;
            config.enabled = enabled;
        }
        if enabled {
            self.connect_with_retry(server_id).await?;
        } else {
            self.disconnect(server_id).await;
        }
        emit_status(app, server_id);
        Ok(())
    }

    pub async fn connect_with_retry(&self, server_id: &str) -> Result<(), String> {
        self.disconnect(server_id).await;
        let config = {
            let inner = self.inner.lock().await;
            inner
                .configs
                .get(server_id)
                .cloned()
                .ok_or_else(|| "tools.mcpVoiceConsole.serverNotFound".to_string())?
        };
        if !config.enabled {
            return Ok(());
        }

        let mut last_error = String::from("tools.mcpVoiceConsole.connectFailed|unknown");
        for attempt in 0..MAX_RECONNECT_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(
                    500 * u64::from(attempt),
                ))
                .await;
            }
            match connect_server(&config, self.connect_timeout_sec).await {
                Ok(client) => {
                    let tools = client
                        .peer()
                        .list_all_tools()
                        .await
                        .map_err(|error| format!("tools.mcpVoiceConsole.toolsListFailed|{error}"))?;
                    let mut inner = self.inner.lock().await;
                    inner.live.insert(
                        server_id.to_string(),
                        ConnectedServer {
                            client,
                            tools,
                            status_message: None,
                        },
                    );
                    inner.last_errors.remove(server_id);
                    return Ok(());
                }
                Err(error) => {
                    last_error = error;
                }
            }
        }
        {
            let mut inner = self.inner.lock().await;
            inner
                .last_errors
                .insert(server_id.to_string(), last_error.clone());
        }
        Err(last_error)
    }

    pub async fn disconnect(&self, server_id: &str) {
        let mut inner = self.inner.lock().await;
        inner.live.remove(server_id);
    }

    pub async fn disconnect_all(&self) {
        let mut inner = self.inner.lock().await;
        inner.live.clear();
    }

    pub async fn list_tools(&self, server_id: &str) -> Result<Vec<McpToolInfo>, String> {
        let inner = self.inner.lock().await;
        let config = inner
            .configs
            .get(server_id)
            .ok_or_else(|| "tools.mcpVoiceConsole.serverNotFound".to_string())?;
        let live = inner
            .live
            .get(server_id)
            .ok_or_else(|| "tools.mcpVoiceConsole.serverNotConnected".to_string())?;
        Ok(live
            .tools
            .iter()
            .map(|tool| {
                let read_only_hint = tool
                    .annotations
                    .as_ref()
                    .and_then(|annotations| annotations.read_only_hint)
                    .unwrap_or(false);
                let enabled = !config.disabled_tools.iter().any(|name| name == &tool.name);
                McpToolInfo {
                    name: tool.name.to_string(),
                    description: tool
                        .description
                        .as_ref()
                        .map(|value| value.to_string()),
                    read_only_hint,
                    enabled,
                }
            })
            .collect())
    }

    pub async fn set_disabled_tools(
        &self,
        server_id: &str,
        disabled_tools: Vec<String>,
    ) -> Result<(), String> {
        let mut inner = self.inner.lock().await;
        let config = inner
            .configs
            .get_mut(server_id)
            .ok_or_else(|| "tools.mcpVoiceConsole.serverNotFound".to_string())?;
        config.disabled_tools = disabled_tools;
        Ok(())
    }

    pub async fn refresh_tools(&self, server_id: &str) -> Result<(), String> {
        let mut inner = self.inner.lock().await;
        let live = inner
            .live
            .get_mut(server_id)
            .ok_or_else(|| "tools.mcpVoiceConsole.serverNotConnected".to_string())?;
        let tools = live
            .client
            .peer()
            .list_all_tools()
            .await
            .map_err(|error| format!("tools.mcpVoiceConsole.toolsListFailed|{error}"))?;
        live.tools = tools;
        Ok(())
    }

    pub async fn call_tool(
        &self,
        server_id: &str,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let inner = self.inner.lock().await;
        let live = inner
            .live
            .get(server_id)
            .ok_or_else(|| "tools.mcpVoiceConsole.serverNotConnected".to_string())?;
        let map = match arguments {
            serde_json::Value::Object(map) => map,
            other => crate::tools::mcp_voice_console::agent::tool_args::normalize_tool_arguments(
                other,
                None,
            ),
        };
        let params = CallToolRequestParams::new(tool_name.to_string()).with_arguments(map);
        let result = live
            .client
            .call_tool_once(params)
            .await
            .map_err(|error: ServiceError| error.to_string())?;
        Ok(tool_result_to_json(result))
    }

    pub async fn aggregated_openai_tools(
        &self,
    ) -> Vec<(String, String, rmcp::model::Tool)> {
        let inner = self.inner.lock().await;
        let mut out = Vec::new();
        for (server_id, config) in &inner.configs {
            if !config.enabled {
                continue;
            }
            let Some(live) = inner.live.get(server_id) else {
                continue;
            };
            for tool in &live.tools {
                if config.disabled_tools.iter().any(|name| name == &tool.name) {
                    continue;
                }
                let prefixed = format!("{}__{}", config.name, tool.name);
                out.push((server_id.clone(), prefixed, tool.clone()));
            }
        }
        out
    }

    pub fn should_confirm(
        config: &ServerConfig,
        tool: &McpToolInfo,
    ) -> bool {
        match config.confirm_mode {
            ConfirmMode::Always => true,
            ConfirmMode::Never => false,
            ConfirmMode::Auto => !tool.read_only_hint,
        }
    }

    pub async fn connect_all_enabled(&self, app: &tauri::AppHandle) {
        let ids: Vec<String> = {
            let inner = self.inner.lock().await;
            inner
                .configs
                .values()
                .filter(|config| config.enabled)
                .map(|config| config.id.clone())
                .collect()
        };
        for id in ids {
            let _ = self.connect_with_retry(&id).await;
            emit_status(app, &id);
        }
    }

    pub async fn connect_missing_enabled(&self, app: &tauri::AppHandle) {
        let ids: Vec<String> = {
            let inner = self.inner.lock().await;
            inner
                .configs
                .values()
                .filter(|config| config.enabled && !inner.live.contains_key(&config.id))
                .map(|config| config.id.clone())
                .collect()
        };
        for id in ids {
            let _ = self.connect_with_retry(&id).await;
            emit_status(app, &id);
        }
    }
}

fn tool_result_to_json(
    response: rmcp::model::CallToolResponse,
) -> serde_json::Value {
    use rmcp::model::CallToolResponse;
    match response {
        CallToolResponse::Complete(result) => serde_json::json!({
            "content": result.content,
            "structuredContent": result.structured_content,
            "isError": result.is_error.unwrap_or(false),
        }),
        CallToolResponse::InputRequired(result) => serde_json::json!({
            "inputRequired": true,
            "inputRequests": result.input_requests,
            "requestState": result.request_state,
        }),
        CallToolResponse::Task(result) => serde_json::json!({
            "task": true,
            "taskId": result.task.task_id,
        }),
        _ => serde_json::json!({
            "error": "unsupported tool response"
        }),
    }
}

pub fn emit_status(app: &tauri::AppHandle, server_id: &str) {
    let _ = app.emit(
        crate::app::events::MCP_SERVER_STATUS_CHANGED,
        server_id.to_string(),
    );
}

