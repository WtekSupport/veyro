#[cfg(windows)]
pub fn assign_process_to_job(_child_pid: u32) {
    // Best-effort: rmcp child wrapper already kills on drop; Job Object wiring can follow.
}

#[cfg(not(windows))]
pub fn assign_process_to_job(_child_pid: u32) {}
