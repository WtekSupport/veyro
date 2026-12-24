use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;

use process_wrap::tokio::CommandWrap;
use rmcp::transport::TokioChildProcess;
use rmcp::ServiceExt;
use rmcp::service::RunningService;
use rmcp::RoleClient;
use tokio::time::timeout;

use crate::tools::mcp_voice_console::mcp::process_env::{
    configure_stdio_process, prepare_stdio_launch,
};
use crate::tools::mcp_voice_console::mcp::stderr_drain::spawn_stdio_stderr_drain;
use crate::tools::mcp_voice_console::mcp::process_win::assign_process_to_job;
use crate::tools::mcp_voice_console::secrets;
use crate::tools::mcp_voice_console::types::{McpTransportKind, ServerConfig};

pub type McpClient = RunningService<RoleClient, ()>;

pub async fn connect_server(
    config: &ServerConfig,
    connect_timeout_sec: u32,
) -> Result<McpClient, String> {
    let duration = Duration::from_secs(connect_timeout_sec.max(5) as u64);
    timeout(duration, connect_server_inner(config))
        .await
        .map_err(|_| "tools.mcpVoiceConsole.connectTimeout".to_string())?
}

async fn connect_server_inner(config: &ServerConfig) -> Result<McpClient, String> {
    match config.transport {
        McpTransportKind::Stdio => connect_stdio(config).await,
        McpTransportKind::Http | McpTransportKind::Sse => connect_http(config).await,
    }
}

async fn connect_stdio(config: &ServerConfig) -> Result<McpClient, String> {
    let command = config
        .command
        .as_ref()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "tools.mcpVoiceConsole.missingCommand".to_string())?;
    let (command, args) = prepare_stdio_launch(command, &config.args);

    let wrap = CommandWrap::with_new(&command, |command| {
        command.args(&args);
        if let Some(cwd) = config.cwd.as_ref().filter(|value| !value.trim().is_empty()) {
            command.current_dir(cwd);
        }
        configure_stdio_process(command);
        for key in &config.env_keys {
            if let Ok(value) = secrets::load_secret(&config.id, key) {
                command.env(key, value);
            }
        }
        command.stdin(Stdio::piped());
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.as_std_mut().creation_flags(CREATE_NO_WINDOW);
        }
    });

    let (transport, stderr) = TokioChildProcess::builder(wrap)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    if let Some(stderr) = stderr {
        spawn_stdio_stderr_drain(config.id.clone(), stderr);
    }
    if let Some(pid) = transport.id() {
        assign_process_to_job(pid);
    }
    let client = ()
        .serve(transport)
        .await
        .map_err(|error| format!("tools.mcpVoiceConsole.connectFailed|{error}"))?;
    Ok(client)
}

async fn connect_http(config: &ServerConfig) -> Result<McpClient, String> {
    use http::HeaderValue;
    use rmcp::transport::StreamableHttpClientTransport;
    use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;

    let url = config
        .url
        .as_ref()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "tools.mcpVoiceConsole.missingUrl".to_string())?
        .to_string();

    let mut custom_headers = HashMap::new();
    for key in &config.header_keys {
        if let Ok(value) = secrets::load_secret(&config.id, key) {
            if let (Ok(name), Ok(header_value)) = (
                key.parse::<http::HeaderName>(),
                HeaderValue::from_str(&value),
            ) {
                custom_headers.insert(name, header_value);
            }
        }
    }

    let mut transport_config = StreamableHttpClientTransportConfig::with_uri(url);
    if !custom_headers.is_empty() {
        transport_config = transport_config.custom_headers(custom_headers);
    }

    let transport = StreamableHttpClientTransport::from_config(transport_config);
    let client = ()
        .serve(transport)
        .await
        .map_err(|error| format!("tools.mcpVoiceConsole.connectFailed|{error}"))?;
    Ok(client)
}
