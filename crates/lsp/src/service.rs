use std::path::Path;

use open_deveco_core::{
    CodeAction, CompletionItem, CoreError, CoreResult, Diagnostic, FoldingRange, HoverInfo,
    InlayHint, LanguageId, LocationLink, LspService, ResourceEntry, SignatureHelp, TextPosition,
    TextRange, ToolchainSettings, WorkspaceEdit, WorkspaceSymbol,
};

use crate::json5_validator;
use crate::manager::LspManager;
use crate::oxc_engine;
use crate::registry::{Adapter, Method, Source};

impl LspService for LspManager {
    fn name(&self) -> &'static str {
        "lsp-manager(oxc+json5+sidecar)"
    }

    fn configure_workspace(&self, workspace_root: &Path, toolchain: &ToolchainSettings) {
        self.configure_backends(Some(workspace_root), toolchain);
    }

    fn prepare_native(&self, root: &Path, languages: &[LanguageId], reload_cpp: bool) {
        self.prepare_backends(root, languages, reload_cpp);
    }

    fn open_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        self.sync_document(path, language, content);
        Ok(())
    }

    fn change_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        self.sync_document(path, language, content);
        Ok(())
    }

    fn close_document(&self, path: &Path) -> CoreResult<()> {
        self.remove_document(path);
        Ok(())
    }

    fn format_document(&self, path: &Path, content: &str) -> CoreResult<String> {
        self.format_buffer(path, content, true)
    }

    fn format_snapshot(&self, path: &Path, content: &str) -> CoreResult<String> {
        self.format_buffer(path, content, false)
    }

    fn document_highlight(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<Vec<open_deveco_core::DocumentHighlight>> {
        let route = self.dispatch(path, content);
        let native = |c: &crate::jsonrpc::LspClient| c.highlights(path, pos, cancel);
        let found = route.first(Method::DocumentHighlight, native, |d| {
            d.sidecar("documentHighlight", native)
        })?;
        Ok(found.unwrap_or_else(|| {
            if route.script() && !cancel.load(std::sync::atomic::Ordering::Acquire) {
                oxc_engine::vision::highlights(path, route.kind, content, pos)
            } else {
                vec![]
            }
        }))
    }

    fn linked_editing_ranges(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::LinkedEditingRanges> {
        let native = |c: &crate::jsonrpc::LspClient| c.linked(path, content, pos, cancel);
        Ok(self
            .dispatch(path, content)
            .first(Method::LinkedEditingRange, native, |d| {
                d.sidecar("linkedEditingRange", native)
            })?
            .unwrap_or_default())
    }

    fn code_lenses(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::CodeLens>> {
        let route = self.dispatch(path, content);
        let native = |c: &crate::jsonrpc::LspClient| c.lenses(path);
        Ok(route
            .first(Method::CodeLens, native, |d| d.sidecar("codeLens", native))?
            .unwrap_or_else(|| {
                if route.script() {
                    oxc_engine::vision::lenses(path, route.kind, content)
                } else {
                    vec![]
                }
            }))
    }

    fn organize_imports(&self, path: &Path, content: &str) -> CoreResult<String> {
        let route = self.dispatch(path, content);
        let native = |c: &crate::jsonrpc::LspClient| c.organize(path, content);
        if let Some(result) = route.first(Method::CodeAction, native, |d| {
            d.sidecar("codeAction", native)
        })? {
            return Ok(result);
        }
        if route.script() {
            oxc_engine::vision::organize(path, route.kind, content)
        } else {
            Ok(content.to_owned())
        }
    }

    fn lint_workspace(&self, root: &Path) -> CoreResult<Vec<Diagnostic>> {
        self.inspect_scripts(root)
    }

    fn fix_document(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::TextEdit>> {
        self.script_fixes(path, content)
    }

    fn lint_document(&self, path: &Path, content: &str) -> CoreResult<Vec<Diagnostic>> {
        let route = self.dispatch(path, content);
        let policy = route.script().then(|| self.policy_for(path)).transpose()?;
        let authoritative = std::cell::Cell::new(false);
        route.merge(
            Method::Diagnostics,
            |adapter, client| {
                if adapter == Adapter::Linter && policy.as_ref().is_some_and(|p| p.configured) {
                    return Ok(Vec::new());
                }
                let report = client.document_diagnostics(path);
                // An empty report from the full typechecker is authoritative.
                // Separate lint rules still run on top of that report.
                if report.is_some() && adapter == Adapter::Arkts {
                    authoritative.set(true);
                }
                Ok(report.unwrap_or_default())
            },
            |d| d.diagnostics(),
            |_| match route.kind {
                LanguageId::Json5 => json5_validator::lint_with_plugins(
                    path,
                    content,
                    &self.resources_snapshot(),
                    self.workspace_root_snapshot().as_deref(),
                    self.sdk_root_snapshot().as_deref(),
                    &route.registry.catalog.extensions,
                ),
                kind => policy
                    .as_ref()
                    .map(|p| {
                        oxc_engine::lint::inspect(path, kind, content, p, !authoritative.get())
                            .diagnostics
                    })
                    .unwrap_or_default(),
            },
            |d| {
                // Oxk reports this rule with an ESLint namespace and a different
                // message. Prefer the server diagnostic at the same UTF-16 start.
                if matches!(
                    d.code.as_deref(),
                    Some("eslint(no-debugger)" | "no-debugger")
                ) && let Some(range) = d.range
                {
                    return (
                        range.start.line + 1,
                        range.start.column + 1,
                        "no-debugger".into(),
                    );
                }
                (d.line, d.column, d.message.clone())
            },
        )
    }

    fn complete(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<CompletionItem>> {
        let route = self.dispatch(path, content);
        let docs = self.open_docs_snapshot();
        let sdk_ets_dirs = self.sdk_ets_dirs();
        let sidecar_items = std::cell::RefCell::new(Vec::<CompletionItem>::new());
        let mut import_refined: Option<Vec<CompletionItem>> = None;
        let result = route.merge(
            Method::Completion,
            |_, c| {
                let items = c.complete(path, pos)?;
                *sidecar_items.borrow_mut() = items.clone();
                Ok(items)
            },
            |d| d.complete(pos),
            |native| match route.kind {
                _ if native => vec![],
                LanguageId::Json5 => json5_validator::complete_json5_with(
                    path,
                    content,
                    pos,
                    &self.resources_snapshot(),
                    self.sdk_root_snapshot().as_deref(),
                ),
                _ if route.script() => {
                    let sidecar = sidecar_items.borrow();
                    if let Some(items) = oxc_engine::refine_import_completions(
                        path,
                        content,
                        pos,
                        &docs,
                        Some(&sidecar),
                        &sdk_ets_dirs,
                    ) {
                        import_refined = Some(items);
                        vec![]
                    } else if !sidecar.is_empty() {
                        sidecar.clone()
                    } else {
                        oxc_engine::complete_arkts(
                            path,
                            content,
                            pos,
                            &docs,
                            &self.resources_snapshot(),
                        )
                    }
                }
                _ => vec![],
            },
            |item| item.label.clone(),
        )?;
        if let Some(items) = import_refined {
            return Ok(items);
        }
        Ok(result)
    }

    fn hover(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<HoverInfo>> {
        let route = self.dispatch(path, content);
        let result = route.first(Method::Hover, |c| c.hover(path, pos), |d| d.hover(pos))?;
        if result.is_none() && route.kind == LanguageId::Json5 && route.local_enabled() {
            return Ok(json5_validator::hover_json5(
                path,
                content,
                pos,
                &self.resources_snapshot(),
                self.sdk_root_snapshot().as_deref(),
            ));
        }
        if result.is_none() && route.script() {
            return Ok(oxc_engine::hover_arkts(
                path,
                content,
                pos,
                &self.open_docs_snapshot(),
                &self.resources_snapshot(),
            ));
        }
        Ok(result)
    }

    fn goto_definition(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<LocationLink>> {
        let route = self.dispatch(path, content);
        let result = route.first(
            Method::Definition,
            |c| c.goto_definition(path, pos),
            |d| d.goto_definition(pos),
        )?;
        if result.is_none() && route.script() {
            return Ok(oxc_engine::goto_definition_local(
                path,
                content,
                pos,
                &self.open_docs_snapshot(),
                &self.resources_snapshot(),
            ));
        }
        Ok(result)
    }

    fn implementations(
        &self,
        path: &Path,
        text: &str,
        position: TextPosition,
    ) -> CoreResult<Vec<LocationLink>> {
        let route = self.dispatch(path, text);
        let native = |client: &crate::jsonrpc::LspClient| client.implementations(path, position);
        route.merge(
            Method::Implementation,
            |_, client| native(client).map(Option::unwrap_or_default),
            |doc| {
                doc.sidecar("implementation", native)
                    .map(Option::unwrap_or_default)
            },
            |_| Vec::new(),
            |link| (link.file.clone(), link.range),
        )
    }

    fn references(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        include_declaration: bool,
    ) -> CoreResult<Vec<LocationLink>> {
        let route = self.dispatch(path, content);
        route.merge(
            Method::References,
            |_, c| c.references(path, pos, include_declaration),
            |d| d.references(pos, include_declaration),
            |native| {
                if !native && route.script() {
                    oxc_engine::references_local(
                        path,
                        content,
                        pos,
                        include_declaration,
                        &self.open_docs_snapshot(),
                    )
                } else {
                    vec![]
                }
            },
            |v| {
                (
                    v.file.clone(),
                    v.range.start.line,
                    v.range.start.column,
                    v.range.end.line,
                    v.range.end.column,
                )
            },
        )
    }

    fn rename(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        new_name: &str,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        let route = self.dispatch(path, content);
        let result = route.first(
            Method::Rename,
            |c| c.rename(path, pos, new_name),
            |d| d.rename(pos, new_name),
        )?;
        if result.is_none() && route.script() {
            return oxc_engine::rename_local(
                path,
                content,
                pos,
                new_name,
                &self.open_docs_snapshot(),
            );
        }
        Ok(result)
    }

    fn code_actions(
        &self,
        path: &Path,
        content: &str,
        range: TextRange,
    ) -> CoreResult<Vec<CodeAction>> {
        let route = self.dispatch(path, content);
        let policy = route.script().then(|| self.policy_for(path)).transpose()?;
        route.merge(
            Method::CodeAction,
            |adapter, c| {
                if adapter == Adapter::Linter && policy.as_ref().is_some_and(|p| p.configured) {
                    return Ok(Vec::new());
                }
                c.code_actions(path, range)
            },
            |d| d.code_actions(range),
            |_| {
                if let Some(policy) = policy.as_deref() {
                    oxc_engine::configured_actions(
                        path,
                        route.kind,
                        content,
                        range,
                        &self.open_docs_snapshot(),
                        policy,
                    )
                } else {
                    vec![]
                }
            },
            |action| (action.title.clone(), action.kind.clone()),
        )
    }

    fn signature_help(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<SignatureHelp>> {
        let route = self.dispatch(path, content);
        let result = route.first(
            Method::SignatureHelp,
            |c| c.signature_help(path, pos),
            |d| d.signature_help(pos),
        )?;
        if result.is_none() && route.script() {
            return Ok(oxc_engine::signature_help_local(
                path,
                content,
                pos,
                &self.open_docs_snapshot(),
            ));
        }
        Ok(result)
    }

    fn inlay_hints(
        &self,
        path: &Path,
        content: &str,
        range: TextRange,
    ) -> CoreResult<Vec<InlayHint>> {
        let route = self.dispatch(path, content);
        route.merge(
            Method::InlayHint,
            |_, c| c.inlay_hints(path, range),
            |d| d.inlay_hints(range),
            |native| {
                if !native && route.script() {
                    oxc_engine::inlay_hints_local(path, content, range)
                } else {
                    vec![]
                }
            },
            |hint| (hint.position.line, hint.position.column, hint.label.clone()),
        )
    }

    fn folding_ranges(&self, path: &Path, content: &str) -> CoreResult<Vec<FoldingRange>> {
        let route = self.dispatch(path, content);
        route.merge(
            Method::FoldingRange,
            |_, c| c.folding_ranges(path),
            |d| d.folding_ranges(),
            |native| {
                if !native && (route.script() || route.kind == LanguageId::Json5) {
                    oxc_engine::folding_ranges_arkts(content)
                } else {
                    vec![]
                }
            },
            |fold| (fold.start_line, fold.end_line),
        )
    }

    fn set_workspace_files(&self, root: &Path, paths: Vec<std::path::PathBuf>) {
        self.replace_workspace_files(root, paths);
    }

    fn index_workspace(&self) -> CoreResult<usize> {
        self.index_plugin_files()
    }

    fn refactor(
        &self,
        path: &Path,
        content: &str,
        provider: &str,
        range: TextRange,
        parameter: &str,
    ) -> CoreResult<WorkspaceEdit> {
        self.plan_refactoring(path, content, provider, range, parameter)
    }

    fn validate_workspace_edit(&self, edit: &WorkspaceEdit) -> CoreResult<()> {
        if let Some(snapshot) = &edit.snapshot {
            self.validate_plugin_snapshot(snapshot)?;
            if edit
                .file_edits
                .iter()
                .any(|item| !snapshot.documents.contains_key(&item.file))
            {
                return Err(CoreError::InvalidInput(
                    "edit exceeds the granted document set".into(),
                ));
            }
        }
        Ok(())
    }

    fn document_symbols(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
        let route = self.dispatch(path, content);
        let mut index = Vec::new();
        let outline = route.merge(
            Method::DocumentSymbol,
            |_, c| crate::plugin::decode_outline(path, content, &c.document_symbols(path)?),
            |d| {
                let symbols = d.read_symbols()?;
                index.extend(symbols.index);
                Ok(symbols.outline)
            },
            |_| vec![],
            |symbol| (symbol.name.clone(), symbol.line, symbol.depth),
        )?;
        // Publish the union in a single write. A pending query must not
        // overwrite a newer document's index after a change or close.
        if let Some(doc) = self
            .docs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(path)
            && doc.content == content
        {
            doc.plugin_symbols = Some((route.registry.catalog.generation, index));
        }
        Ok(outline)
    }

    fn workspace_symbols(&self, query: &str) -> CoreResult<Vec<WorkspaceSymbol>> {
        let registry = self.registry();
        let mut symbols = Vec::new();
        let mut fallback = false;
        // A successful exclusive provider shadows only its own files. A
        // TypeScript extension must never hide unrelated C++ search results.
        let mut claimed = std::collections::HashSet::new();
        for binding in &registry.workspace {
            let result = match binding.source {
                Source::Native(adapter) => {
                    if adapter == Adapter::Arkts {
                        fallback = true;
                    }
                    let Some(client) = self.client(adapter, None) else {
                        continue;
                    };
                    client.workspace_symbols(query)
                }
                Source::Extension(index) => self.server_symbols(&registry, index, query),
            };
            match result {
                Ok(mut items) => {
                    if !items.is_empty() && binding.source == Source::Native(Adapter::Arkts) {
                        fallback = false;
                    }
                    items.retain(|item| !claimed.contains(&item.file));
                    if binding.exclusive {
                        claimed.extend(items.iter().map(|item| item.file.clone()));
                    }
                    symbols.extend(items);
                }
                Err(err) => log::debug!("Workspace symbol provider failed: {err}"),
            }
        }
        if self.registry().catalog.generation != registry.catalog.generation {
            return Err(CoreError::InvalidInput("language providers changed".into()));
        }
        symbols.extend(
            self.indexed_plugin_symbols(query)
                .into_iter()
                .filter(|item| !claimed.contains(&item.file)),
        );
        if fallback {
            symbols.extend(
                oxc_engine::workspace_symbols_local(query, &self.open_docs_snapshot())
                    .into_iter()
                    .filter(|item| !claimed.contains(&item.file)),
            );
        }
        let mut seen = std::collections::HashSet::new();
        symbols.retain(|s| {
            seen.insert((
                s.file.clone(),
                s.name.clone(),
                s.range.start.line,
                s.range.start.column,
            ))
        });
        Ok(symbols)
    }

    fn update_resource_index(&self, entries: Vec<ResourceEntry>) {
        log::info!("Updated LSP resource index: {} entries", entries.len());
        *self.resources.write().unwrap_or_else(|e| e.into_inner()) = entries;
    }

    fn shutdown(&self) -> CoreResult<()> {
        self.configure_backends(None, &ToolchainSettings::default());
        Ok(())
    }
}

impl LspManager {
    fn format_buffer(&self, path: &Path, content: &str, synchronized: bool) -> CoreResult<String> {
        let route = self.dispatch(path, content);
        if route.local_enabled()
            && let Some(tool) = self.toolchains.get(&route.kind)
        {
            let settings = self
                .sidecars
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .settings
                .clone();
            match tool.format_file(path, content, &settings) {
                Err(CoreError::NotImplemented(_)) => {} // Try an enabled LSP provider.
                result => return result,
            }
        }
        if route.script()
            && let Some(options) = self.policy_for(path)?.format(route.kind)?
        {
            return oxc_engine::format_with_options(path, route.kind, content, options);
        }
        if synchronized
            && let Some(result) = route.first(
                Method::Format,
                |c| c.format(path, content, 4),
                |d| d.format(),
            )?
        {
            return Ok(result);
        }
        if !route.local_enabled() {
            return Ok(content.to_owned());
        }
        match route.kind {
            LanguageId::Plugin | LanguageId::PlainText => Ok(content.to_owned()),
            LanguageId::Json5 => json5_validator::format_json5(content),
            LanguageId::Rust | LanguageId::Cpp | LanguageId::Cangjie => {
                Err(CoreError::NotImplemented(
                    "install rustfmt, clang-format or cjfmt for this language",
                ))
            }
            language => oxc_engine::format_source_code(path, language, content),
        }
    }
}
