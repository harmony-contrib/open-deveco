use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use open_deveco_core::{LanguageId, ResourceEntry, ToolchainSettings};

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
    pub(super) clangd_probed: bool,
}

/// 多语言 LSP 管理器。
#[derive(Default)]
pub struct LspManager {
    pub(super) workspace_root: RwLock<Option<PathBuf>>,
    pub(super) toolchain: RwLock<ToolchainSettings>,
    pub(super) docs: RwLock<HashMap<PathBuf, OpenDoc>>,
    pub(super) sidecars: Mutex<Sidecars>,
    pub(super) resources: RwLock<Vec<ResourceEntry>>,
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

    pub(super) fn resources_snapshot(&self) -> Vec<ResourceEntry> {
        self.resources
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(super) fn ensure_arkts_sidecar(&self) {
        let mut guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if guard.arkts.is_some() || guard.arkts_probed {
            return;
        }
        guard.arkts_probed = true;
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
        if let Some((bin, args)) = jsonrpc::find_arkts_sidecar_binary(&root, &tc) {
            match LspClient::start("arkts-language-server", &bin, &args, &root) {
                Ok(client) => guard.arkts = Some(client),
                Err(err) => log::warn!("Failed to start @arkts/language-server: {err}"),
            }
        }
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
