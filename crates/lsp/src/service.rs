use std::path::Path;

use open_deveco_core::{
    CompletionItem, CoreError, CoreResult, Diagnostic, HoverInfo, LanguageId, LocationLink,
    LspService, TextPosition, ToolchainSettings,
};

use crate::json5_validator;
use crate::manager::{LspManager, OpenDoc};
use crate::oxc_engine;

impl LspService for LspManager {
    fn name(&self) -> &'static str {
        "lsp-manager(oxc+json5+sidecar)"
    }

    fn configure_workspace(&self, workspace_root: &Path, toolchain: &ToolchainSettings) {
        *self.workspace_root.write().unwrap_or_else(|e| e.into_inner()) =
            Some(workspace_root.to_path_buf());
        *self.toolchain.write().unwrap_or_else(|e| e.into_inner()) = toolchain.clone();
        let mut guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = guard.arkts.take() {
            old.shutdown();
        }
        if let Some(old) = guard.clangd.take() {
            old.shutdown();
        }
        guard.arkts_probed = false;
        guard.clangd_probed = false;
        log::info!(
            "Configured LSP workspace at {}",
            workspace_root.display()
        );
    }

    fn open_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        log::info!("LSP open_document ({language:?}): {}", path.display());
        self.docs.write().unwrap_or_else(|e| e.into_inner()).insert(
            path.to_path_buf(),
            OpenDoc {
                language,
                content: content.to_owned(),
                version: 1,
            },
        );

        match language {
            LanguageId::ArkTs | LanguageId::TypeScript => {
                self.ensure_arkts_sidecar();
                if let Some(client) = self
                    .sidecars
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .arkts
                    .as_ref()
                {
                    let _ = client.did_open(path, language, content);
                }
            }
            LanguageId::Cpp => {
                self.ensure_clangd_sidecar();
                if let Some(client) = self
                    .sidecars
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clangd
                    .as_ref()
                {
                    let _ = client.did_open(path, language, content);
                }
            }
            LanguageId::Json5 | LanguageId::Cangjie | LanguageId::Rust => {}
        }
        Ok(())
    }

    fn change_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        let next_ver = {
            let mut docs = self.docs.write().unwrap_or_else(|e| e.into_inner());
            let entry = docs.entry(path.to_path_buf()).or_insert_with(|| OpenDoc {
                language,
                content: String::new(),
                version: 0,
            });
            entry.language = language;
            entry.content = content.to_owned();
            entry.version += 1;
            entry.version
        };

        let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        match language {
            LanguageId::ArkTs | LanguageId::TypeScript => {
                if let Some(c) = guard.arkts.as_ref() {
                    let _ = c.did_change(path, next_ver, content);
                }
            }
            LanguageId::Cpp => {
                if let Some(c) = guard.clangd.as_ref() {
                    let _ = c.did_change(path, next_ver, content);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn close_document(&self, path: &Path) -> CoreResult<()> {
        let removed = self
            .docs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(path);
        if let Some(doc) = removed {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            match doc.language {
                LanguageId::ArkTs | LanguageId::TypeScript => {
                    if let Some(c) = guard.arkts.as_ref() {
                        let _ = c.did_close(path);
                    }
                }
                LanguageId::Cpp => {
                    if let Some(c) = guard.clangd.as_ref() {
                        let _ = c.did_close(path);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn format_document(&self, path: &Path, content: &str) -> CoreResult<String> {
        let lang = self.infer_language(path);
        log::info!("LSP format_document ({lang:?}): {}", path.display());
        match lang {
            LanguageId::Json5 => json5_validator::format_json5(content),
            LanguageId::ArkTs
            | LanguageId::TypeScript
            | LanguageId::Cpp
            | LanguageId::Cangjie
            | LanguageId::Rust => {
                oxc_engine::format_source_code(lang, content)
            }
        }
    }

    fn lint_document(&self, path: &Path, content: &str) -> CoreResult<Vec<Diagnostic>> {
        let lang = self.infer_language(path);
        let mut diags = match lang {
            LanguageId::ArkTs | LanguageId::TypeScript => {
                oxc_engine::lint_arkts_or_ts(path, lang, content)
            }
            LanguageId::Json5 => json5_validator::lint_json5(path, content),
            LanguageId::Cpp => {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .clangd
                    .as_ref()
                    .map(|c| c.diagnostics_for(path))
                    .unwrap_or_default()
            }
            LanguageId::Cangjie | LanguageId::Rust => Vec::new(),
        };

        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = guard.arkts.as_ref() {
                for sd in c.diagnostics_for(path) {
                    if !diags.iter().any(|d| d.line == sd.line && d.message == sd.message) {
                        diags.push(sd);
                    }
                }
            }
        }

        Ok(diags)
    }

    fn complete(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<CompletionItem>> {
        let lang = self.infer_language(path);
        match lang {
            LanguageId::Json5 => Ok(json5_validator::complete_json5(path, content, pos)),
            LanguageId::ArkTs | LanguageId::TypeScript => {
                let sidecar_items = {
                    let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                    guard
                        .arkts
                        .as_ref()
                        .and_then(|c| c.complete(path, pos).ok())
                        .unwrap_or_default()
                };
                if !sidecar_items.is_empty() {
                    return Ok(sidecar_items);
                }
                let docs = self.open_docs_snapshot();
                Ok(oxc_engine::complete_arkts(path, content, pos, &docs))
            }
            LanguageId::Cpp => {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                Ok(guard
                    .clangd
                    .as_ref()
                    .and_then(|c| c.complete(path, pos).ok())
                    .unwrap_or_default())
            }
            LanguageId::Cangjie | LanguageId::Rust => Ok(Vec::new()),
        }
    }

    fn hover(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<HoverInfo>> {
        let lang = self.infer_language(path);
        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            let sidecar_hover = {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .arkts
                    .as_ref()
                    .and_then(|c| c.hover(path, pos).ok())
                    .flatten()
            };
            if sidecar_hover.is_some() {
                return Ok(sidecar_hover);
            }
            let docs = self.open_docs_snapshot();
            return Ok(oxc_engine::hover_arkts(path, content, pos, &docs));
        }
        if lang == LanguageId::Cpp {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard
                .clangd
                .as_ref()
                .and_then(|c| c.hover(path, pos).ok())
                .flatten());
        }
        Ok(None)
    }

    fn goto_definition(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<LocationLink>> {
        let lang = self.infer_language(path);
        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            let sidecar_def = {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .arkts
                    .as_ref()
                    .and_then(|c| c.goto_definition(path, pos).ok())
                    .flatten()
            };
            if sidecar_def.is_some() {
                return Ok(sidecar_def);
            }
            let docs = self.open_docs_snapshot();
            return Ok(oxc_engine::goto_definition_local(path, content, pos, &docs));
        }
        if lang == LanguageId::Cpp {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard
                .clangd
                .as_ref()
                .and_then(|c| c.goto_definition(path, pos).ok())
                .flatten());
        }
        Err(CoreError::NotImplemented("goto_definition for language"))
    }

    fn shutdown(&self) -> CoreResult<()> {
        let mut guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = guard.arkts.take() {
            c.shutdown();
        }
        if let Some(c) = guard.clangd.take() {
            c.shutdown();
        }
        Ok(())
    }
}
