use serde_json::Value;

use crate::tools::mcp_voice_console::types::{
    ConfirmMode, McpTransportKind, SecretPairInput, ServerConfigInput,
};

pub fn import_mcp_servers(json: &str) -> Result<Vec<ServerConfigInput>, String> {
    let value: Value = serde_json::from_str(json).map_err(|error| error.to_string())?;
    let servers = value
        .get("mcpServers")
        .or_else(|| value.get("mcp_servers"))
        .and_then(Value::as_object)
        .ok_or_else(|| "tools.mcpVoiceConsole.importInvalid".to_string())?;

    let mut out = Vec::new();
    for (name, entry) in servers {
        let obj = entry
            .as_object()
            .ok_or_else(|| "tools.mcpVoiceConsole.importInvalid".to_string())?;
        let transport = if obj.contains_key("url") {
            McpTransportKind::Http
        } else {
            McpTransportKind::Stdio
        };
        let command = obj.get("command").and_then(Value::as_str).map(str::to_string);
        let args = obj
            .get("args")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let cwd = obj.get("cwd").and_then(Value::as_str).map(str::to_string);
        let url = obj.get("url").and_then(Value::as_str).map(str::to_string);
        let env = obj
            .get("env")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .map(|(key, value)| SecretPairInput {
                        key: key.clone(),
                        value: value.as_str().map(str::to_string),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let headers = obj
            .get("headers")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .map(|(key, value)| SecretPairInput {
                        key: key.clone(),
                        value: value.as_str().map(str::to_string),
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(ServerConfigInput {
            name: name.clone(),
            transport,
            command,
            args,
            env,
            cwd,
            url,
            headers,
            enabled: true,
            confirm_mode: ConfirmMode::Auto,
            disabled_tools: Vec::new(),
        });
    }
    Ok(out)
}
