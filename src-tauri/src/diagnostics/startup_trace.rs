use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Append a line to `%APPDATA%\\Veyro\\debug\\startup.log`.
pub fn append(message: &str) {
    let Some(base) = std::env::var_os("APPDATA") else {
        return;
    };
    let path: PathBuf = PathBuf::from(base)
        .join("Veyro")
        .join("debug")
        .join("startup.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let pid = std::process::id();
        let _ = writeln!(file, "{ms} pid={pid} {message}");
    }
}
