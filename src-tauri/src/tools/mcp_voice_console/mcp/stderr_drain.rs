use std::sync::atomic::{AtomicBool, Ordering};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::ChildStderr;

use crate::tools::mcp_voice_console::mcp::blender_addon_install::{
    blender_addon_install_succeeded, emit_blender_restart_reminder_if_needed,
    schedule_blender_addon_install, stderr_indicates_outdated_blender_addon,
};

static BLENDER_PROTOCOL_WARN_EMITTED: AtomicBool = AtomicBool::new(false);

pub fn spawn_stdio_stderr_drain(server_id: String, stderr: ChildStderr) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if stderr_indicates_outdated_blender_addon(&line) {
                if blender_addon_install_succeeded() {
                    emit_blender_restart_reminder_if_needed();
                    continue;
                }
                if BLENDER_PROTOCOL_WARN_EMITTED
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    tracing::warn!(
                        target: "mcp_stdio",
                        server_id = %server_id,
                        "Blender MCP add-on is outdated (protocol 13); installing add-on files automatically"
                    );
                    schedule_blender_addon_install(&server_id);
                }
                continue;
            }
            log_mcp_stderr_line(&server_id, &line);
        }
    });
}

fn log_mcp_stderr_line(server_id: &str, line: &str) {
    if should_skip_mcp_stderr_line(line) {
        return;
    }

    if line.contains(" - ERROR - ") {
        tracing::error!(target: "mcp_stdio", server_id, "{line}");
        return;
    }
    if line.contains(" - WARNING - ") {
        tracing::warn!(target: "mcp_stdio", server_id, "{line}");
        return;
    }
    if line.contains(" - INFO - ") || line.contains(" - DEBUG - ") {
        tracing::debug!(target: "mcp_stdio", server_id, "{line}");
        return;
    }

    tracing::debug!(target: "mcp_stdio", server_id, "{line}");
}

fn should_skip_mcp_stderr_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with('\u{2500}') || trimmed.starts_with("https://github.com/ahujasid/mcp-for-blender")
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("blender-mcp is now mcp-for-blender")
        || lower.contains("compatibility wrapper")
        || lower.contains("when convenient, update your mcp client")
        || lower.contains("nothing you need to change today")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_blender_rename_banner_lines() {
        assert!(should_skip_mcp_stderr_line(
            "  blender-mcp is now mcp-for-blender."
        ));
        assert!(!should_skip_mcp_stderr_line(
            "2026-01-01 - BlenderMCPServer - ERROR - socket failed"
        ));
    }
}
