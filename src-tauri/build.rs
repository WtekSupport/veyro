use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Avoid touching bundled resources when unchanged (Tauri dev watches `resources/`).
fn copy_if_changed(source: &Path, dest: &Path) -> io::Result<()> {
    let source_bytes = fs::read(source)?;
    if dest.is_file() {
        if let Ok(dest_bytes) = fs::read(dest) {
            if dest_bytes == source_bytes {
                return Ok(());
            }
        }
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(dest, source_bytes)
}

/// Tauri sets these cfgs; register them for `unexpected_cfgs` when tauri-build is skipped.
fn emit_tauri_cfg_check_lints() {
    println!("cargo::rustc-check-cfg=cfg(desktop)");
    println!("cargo::rustc-check-cfg=cfg(mobile)");
}

fn main() {
    emit_tauri_cfg_check_lints();

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let version_path = manifest_dir.join("../version.json");
    println!("cargo:rerun-if-changed={}", version_path.display());

    let version_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&version_path).expect("read version.json"))
            .expect("parse version.json");
    let major = version_json["major"].as_u64().expect("major");
    let minor = version_json["minor"].as_u64().expect("minor");
    let build = version_json["build"].as_u64().expect("build");
    let semver = format!("{major}.{minor}.{build}");
    let display = semver.clone();

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(
        out_dir.join("app_version.rs"),
        format!(
            r#"pub const VERSION_DISPLAY: &str = "{display}";
pub const VERSION_SEMVER: &str = "{semver}";
pub const VERSION_MAJOR: u32 = {major};
pub const VERSION_MINOR: u32 = {minor};
pub const VERSION_BUILD: u32 = {build};
"#
        ),
    )
    .expect("write app_version.rs");

    let source = manifest_dir.join("../docs/dictionary/dictionary.default.toml");
    let dest_dir = manifest_dir.join("resources/dictionary");
    let dest = dest_dir.join("dictionary.toml");

    if source.is_file() {
        copy_if_changed(&source, &dest).expect("copy dictionary.default.toml to resources");
        println!("cargo:rerun-if-changed={}", source.display());
    } else if !dest.is_file() {
        panic!(
            "missing default dictionary: {} (expected source at {})",
            dest.display(),
            source.display()
        );
    }

    let legal_source = manifest_dir.join("../docs/legal/third-party-licenses.json");
    let legal_dest_dir = manifest_dir.join("resources/legal");
    let legal_dest = legal_dest_dir.join("third-party-licenses.json");
    if legal_source.is_file() {
        copy_if_changed(&legal_source, &legal_dest).expect("copy third-party-licenses.json");
        println!("cargo:rerun-if-changed={}", legal_source.display());
    } else if !legal_dest.is_file() {
        panic!(
            "missing third-party licenses: {} (expected source at {})",
            legal_dest.display(),
            legal_source.display()
        );
    }

    #[cfg(windows)]
    {
        let export_manifest = manifest_dir.join("windows/export-asinvoker.manifest.xml");
        println!("cargo:rustc-link-arg-bin-export-bindings=/MANIFEST:NO");
        println!(
            "cargo:rustc-link-arg-bin-export-bindings=/MANIFESTINPUT:{}",
            export_manifest.display()
        );
        println!("cargo:rerun-if-changed={}", export_manifest.display());
    }

    #[cfg(windows)]
    let windows = tauri_build::WindowsAttributes::new()
        .app_manifest(include_str!("windows/manifest.xml"));

    #[cfg(windows)]
    let attrs = tauri_build::Attributes::new().windows_attributes(windows);

    #[cfg(windows)]
    tauri_build::try_build(attrs).expect("failed to run tauri-build");

    #[cfg(not(windows))]
    tauri_build::build();

    #[cfg(all(windows, feature = "silero-te"))]
    stage_windows_libtorch_dlls(&manifest_dir);

    let build_features = enabled_cargo_features();
    if !build_features.is_empty() {
        println!(
            "cargo:rustc-env=VEYRO_CARGO_BUILD_FEATURES={}",
            build_features.join(",")
        );
    }
    println!(
        "cargo:rustc-env=VEYRO_MANIFEST_DIR={}",
        manifest_dir.display()
    );

    println!(
        "cargo:rerun-if-changed={}",
        manifest_dir.join("src/tools/heavy_job.rs").display()
    );
}

fn enabled_cargo_features() -> Vec<String> {
    std::env::vars()
        .filter_map(|(key, value)| {
            if !key.starts_with("CARGO_FEATURE_") || value != "1" {
                return None;
            }
            let name = key["CARGO_FEATURE_".len()..].to_lowercase().replace('_', "-");
            Some(name)
        })
        .collect()
}

#[cfg(all(windows, feature = "silero-te"))]
fn stage_windows_libtorch_dlls(manifest_dir: &PathBuf) {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let Some(profile_dir) = out_dir.ancestors().nth(3).map(PathBuf::from) else {
        return;
    };
    let deps_dir = profile_dir.join("deps");
    let binaries_dir = manifest_dir.join("binaries");
    let triple = "x86_64-pc-windows-msvc";
    let suffix = format!("-{triple}.dll");

    let Ok(entries) = fs::read_dir(&binaries_dir) else {
        return;
    };

    let libtorch_prefixes = [
        "c10-",
        "torch-",
        "torch_cpu-",
        "torch_global_deps-",
        "fbgemm-",
        "asmjit-",
        "fbjni-",
        "uv-",
        "libiomp5md-",
        "libiompstubs5md-",
        "pytorch_jni-",
        "mkl_",
    ];

    let _ = fs::create_dir_all(&deps_dir);
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if !name.ends_with(&suffix) {
            continue;
        }
        if !libtorch_prefixes
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            continue;
        }
        let dest_name = name.trim_end_matches(&suffix).to_string() + ".dll";
        for dest_dir in [&profile_dir, &deps_dir] {
            let dest = dest_dir.join(&dest_name);
            if fs::copy(&path, &dest).is_ok() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}
