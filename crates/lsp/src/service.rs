use std::path::Path;

use open_deveco_core::{
    CodeAction, CompletionItem, CoreError, CoreResult, Diagnostic, FoldingRange, HoverInfo,
    InlayHint, LanguageId, LocationLink, LspService, ResourceEntry, SignatureHelp, TextPosition,
    TextRange, ToolchainSettings, WorkspaceEdit, WorkspaceSymbol,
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
        guard.arkts_generation = guard.arkts_generation.wrapping_add(1);
        if let Some(old) = guard.arkts.take() {
            old.shutdown();
        }
        if let Some(old) = guard.clangd.take() {
            old.shutdown();
        }
        guard.arkts_probed = false;
        guard.arkts_starting = false;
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
                let ready = self.ensure_arkts_sidecar();
                if ready {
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
            self.ensure_arkts_sidecar();
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = guard.arkts.as_ref() {
                let mut sidecar_diags = c.diagnostics_for(path);
                if c.supports_pull_diagnostics() {
                    if let Ok(pulled) = c.pull_diagnostics(path) {
                        sidecar_diags.extend(pulled);
                    }
                }
                for sd in sidecar_diags {
                    if !diags.iter().any(|d| {
                        d.line == sd.line
                            && d.column == sd.column
                            && d.message == sd.message
                            && d.code == sd.code
                    }) {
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
                self.ensure_arkts_sidecar();
                let sidecar_items = {
                    let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                    guard
                        .arkts
                        .as_ref()
                        .and_then(|c| c.complete(path, pos).ok())
                        .unwrap_or_default()
                };
                let docs = self.open_docs_snapshot();
                let resources = self.resources_snapshot();
                let sdk_ets_dirs = self.sdk_ets_dirs();
                if let Some(items) = oxc_engine::refine_import_completions(
                    path,
                    content,
                    pos,
                    &docs,
                    Some(&sidecar_items),
                    &sdk_ets_dirs,
                ) {
                    return Ok(items);
                }
                if !sidecar_items.is_empty() {
                    return Ok(sidecar_items);
                }
                Ok(oxc_engine::complete_arkts(
                    path,
                    content,
                    pos,
                    &docs,
                    &resources,
                ))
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
            self.ensure_arkts_sidecar();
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
            let resources = self.resources_snapshot();
            return Ok(oxc_engine::hover_arkts(
                path, content, pos, &docs, &resources,
            ));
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
            self.ensure_arkts_sidecar();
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
            let resources = self.resources_snapshot();
            return Ok(oxc_engine::goto_definition_local(
                path, content, pos, &docs, &resources,
            ));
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

    fn references(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        include_declaration: bool,
    ) -> CoreResult<Vec<LocationLink>> {
        let lang = self.infer_language(path);
        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            self.ensure_arkts_sidecar();
            let sidecar = {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .arkts
                    .as_ref()
                    .and_then(|c| c.references(path, pos, include_declaration).ok())
            };
            if let Some(items) = sidecar
                && !items.is_empty()
            {
                return Ok(items);
            }
            let docs = self.open_docs_snapshot();
            return Ok(oxc_engine::references_local(
                path,
                content,
                pos,
                include_declaration,
                &docs,
            ));
        }
        if lang == LanguageId::Cpp {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard
                .clangd
                .as_ref()
                .and_then(|c| c.references(path, pos, include_declaration).ok())
                .unwrap_or_default());
        }
        Ok(Vec::new())
    }

    fn rename(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        new_name: &str,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        let lang = self.infer_language(path);
        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            self.ensure_arkts_sidecar();
            let sidecar = {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .arkts
                    .as_ref()
                    .and_then(|c| c.rename(path, pos, new_name).ok().flatten())
            };
            if sidecar.is_some() {
                return Ok(sidecar);
            }
            let docs = self.open_docs_snapshot();
            return oxc_engine::rename_local(path, content, pos, new_name, &docs);
        }
        if lang == LanguageId::Cpp {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard
                .clangd
                .as_ref()
                .and_then(|c| c.rename(path, pos, new_name).ok().flatten()));
        }
        Ok(None)
    }

    fn code_actions(
        &self,
        path: &Path,
        content: &str,
        range: TextRange,
    ) -> CoreResult<Vec<CodeAction>> {
        let lang = self.infer_language(path);
        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            self.ensure_arkts_sidecar();
            let sidecar = {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .arkts
                    .as_ref()
                    .and_then(|c| c.code_actions(path, range).ok())
            };
            if let Some(items) = sidecar
                && !items.is_empty()
            {
                return Ok(items);
            }
            let docs = self.open_docs_snapshot();
            return Ok(oxc_engine::code_actions_local(
                path, lang, content, range, &docs,
            ));
        }
        if lang == LanguageId::Cpp {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard
                .clangd
                .as_ref()
                .and_then(|c| c.code_actions(path, range).ok())
                .unwrap_or_default());
        }
        Ok(Vec::new())
    }

    fn signature_help(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<SignatureHelp>> {
        let lang = self.infer_language(path);
        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            self.ensure_arkts_sidecar();
            let sidecar = {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .arkts
                    .as_ref()
                    .and_then(|c| c.signature_help(path, pos).ok().flatten())
            };
            if sidecar.is_some() {
                return Ok(sidecar);
            }
            let docs = self.open_docs_snapshot();
            return Ok(oxc_engine::signature_help_local(
                path, content, pos, &docs,
            ));
        }
        if lang == LanguageId::Cpp {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard
                .clangd
                .as_ref()
                .and_then(|c| c.signature_help(path, pos).ok().flatten()));
        }
        Ok(None)
    }

    fn inlay_hints(
        &self,
        path: &Path,
        content: &str,
        range: TextRange,
    ) -> CoreResult<Vec<InlayHint>> {
        let lang = self.infer_language(path);
        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            self.ensure_arkts_sidecar();
            let sidecar = {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .arkts
                    .as_ref()
                    .and_then(|c| c.inlay_hints(path, range).ok())
            };
            if let Some(items) = sidecar
                && !items.is_empty()
            {
                return Ok(items);
            }
            return Ok(oxc_engine::inlay_hints_local(path, content, range));
        }
        if lang == LanguageId::Cpp {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard
                .clangd
                .as_ref()
                .and_then(|c| c.inlay_hints(path, range).ok())
                .unwrap_or_default());
        }
        Ok(Vec::new())
    }

    fn folding_ranges(&self, path: &Path, content: &str) -> CoreResult<Vec<FoldingRange>> {
        let lang = self.infer_language(path);
        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            self.ensure_arkts_sidecar();
            let sidecar = {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .arkts
                    .as_ref()
                    .and_then(|c| c.folding_ranges(path).ok())
                    .filter(|ranges| !ranges.is_empty())
            };
            if let Some(ranges) = sidecar {
                return Ok(ranges);
            }
            return Ok(oxc_engine::folding_ranges_arkts(content));
        }
        if lang == LanguageId::Json5 {
            return Ok(oxc_engine::folding_ranges_arkts(content));
        }
        if lang == LanguageId::Cpp {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard
                .clangd
                .as_ref()
                .and_then(|c| c.folding_ranges(path).ok())
                .unwrap_or_default());
        }
        Ok(Vec::new())
    }

    fn workspace_symbols(&self, query: &str) -> CoreResult<Vec<WorkspaceSymbol>> {
        self.ensure_arkts_sidecar();
        let sidecar = {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .arkts
                .as_ref()
                .and_then(|c| c.workspace_symbols(query).ok())
                .filter(|symbols| !symbols.is_empty())
        };
        if let Some(symbols) = sidecar {
            return Ok(symbols);
        }
        let docs = self.open_docs_snapshot();
        Ok(oxc_engine::workspace_symbols_local(query, &docs))
    }

    fn update_resource_index(&self, entries: Vec<ResourceEntry>) {
        log::info!("Updated LSP resource index: {} entries", entries.len());
        *self.resources.write().unwrap_or_else(|e| e.into_inner()) = entries;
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
