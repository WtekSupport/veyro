use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tokio::process::Command;

const LAUNCHER_NAMES: &[&str] = &[
    "uvx", "uv", "npx", "npm", "node", "python", "python3", "py", "deno", "bun",
];

/// GUI apps on Windows often miss the user `Path` from the registry; MCP stdio servers
/// (`uvx`, `npx`, etc.) need the same search path as a normal shell.
pub fn configure_stdio_process(command: &mut Command) {
    if let Some(path) = merged_path_env_value() {
        command.env("PATH", path);
    }
    #[cfg(windows)]
    configure_python_utf8_io(command);
}

#[cfg(feature = "local-llm")]
pub fn enrich_std_command_path(command: &mut std::process::Command) {
    if let Some(path) = merged_path_env_value() {
        command.env("PATH", path);
    }
}

/// `uvx` MCP servers are Python; on Russian/default Windows consoles `print()` can crash on → (cp1251).
#[cfg(windows)]
fn configure_python_utf8_io(command: &mut Command) {
    command.env("PYTHONUTF8", "1");
    command.env("PYTHONIOENCODING", "utf-8");
}

/// Resolve bare launcher names (`uvx`, `npx`, …) to an absolute path when possible.
pub fn resolve_stdio_token(token: &str) -> String {
    let trimmed = token.trim();
    if !should_resolve_as_executable(trimmed) {
        return token.to_string();
    }
    find_in_tool_path(trimmed)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| token.to_string())
}

/// Resolve the program and rewrite `uvx` → `uv tool run …` when only `uv` is installed.
pub fn prepare_stdio_launch(command: &str, args: &[String]) -> (String, Vec<String>) {
    let command = resolve_stdio_token(command);
    let args: Vec<String> = args.iter().map(|arg| resolve_stdio_token(arg)).collect();

    if token_is_unresolved_uvx(&command) {
        if let Some((uv, rest)) = uv_tool_run_from_uvx(&args) {
            return (uv, rest);
        }
    }

    if let Some(index) = args.iter().position(|arg| token_is_unresolved_uvx(arg)) {
        if let Some(uv) = find_in_tool_path("uv") {
            let uv_str = uv.to_string_lossy().into_owned();
            let package_args: Vec<String> = args[(index + 1)..].to_vec();
            let mut new_args = args[..index].to_vec();
            new_args.push(uv_str);
            new_args.push("tool".into());
            new_args.push("run".into());
            new_args.extend(package_args);
            return (command, new_args);
        }
    }

    (command, args)
}

fn token_is_unresolved_uvx(token: &str) -> bool {
    token.eq_ignore_ascii_case("uvx") && !Path::new(token).is_file()
}

fn uv_tool_run_from_uvx(args_from_uvx: &[String]) -> Option<(String, Vec<String>)> {
    let uv = find_in_tool_path("uv")?;
    let package_args: Vec<String> = args_from_uvx
        .iter()
        .skip_while(|arg| arg.eq_ignore_ascii_case("uvx"))
        .cloned()
        .collect();
    let mut out = vec!["tool".to_string(), "run".to_string()];
    out.extend(package_args);
    Some((uv.to_string_lossy().into_owned(), out))
}

fn should_resolve_as_executable(token: &str) -> bool {
    if token.is_empty()
        || token.starts_with('-')
        || token.contains('\\')
        || token.contains('/')
        || token.eq_ignore_ascii_case("/c")
    {
        return false;
    }
    if Path::new(token).extension().is_some() {
        return false;
    }
    LAUNCHER_NAMES
        .iter()
        .any(|name| token.eq_ignore_ascii_case(name))
}

fn find_in_tool_path(name: &str) -> Option<PathBuf> {
    for file_name in candidate_file_names(name) {
        for dir in merged_path_directories() {
            let candidate = dir.join(&file_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if name.eq_ignore_ascii_case("uvx") {
        if let Some(uv) = find_in_tool_path("uv") {
            let sibling = uv.with_file_name("uvx.exe");
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }

    None
}

fn candidate_file_names(name: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            format!("{name}.exe"),
            format!("{name}.cmd"),
            format!("{name}.bat"),
            name.to_string(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec![name.to_string()]
    }
}

fn merged_path_env_value() -> Option<String> {
    let dirs = merged_path_directories();
    if dirs.is_empty() {
        return None;
    }
    Some(
        std::env::join_paths(dirs.iter().map(|dir| dir.as_os_str()))
            .ok()?
            .to_string_lossy()
            .into_owned(),
    )
}

fn merged_path_directories() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    append_common_tool_dirs(&mut dirs);

    if let Ok(process_path) = std::env::var("PATH") {
        dirs.extend(std::env::split_paths(&process_path));
    }

    #[cfg(windows)]
    {
        if let Some(user) = read_windows_path(
            winreg::enums::HKEY_CURRENT_USER,
            r"Environment",
            "Path",
        ) {
            dirs.extend(split_expanded_paths(&user));
        }
        if let Some(machine) = read_windows_path(
            winreg::enums::HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
            "Path",
        ) {
            dirs.extend(split_expanded_paths(&machine));
        }
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if seen.insert(dir.clone()) {
            out.push(dir);
        }
    }
    out
}

fn split_expanded_paths(value: &str) -> Vec<PathBuf> {
    let expanded = expand_windows_env_string(value);
    std::env::split_paths(&expanded).collect()
}

fn expand_windows_env_string(value: &str) -> String {
    let mut out = value.to_string();
    for _ in 0..16 {
        let mut changed = false;
        for (key, val) in std::env::vars() {
            let pattern = format!("%{key}%");
            if out.contains(&pattern) {
                out = out.replace(&pattern, &val);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    out
}

fn append_common_tool_dirs(dirs: &mut Vec<PathBuf>) {
    let push = |dirs: &mut Vec<PathBuf>, path: PathBuf| {
        if path.is_dir() {
            dirs.push(path);
        }
    };

    if let Some(home) = dirs::home_dir() {
        push(dirs, home.join(".local").join("bin"));
        push(dirs, home.join(".cargo").join("bin"));
        push(dirs, home.join("scoop").join("shims"));
        push(dirs, home.join("AppData").join("Local").join("Programs").join("uv"));
        push(dirs, home.join("AppData").join("Local").join("uv"));
        push(dirs, home.join("AppData").join("Roaming").join("npm"));
        push(dirs, home.join("AppData").join("Local").join("Microsoft").join("WindowsApps"));
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        push(dirs, PathBuf::from(appdata).join("npm"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let base = PathBuf::from(&local);
        push(dirs, base.join("Programs").join("uv"));
        push(dirs, base.join("uv"));
    }
}

#[cfg(windows)]
fn read_windows_path(
    hive: winreg::HKEY,
    subkey: &str,
    value_name: &str,
) -> Option<String> {
    use winreg::RegKey;

    RegKey::predef(hive)
        .open_subkey(subkey)
        .ok()?
        .get_value(value_name)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_percent_userprofile_in_path() {
        std::env::set_var("VEYRO_TEST_EXPAND", "C:\\Users\\test");
        let expanded = expand_windows_env_string(r"%VEYRO_TEST_EXPAND%\.local\bin");
        assert_eq!(expanded, r"C:\Users\test\.local\bin");
        std::env::remove_var("VEYRO_TEST_EXPAND");
    }

    #[test]
    fn skips_non_launcher_args() {
        assert_eq!(resolve_stdio_token("/c"), "/c");
        assert_eq!(resolve_stdio_token("blender-mcp"), "blender-mcp");
    }
}
