//! llama.cpp `dynamic-link` builds load `ggml-vulkan.dll` via `ggml_backend_load_all()`.
//! That path ignores `GGML_DISABLE_VULKAN`; quarantine the DLL before the first backend init.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static VULKAN_DLLS_HIDDEN: AtomicBool = AtomicBool::new(false);

const DISABLED_SUFFIX: &str = ".veyro-disabled";

fn llama_backend_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
    {
        dirs.push(dir);
    }
    if let Ok(cwd) = std::env::current_dir() {
        if !dirs.iter().any(|dir| dir == &cwd) {
            dirs.push(cwd);
        }
    }
    dirs
}

fn is_active_vulkan_backend_library(name: &str) -> bool {
    #[cfg(windows)]
    let extension_ok = name.ends_with(".dll");
    #[cfg(not(windows))]
    let extension_ok = name.ends_with(".so");

    if !extension_ok || !name.starts_with("ggml-vulkan") {
        return false;
    }
    !name.ends_with(DISABLED_SUFFIX)
        && !name.contains(".veyro-")
        && !name.contains("-disabled-")
}

fn disabled_path(original: &Path) -> PathBuf {
    let file_name = original
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("ggml-vulkan");
    original.with_file_name(format!("{file_name}{DISABLED_SUFFIX}"))
}

fn quarantine_vulkan_library(path: &Path) -> Result<PathBuf, std::io::Error> {
    let backup = disabled_path(path);
    if backup.is_file() {
        let _ = std::fs::remove_file(&backup);
    }
    match std::fs::rename(path, &backup) {
        Ok(()) => Ok(backup),
        Err(first_error) => {
            let pid = std::process::id();
            let alt = path.with_file_name(format!("ggml-vulkan-disabled-{pid}.dll"));
            if alt.is_file() {
                let _ = std::fs::remove_file(&alt);
            }
            std::fs::rename(path, &alt).map_err(|_| first_error)?;
            Ok(alt)
        }
    }
}

fn hide_vulkan_in_dir(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };

    let mut hidden_any = false;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if !is_active_vulkan_backend_library(name) {
            continue;
        }

        match quarantine_vulkan_library(&path) {
            Ok(backup) => {
                hidden_any = true;
                tracing::warn!(
                    "llama Vulkan backend quarantined for CPU-only load ({})",
                    backup.display()
                );
            }
            Err(error) => {
                tracing::warn!(
                    "could not quarantine llama Vulkan backend library {}: {error}. \
                     Close all Veyro processes, delete this file manually if needed, then restart.",
                    path.display()
                );
            }
        }
    }

    hidden_any
}

/// Rename Vulkan ggml backend libraries so `ggml_backend_load_all` skips them.
pub fn hide_vulkan_backend_libraries() {
    let mut hidden_any = false;
    for dir in llama_backend_search_dirs() {
        if hide_vulkan_in_dir(&dir) {
            hidden_any = true;
        }
    }

    if hidden_any {
        VULKAN_DLLS_HIDDEN.store(true, Ordering::SeqCst);
    }
}

pub fn active_vulkan_backend_libraries_present() -> bool {
    for dir in llama_backend_search_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if is_active_vulkan_backend_library(name) {
                return true;
            }
        }
    }
    false
}

/// Restore Vulkan backend libraries quarantined by this or a previous process.
pub fn restore_vulkan_backend_libraries() {
    for dir in llama_backend_search_dirs() {
        restore_vulkan_in_dir(&dir);
    }

    VULKAN_DLLS_HIDDEN.store(false, Ordering::SeqCst);
}

fn restore_vulkan_in_dir(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        let Some(original_name) = name.strip_suffix(DISABLED_SUFFIX) else {
            continue;
        };
        if !original_name.starts_with("ggml-vulkan") {
            continue;
        }
        let restore = dir.join(original_name);
        if restore.is_file() {
            let _ = std::fs::remove_file(&path);
        } else if let Err(error) = std::fs::rename(&path, &restore) {
            tracing::warn!(
                "could not restore quarantined llama Vulkan backend library {} -> {}: {error}",
                path.display(),
                restore.display()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn detects_active_vulkan_backend_names() {
        assert!(is_active_vulkan_backend_library("ggml-vulkan.dll"));
        assert!(is_active_vulkan_backend_library("ggml-vulkan-x86_64-pc-windows-msvc.dll"));
        assert!(!is_active_vulkan_backend_library("ggml-vulkan.dll.veyro-disabled"));
        assert!(!is_active_vulkan_backend_library("ggml-vulkan-disabled-42.dll"));
        assert!(!is_active_vulkan_backend_library("ggml-cpu.dll"));
    }

    #[test]
    fn quarantine_renames_active_dll_when_backup_exists() {
        let dir = std::env::temp_dir().join(format!(
            "veyro-vulkan-hide-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");

        let active = dir.join("ggml-vulkan.dll");
        let disabled = dir.join(format!("ggml-vulkan.dll{DISABLED_SUFFIX}"));
        fs::write(&active, b"vulkan").expect("write active");
        fs::write(&disabled, b"backup").expect("write backup");

        quarantine_vulkan_library(&active).expect("quarantine");
        assert!(!active.is_file());
        assert!(disabled.is_file());

        restore_vulkan_in_dir(&dir);
        assert!(active.is_file());
        assert!(!disabled.is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
