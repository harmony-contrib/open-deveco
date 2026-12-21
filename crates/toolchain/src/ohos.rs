//! Shared, read-only OHOS target and host discovery. Adapters own invocation;
//! only an explicit Generate Bindings action publishes into a host.
use crate::failure;
use open_deveco_core::{CoreError, CoreResult, ToolchainSettings};
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

mod bindings;
pub use bindings::{Bindings, Producer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Abi {
    Arm64,
    X86_64,
    Arm32,
}

impl Abi {
    pub fn directory(self) -> &'static str {
        match self {
            Self::Arm64 => "arm64-v8a",
            Self::X86_64 => "x86_64",
            Self::Arm32 => "armeabi-v7a",
        }
    }
    fn parse(value: &str) -> CoreResult<Self> {
        match value {
            "arm64" | "arm64-v8a" => Ok(Self::Arm64),
            "x86_64" => Ok(Self::X86_64),
            "arm32" | "armeabi-v7a" => Ok(Self::Arm32),
            _ => Err(invalid(format!("unsupported ABI: {value}"))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Profile {
    pub targets: Vec<Abi>,
    host: Option<PathBuf>,
    ambiguous: bool,
    boundary: PathBuf,
}

fn invalid(message: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("OHOS native bindings: {message}"))
}

fn safe(root: &Path, path: &Path) -> CoreResult<()> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| invalid("path outside workspace"))?;
    let mut current = root.to_owned();
    if current.is_symlink() {
        return Err(invalid(format!("symlink: {}", root.display())));
    }
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(invalid("relative traversal"));
        };
        current.push(name);
        if current.is_symlink() {
            return Err(invalid(format!("symlink: {}", current.display())));
        }
    }
    Ok(())
}

/// Validate both the selected manifest and conventional output directories
/// before launching a compiler, and once more before gathering its outputs.
pub fn check_paths(root: &Path, settings: &ToolchainSettings, relative: &[&str]) -> CoreResult<()> {
    let boundary = settings
        .native_workspace
        .as_deref()
        .unwrap_or_else(|| module_boundary(root));
    safe(boundary, root)?;
    for item in relative {
        safe(boundary, &root.join(item))?;
    }
    Ok(())
}

fn read(path: &Path) -> CoreResult<Value> {
    let text = fs::read_to_string(path).map_err(failure)?;
    json5::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| invalid(format!("{}: {e}", path.display())))
}

// When called outside the IDE, do not walk arbitrary parents in search of a
// writable package. Only the conventional module layout implies a parent.
fn module_boundary(root: &Path) -> &Path {
    for dir in root.ancestors().take(5) {
        if dir.ends_with("src/main")
            && let Some(parent) = dir.parent().and_then(Path::parent)
        {
            return parent;
        }
    }
    if root
        .file_name()
        .is_some_and(|n| n == "native" || n == "rust" || n == "cangjie")
    {
        return root.parent().unwrap_or(root);
    }
    root
}

impl Profile {
    pub fn load(root: &Path, settings: &ToolchainSettings) -> CoreResult<Self> {
        let boundary = settings
            .native_workspace
            .as_deref()
            .unwrap_or_else(|| module_boundary(root));
        safe(boundary, root)?;
        let mut profile = Self {
            targets: vec![Abi::Arm64],
            host: None,
            ambiguous: false,
            boundary: boundary.to_owned(),
        };
        let mut local = None;
        for dir in root.ancestors().take_while(|p| p.starts_with(boundary)) {
            let config = dir.join("build-profile.json5");
            let package = dir.join("oh-package.json5");
            safe(boundary, &config)?;
            safe(boundary, &package)?;
            if config.is_file() {
                let data = read(&config)?;
                if let Some(modules) = data.get("modules") {
                    // The repository template puts a Rust crate next to entry,
                    // not inside it. Prefer the unique declared entry module.
                    let mut hosts = Vec::new();
                    let mut entries = Vec::new();
                    for module in modules
                        .as_array()
                        .ok_or_else(|| invalid("expected modules array"))?
                    {
                        let Some(relative) = module["srcPath"].as_str() else {
                            continue;
                        };
                        let path = Path::new(relative);
                        if path.is_absolute()
                            || !path.components().any(|p| matches!(p, Component::Normal(_)))
                            || path
                                .components()
                                .any(|p| !matches!(p, Component::Normal(_) | Component::CurDir))
                        {
                            return Err(invalid("invalid module path"));
                        }
                        let path = dir.join(path);
                        let manifest = path.join("src/main/module.json5");
                        safe(boundary, &manifest)?;
                        safe(boundary, &path.join("oh-package.json5"))?;
                        if !path.join("oh-package.json5").is_file() {
                            continue;
                        }
                        if manifest.is_file() && read(&manifest)?["module"]["type"] == "entry" {
                            entries.push(path.clone());
                        }
                        hosts.push(path);
                    }
                    let choices = if entries.is_empty() { hosts } else { entries };
                    if choices.len() == 1 {
                        let host = choices.into_iter().next().unwrap();
                        let config = host.join("build-profile.json5");
                        safe(boundary, &config)?;
                        if config.is_file() {
                            local = Some(read(&config)?);
                        }
                        profile.host = Some(host);
                    } else {
                        profile.ambiguous = true;
                    }
                    break;
                }
                if local.is_none() {
                    local = Some(data);
                }
            }
            if package.is_file() {
                profile.host = Some(dir.to_owned());
                break;
            }
        }
        if let Some(data) = local {
            let (mode, target) = settings
                .native_profile
                .as_ref()
                .map(|(m, t)| (m.as_str(), t.as_str()))
                .unwrap_or(("debug", "default"));
            profile.targets = filters(&data, mode, target)?;
        }
        Ok(profile)
    }
}

fn filters(data: &Value, mode: &str, target: &str) -> CoreResult<Vec<Abi>> {
    fn selected<'a>(node: &'a Value, key: &str, name: &str) -> Option<&'a Value> {
        node.get(key)?
            .as_array()?
            .iter()
            .find(|v| v["name"] == name)
    }
    let target = selected(data, "targets", target);
    let mut value = None;
    for item in [
        Some(data),
        selected(data, "buildOptionSet", mode),
        target,
        target.and_then(|t| selected(t, "buildOptionSet", mode)),
    ]
    .into_iter()
    .flatten()
    {
        for node in [item, &item["buildOption"]] {
            for path in [
                "/abiFilters",
                "/nativeLib/filter/abiFilters",
                "/externalNativeOptions/abiFilters",
            ] {
                if let Some(v) = node.pointer(path) {
                    value = Some(v);
                }
            }
        }
    }
    let Some(value) = value else {
        return Ok(vec![Abi::Arm64]);
    };
    let list = value
        .as_array()
        .ok_or_else(|| invalid("expected abiFilters array"))?;
    let mut targets = Vec::new();
    for raw in list {
        let abi = Abi::parse(raw.as_str().ok_or_else(|| invalid("expected ABI name"))?)?;
        if !targets.contains(&abi) {
            targets.push(abi);
        }
    }
    if targets.is_empty() {
        return Err(invalid("empty abiFilters"));
    }
    Ok(targets)
}

#[cfg(test)]
mod tests;
