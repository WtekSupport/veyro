use crate::tools::mcp_voice_console::types::{McpTransportKind, ServerConfigInput};

/// Stable id for i18n key `tools.mcpVoiceConsole.serverSetup.{id}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpServerSetupGuideId {
    Blender,
    GenericStdio,
    GenericHttp,
    Generic,
}

impl McpServerSetupGuideId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blender => "blender",
            Self::GenericStdio => "genericStdio",
            Self::GenericHttp => "genericHttp",
            Self::Generic => "generic",
        }
    }
}

pub fn resolve_setup_guide(input: &ServerConfigInput) -> McpServerSetupGuideId {
    if matches_blender_mcp(input) {
        return McpServerSetupGuideId::Blender;
    }
    match input.transport {
        McpTransportKind::Http | McpTransportKind::Sse => McpServerSetupGuideId::GenericHttp,
        McpTransportKind::Stdio if has_stdio_launcher(input) => McpServerSetupGuideId::GenericStdio,
        _ => McpServerSetupGuideId::Generic,
    }
}

fn has_stdio_launcher(input: &ServerConfigInput) -> bool {
    input
        .command
        .as_ref()
        .is_some_and(|value| !value.trim().is_empty())
}

fn matches_blender_mcp(input: &ServerConfigInput) -> bool {
    let haystack = token_haystack(input);
    haystack.contains("mcp-for-blender")
        || haystack.contains("blender-mcp")
        || haystack.contains("mcpforblender")
        || (haystack.contains("blender") && input.transport == McpTransportKind::Stdio)
}

fn token_haystack(input: &ServerConfigInput) -> String {
    let mut parts = Vec::new();
    parts.push(input.name.to_lowercase());
    if let Some(command) = input.command.as_ref() {
        parts.push(command.to_lowercase());
    }
    for arg in &input.args {
        parts.push(arg.to_lowercase());
    }
    if let Some(url) = input.url.as_ref() {
        parts.push(url.to_lowercase());
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::mcp_voice_console::types::ConfirmMode;

    fn stdio_input(args: &[&str]) -> ServerConfigInput {
        ServerConfigInput {
            name: "Blender".to_string(),
            transport: McpTransportKind::Stdio,
            command: Some("cmd".to_string()),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            env: Vec::new(),
            cwd: None,
            url: None,
            headers: Vec::new(),
            enabled: true,
            confirm_mode: ConfirmMode::Auto,
            disabled_tools: Vec::new(),
        }
    }

    #[test]
    fn detects_blender_uvx_package() {
        let input = stdio_input(&["/c", "uvx", "mcp-for-blender"]);
        assert_eq!(resolve_setup_guide(&input), McpServerSetupGuideId::Blender);
    }

    #[test]
    fn detects_http_generic_guide() {
        let input = ServerConfigInput {
            name: "remote".to_string(),
            transport: McpTransportKind::Http,
            command: None,
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            url: Some("http://127.0.0.1:8080/mcp".to_string()),
            headers: Vec::new(),
            enabled: true,
            confirm_mode: ConfirmMode::Auto,
            disabled_tools: Vec::new(),
        };
        assert_eq!(resolve_setup_guide(&input), McpServerSetupGuideId::GenericHttp);
    }
}
