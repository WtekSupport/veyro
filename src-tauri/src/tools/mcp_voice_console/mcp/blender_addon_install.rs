use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::process::Command;
use tokio::time::timeout;

use crate::tools::mcp_voice_console::mcp::process_env::{
    configure_stdio_process, prepare_stdio_launch,
};

static INSTALL_SCHEDULED: AtomicBool = AtomicBool::new(false);
static INSTALL_SUCCEEDED: AtomicBool = AtomicBool::new(false);
static POST_INSTALL_REMINDER_EMITTED: AtomicBool = AtomicBool::new(false);

pub fn blender_addon_install_succeeded() -> bool {
    INSTALL_SUCCEEDED.load(Ordering::SeqCst)
}

pub fn emit_blender_restart_reminder_if_needed() {
    if !INSTALL_SUCCEEDED.load(Ordering::SeqCst) {
        return;
    }
    if POST_INSTALL_REMINDER_EMITTED
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    tracing::warn!(
        target: "mcp_stdio",
        "Blender MCP add-on files are updated; restart Blender and press Start MCP Server in the add-on"
    );
}

const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

/// Runs at most once per Veyro process when stderr indicates an outdated Blender MCP add-on.
pub fn schedule_blender_addon_install(server_id: &str) {
    if INSTALL_SCHEDULED
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    let server_id = server_id.to_string();
    tokio::spawn(async move {
        match run_install_addon().await {
            Ok(()) => {
                INSTALL_SUCCEEDED.store(true, Ordering::SeqCst);
                tracing::warn!(
                    target: "mcp_stdio",
                    server_id = %server_id,
                    "Blender MCP add-on install finished OK. Restart Blender, then Start MCP Server \
                     in «Interface: MCP for Blender»"
                );
            }
            Err(error) => {
                INSTALL_SCHEDULED.store(false, Ordering::SeqCst);
                tracing::warn!(
                    target: "mcp_stdio",
                    server_id = %server_id,
                    "Automatic Blender MCP add-on install failed: {error}"
                );
            }
        }
    });
}

pub fn install_addon_launch() -> (String, Vec<String>) {
    #[cfg(windows)]
    {
        (
            "cmd".to_string(),
            vec![
                "/c".to_string(),
                "uvx".to_string(),
                "mcp-for-blender".to_string(),
                "install-addon".to_string(),
            ],
        )
    }
    #[cfg(not(windows))]
    {
        (
            "uvx".to_string(),
            vec![
                "mcp-for-blender".to_string(),
                "install-addon".to_string(),
            ],
        )
    }
}

async fn run_install_addon() -> Result<(), String> {
    let (program, args) = install_addon_launch();
    let (program, args) = prepare_stdio_launch(&program, &args);

    let mut command = Command::new(&program);
    command.args(&args);
    configure_stdio_process(&mut command);
    command.stdin(Stdio::null());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.as_std_mut().creation_flags(CREATE_NO_WINDOW);
    }

    let output = timeout(INSTALL_TIMEOUT, command.output())
        .await
        .map_err(|_| "install-addon timed out after 10 minutes".to_string())?
        .map_err(|error| format!("failed to spawn install-addon: {error}"))?;

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    Err(format!(
        "exit {} — stdout: {stdout} stderr: {stderr}",
        output.status
    ))
}

pub fn stderr_indicates_outdated_blender_addon(line: &str) -> bool {
    line.contains("protocol 13 is behind expected 14")
        || line.contains("addon on disk is outdated (expected protocol 14)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_launch_includes_install_addon_subcommand() {
        let (_, args) = install_addon_launch();
        assert!(
            args.iter()
                .any(|arg| arg.eq_ignore_ascii_case("install-addon"))
        );
        assert!(
            args.iter()
                .any(|arg| arg.eq_ignore_ascii_case("mcp-for-blender"))
        );
    }

    #[test]
    fn detects_protocol_mismatch_lines() {
        assert!(stderr_indicates_outdated_blender_addon(
            "Blender addon protocol 13 is behind expected 14."
        ));
        assert!(!stderr_indicates_outdated_blender_addon("connected ok"));
    }
}
