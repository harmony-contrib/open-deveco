//! Local development extension mounting (`Install Dev Extension`) with optional Rust Wasm check.
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::PluginHost;
use crate::package::{Package, check_resource, read_bounded};

pub(super) const BUILD_WASM_NOTE: &str = "build_wasm";

/// Install a local unpacked extension directory without copying over or mutating user sources.
/// Keeps `record.market = None` and `record.source` pointing to the developer's folder so
/// `dev_watch` and `reload()` reflect live edits automatically.
pub(super) fn install_local_dev(
    host: &PluginHost,
    raw_dir: &str,
    build_wasm: bool,
) -> Result<(), String> {
    let trimmed = raw_dir.trim();
    if trimmed.is_empty() {
        return Err("Choose a local extension folder".into());
    }
    let dir = Path::new(trimmed)
        .canonicalize()
        .map_err(|err| format!("Dev extension folder error: {err}"))?;
    if !dir.is_dir() {
        return Err("Dev extension path is not a directory".into());
    }
    if build_wasm {
        maybe_build_rust_wasm(&dir)?;
    }
    let import = host.sources.local(&dir)?;
    let id = import.package.manifest.id.clone();

    host.update(|state| {
        if state.builtins.contains_key(&id) {
            return Err("Cannot shadow a built-in extension".into());
        }
        if let Some(old) = state.index.records.get(&id)
            && old.market.is_some()
        {
            return Err(
                "Uninstall the marketplace version before mounting a local dev extension".into(),
            );
        }
        let replace = state.entries.contains_key(&id).then_some(id.as_str());
        host.import(state, import, replace)?;
        Ok(())
    })
}

fn maybe_build_rust_wasm(dir: &Path) -> Result<(), String> {
    let manifest_path = check_resource(dir, "extension.toml")?;
    let raw = read_bounded(&manifest_path, 512 * 1024)?;
    let table: toml::map::Map<String, toml::Value> =
        toml::from_slice(&raw).map_err(|err| format!("extension.toml: {err}"))?;
    let has_lib = table.get("lib").and_then(toml::Value::as_table).is_some();
    if !has_lib || fs::symlink_metadata(dir.join("extension.wasm")).is_ok() {
        return Ok(());
    }
    if fs::symlink_metadata(dir.join("Cargo.toml")).is_err() {
        return Ok(());
    }
    if let Ok(pkg) = Package::read(dir)
        && pkg.manifest.component.is_some()
    {
        return Ok(());
    }
    let output = Command::new("cargo")
        .args(["build", "--target", "wasm32-wasip2", "--release"])
        .current_dir(dir)
        .output()
        .map_err(|err| format!("Failed to launch cargo for dev extension build: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail = stderr
            .lines()
            .rev()
            .take(8)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!(
            "Failed building wasm32-wasip2 extension component:\n{tail}"
        ));
    }
    Ok(())
}
