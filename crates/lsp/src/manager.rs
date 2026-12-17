use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;

use open_deveco_core::{LanguageId, ResourceEntry, ToolchainSettings};
use serde_json::{Value, json};

use crate::jsonrpc::{self, LspClient};

pub(super) struct OpenDoc {
    pub(super) language: LanguageId,
    pub(super) content: String,
    pub(super) version: i64,
}

#[derive(Default)]
pub(super) struct Sidecars {
    pub(super) arkts: Option<LspClient>,
    pub(super) clangd: Option<LspClient>,
    pub(super) arkts_probed: bool,
    pub(super) arkts_starting: bool,
    pub(super) arkts_generation: u64,
    pub(super) clangd_probed: bool,
}

/// 多语言 LSP 管理器。
pub struct LspManager {
    pub(super) workspace_root: RwLock<Option<PathBuf>>,
    pub(super) toolchain: RwLock<ToolchainSettings>,
    pub(super) docs: Arc<RwLock<HashMap<PathBuf, OpenDoc>>>,
    pub(super) sidecars: Arc<Mutex<Sidecars>>,
    pub(super) resources: RwLock<Vec<ResourceEntry>>,
}

impl Default for LspManager {
    fn default() -> Self {
        Self {
            workspace_root: RwLock::new(None),
            toolchain: RwLock::new(ToolchainSettings::default()),
            docs: Arc::new(RwLock::new(HashMap::new())),
            sidecars: Arc::new(Mutex::new(Sidecars::default())),
            resources: RwLock::new(Vec::new()),
        }
    }
}

impl std::fmt::Debug for LspManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspManager").finish()
    }
}

impl LspManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub(super) fn infer_language(&self, path: &Path) -> LanguageId {
        if let Some(doc) = self.docs.read().unwrap_or_else(|e| e.into_inner()).get(path) {
            return doc.language;
        }
        match path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "ets" => LanguageId::ArkTs,
            "ts" | "tsx" | "js" | "jsx" => LanguageId::TypeScript,
            "json5" | "json" => LanguageId::Json5,
            "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" => LanguageId::Cpp,
            "cj" => LanguageId::Cangjie,
            "rs" => LanguageId::Rust,
            _ => LanguageId::ArkTs,
        }
    }

    pub(super) fn open_docs_snapshot(&self) -> Vec<(PathBuf, String)> {
        self.docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(p, doc)| (p.clone(), doc.content.clone()))
            .collect()
    }

    pub(super) fn sdk_ets_dirs(&self) -> Vec<PathBuf> {
        let tc = self
            .toolchain
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(raw) = tc
            .sdk_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Vec::new();
        };
        let Some(sdk) = resolve_sdk_path(raw) else {
            return Vec::new();
        };
        let mut dirs = Vec::new();
        for root in [Some(sdk.clone()), resolve_hms_path(&sdk)].into_iter().flatten() {
            let ets = if root.file_name().is_some_and(|n| n == "ets") {
                root.clone()
            } else {
                root.join("ets")
            };
            if ets.is_dir() {
                dirs.push(ets);
            }
        }
        dirs.sort();
        dirs.dedup();
        dirs
    }

    pub(super) fn resources_snapshot(&self) -> Vec<ResourceEntry> {
        self.resources
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(super) fn ensure_arkts_sidecar(&self) -> bool {
        let mut guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if guard.arkts.is_some() {
            return true;
        }
        if guard.arkts_starting || guard.arkts_probed {
            return false;
        }
        let Some(root) = self
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return false;
        };
        guard.arkts_starting = true;
        guard.arkts_generation = guard.arkts_generation.wrapping_add(1);
        let generation = guard.arkts_generation;
        let tc = self
            .toolchain
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let docs = Arc::clone(&self.docs);
        let sidecars = Arc::clone(&self.sidecars);
        drop(guard);

        let spawn_result = thread::Builder::new()
            .name("arkts-lsp-start".to_owned())
            .spawn(move || {
                let init_options = build_arkts_init_options(&tc);
                let mut client = match LspClient::start_embedded_arkts(&root, init_options.clone())
                {
                    Ok(client) => Some(client),
                    Err(err) => {
                        log::warn!("Failed to start embedded arkts-lsp: {err}");
                        None
                    }
                };
                if client.is_none() {
                    if let Some((bin, args)) = jsonrpc::find_arkts_sidecar_binary(&root, &tc) {
                        match LspClient::start_with_options(
                            "arkts-language-server",
                            &bin,
                            &args,
                            &root,
                            Some(init_options),
                        ) {
                            Ok(c) => client = Some(c),
                            Err(err) => {
                                log::warn!("Failed to start @arkts/language-server: {err}")
                            }
                        }
                    }
                }
                let mut guard = sidecars.lock().unwrap_or_else(|e| e.into_inner());
                if guard.arkts_generation != generation {
                    guard.arkts_starting = false;
                    drop(guard);
                    if let Some(client) = client {
                        client.shutdown();
                    }
                    return;
                }
                guard.arkts_starting = false;
                guard.arkts_probed = true;
                let Some(client) = client else {
                    return;
                };
                let docs_snapshot: Vec<(PathBuf, LanguageId, String)> = docs
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .map(|(path, doc)| (path.clone(), doc.language, doc.content.clone()))
                    .collect();
                for (path, language, content) in docs_snapshot {
                    let _ = client.did_open(&path, language, &content);
                }
                guard.arkts = Some(client);
            });
        if let Err(err) = spawn_result {
            log::warn!("Failed to spawn arkts-lsp starter thread: {err}");
            let mut guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            if guard.arkts_generation == generation {
                guard.arkts_starting = false;
                guard.arkts_probed = true;
            }
            return false;
        }
        false
    }

    pub fn arkts_sidecar_ready(&self) -> bool {
        self.sidecars
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .arkts
            .is_some()
    }

    pub(super) fn ensure_clangd_sidecar(&self) {
        let mut guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if guard.clangd.is_some() || guard.clangd_probed {
            return;
        }
        guard.clangd_probed = true;
        let root = self
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let tc = self
            .toolchain
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some((bin, args)) = jsonrpc::find_clangd_binary(&tc) {
            match LspClient::start("clangd", &bin, &args, &root) {
                Ok(client) => guard.clangd = Some(client),
                Err(err) => log::warn!("Failed to start clangd: {err}"),
            }
        }
    }
}


