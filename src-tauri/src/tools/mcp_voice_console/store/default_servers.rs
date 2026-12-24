use crate::tools::mcp_voice_console::types::{ConfirmMode, McpTransportKind, ServerConfig};

pub const DEFAULT_BLENDER_SERVER_ID: &str = "default-blender-mcp";

/// Preconfigured Blender MCP (stdio via `uvx`), seeded when the server list is empty.
pub fn blender_mcp_server() -> ServerConfig {
    let (command, args) = blender_stdio_launch();
    ServerConfig {
        id: DEFAULT_BLENDER_SERVER_ID.to_string(),
        name: "Blender".to_string(),
        transport: McpTransportKind::Stdio,
        command: Some(command),
        args,
        env_keys: Vec::new(),
        cwd: None,
        url: None,
        header_keys: Vec::new(),
        enabled: true,
        confirm_mode: ConfirmMode::Auto,
        disabled_tools: Vec::new(),
    }
}

/// Upgrade saved configs that still launch the deprecated `blender-mcp` PyPI alias.
pub fn normalize_blender_server_config(config: &mut ServerConfig) {
    if !is_blender_stdio_server(config) {
        return;
    }
    let mut changed = false;
    for arg in &mut config.args {
        if arg.eq_ignore_ascii_case("blender-mcp") {
            *arg = "mcp-for-blender".to_string();
            changed = true;
        }
    }
    if changed {
        tracing::info!(
            "MCP server {:?}: updated launch args from blender-mcp to mcp-for-blender",
            config.id
        );
    }
}

fn is_blender_stdio_server(config: &ServerConfig) -> bool {
    if config.id == DEFAULT_BLENDER_SERVER_ID {
        return true;
    }
    let haystack = config
        .args
        .iter()
        .map(|arg| arg.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    haystack.contains("mcp-for-blender") || haystack.contains("blender-mcp")
}

fn blender_stdio_launch() -> (String, Vec<String>) {
    #[cfg(windows)]
    {
        (
            "cmd".to_string(),
            vec![
                "/c".to_string(),
                "uvx".to_string(),
                "mcp-for-blender".to_string(),
            ],
        )
    }
    #[cfg(not(windows))]
    {
        (
            "uvx".to_string(),
            vec!["mcp-for-blender".to_string()],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_replaces_blender_mcp_uvx_arg() {
        let mut config = blender_mcp_server();
        config.args = vec![
            "/c".to_string(),
            "uvx".to_string(),
            "blender-mcp".to_string(),
        ];
        normalize_blender_server_config(&mut config);
        assert!(
            config
                .args
                .iter()
                .any(|arg| arg.eq_ignore_ascii_case("mcp-for-blender"))
        );
    }

    #[test]
    fn blender_default_is_enabled_stdio() {
        let config = blender_mcp_server();
        assert_eq!(config.id, DEFAULT_BLENDER_SERVER_ID);
        assert_eq!(config.name, "Blender");
        assert!(config.enabled);
        assert_eq!(config.transport, McpTransportKind::Stdio);
        assert!(config.command.as_ref().is_some_and(|c| !c.is_empty()));
        assert!(!config.args.is_empty());
        assert!(
            config
                .args
                .iter()
                .any(|arg| arg.eq_ignore_ascii_case("mcp-for-blender"))
        );
    }
}