fn has_ets_loader(path: &Path) -> bool {
    path.join("ets")
        .join("build-tools")
        .join("ets-loader")
        .is_dir()
        || path.join("build-tools").join("ets-loader").is_dir()
}

fn resolve_sdk_path(raw: &str) -> Option<PathBuf> {
    let path = PathBuf::from(raw.trim());
    if !path.is_dir() {
        return None;
    }
    if path.file_name().is_some_and(|n| n == "ets") {
        if has_ets_loader(&path) || path.parent().is_some_and(has_ets_loader) {
            return Some(path);
        }
    }
    if has_ets_loader(&path) {
        return Some(path);
    }
    let candidates = [
        path.join("default").join("openharmony"),
        path.join("default").join("openharmony").join("ets"),
        path.join("openharmony"),
        path.join("openharmony").join("ets"),
    ];
    candidates.into_iter().find(|candidate| has_ets_loader(candidate))
}

fn resolve_hms_path(sdk_path: &Path) -> Option<PathBuf> {
    let candidates = [
        sdk_path.parent().map(|p| p.join("hms")),
        sdk_path
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("hms")),
        Some(sdk_path.join("hms")),
        Some(sdk_path.join("default").join("hms")),
        sdk_path
            .parent()
            .map(|p| p.join("default").join("hms")),
    ];
    candidates.into_iter().flatten().find(|candidate| {
        let ets = if candidate.file_name().is_some_and(|n| n == "ets") {
            candidate.clone()
        } else {
            candidate.join("ets")
        };
        ets.is_dir()
    })
}

fn build_arkts_init_options(toolchain: &ToolchainSettings) -> Value {
    let mut options = json!({});
    let Some(raw) = toolchain
        .sdk_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return options;
    };
    let Some(sdk) = resolve_sdk_path(raw) else {
        log::warn!(
            "Configured SDK path '{}' does not look like a HarmonyOS/OpenHarmony SDK with ets-loader; starting embedded arkts-lsp without SDK declarations",
            raw
        );
        return options;
    };
    options["ets"]["sdkPath"] = json!(sdk.to_string_lossy());
    if let Some(hms) = resolve_hms_path(&sdk) {
        options["ets"]["hmsPath"] = json!(hms.to_string_lossy());
    }
    options
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn maps_toolchain_sdk_and_hms_paths_for_arkts_lsp() {
        let base = std::env::temp_dir().join(format!(
            "open_deveco_sdk_map_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let sdk = base.join("sdk");
        fs::create_dir_all(sdk.join("default/openharmony/ets/build-tools/ets-loader")).unwrap();
        fs::create_dir_all(sdk.join("default/hms/ets/api")).unwrap();
        let tc = ToolchainSettings {
            sdk_path: Some(sdk.display().to_string()),
            ..ToolchainSettings::default()
        };
        let options = build_arkts_init_options(&tc);
        let sdk_opt = options
            .pointer("/ets/sdkPath")
            .and_then(Value::as_str)
            .unwrap_or("");
        assert!(
            sdk_opt.ends_with("default/openharmony"),
            "unexpected sdkPath option: {options}"
        );
        let hms_opt = options
            .pointer("/ets/hmsPath")
            .and_then(Value::as_str)
            .unwrap_or("");
        assert!(
            hms_opt.ends_with("default/hms"),
            "unexpected hmsPath option: {options}"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn skips_sdk_options_for_missing_or_invalid_sdk_path() {
        let options = build_arkts_init_options(&ToolchainSettings {
            sdk_path: Some("/definitely/not/a/sdk".to_owned()),
            ..ToolchainSettings::default()
        });
        assert!(options.pointer("/ets/sdkPath").is_none());
        let empty = build_arkts_init_options(&ToolchainSettings::default());
        assert!(empty.pointer("/ets/sdkPath").is_none());
    }
}
