use std::path::{Path, PathBuf};

use open_deveco_core::{
    CodeAction, CompletionItem, CoreError, CoreResult, Diagnostic, DocumentationInfo, FoldingRange,
    HoverInfo, InlayHint, LanguageId, LocationLink, LspService, QuickDefinition, ReferenceUsage,
    RenameOptions, ResourceEntry, SignatureHelp, TextPosition, TextRange, ToolchainSettings,
    TypeInfo, WorkspaceEdit, WorkspaceSymbol,
};

use crate::interfaces::language as idl;
use crate::json5_validator;
use crate::manager::LspManager;
use crate::oxc_engine;
use crate::registry::{Adapter, Method, Source};

use crate::source::Target;
use open_deveco_core::{LanguageBuildReport, LanguageBuildRequest, source::*};

fn push_quick(out: &mut Vec<QuickDefinition>, item: QuickDefinition) {
    if !out.iter().any(|existing| {
        existing.file == item.file
            && existing.range.start == item.range.start
            && existing.range.end == item.range.end
    }) {
        out.push(item);
    }
}

impl LspService for LspManager {
    fn kit_metadata(&self, items: &mut open_deveco_core::kit::KitCatalog) {
        oxc_engine::kit::enrich(items, &self.api_catalog);
    }

    fn kit_code(
        &self,
        target: &open_deveco_core::kit::KitTarget,
        snippet: &open_deveco_core::kit::KitSnippet,
        plan: &mut open_deveco_core::kit::KitPlan,
    ) -> CoreResult<()> {
        oxc_engine::kit::append(target, snippet, plan)
    }

    fn preview_move(&self, from: &Path, to: &Path) -> CoreResult<SourcePlan> {
        self.move_plan(from, to)
    }
    fn refactor_options(
        &self,
        file: &Path,
        text: &str,
        range: TextRange,
        action: ArkAction,
    ) -> CoreResult<Vec<RefactorOption>> {
        self.source_options(file, text, range, action)
    }
    fn ark_refactor(
        &self,
        file: &Path,
        text: &str,
        range: TextRange,
        action: ArkAction,
        name: &str,
    ) -> CoreResult<SourcePlan> {
        self.extract_source(file, text, range, action, name)
    }
    fn create_resource(
        &self,
        file: &Path,
        text: &str,
        range: TextRange,
        spec: &open_deveco_core::source::ResourceSpec,
    ) -> CoreResult<SourcePlan> {
        self.extract_resource(file, text, range, spec)
    }
    fn postfix_expansion(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        custom: &[open_deveco_core::PostfixTemplate],
    ) -> CoreResult<Option<open_deveco_core::PostfixExpansion>> {
        if let Some(plugin_hit) = self.plugin_postfix_expansion(path, content, pos)? {
            return Ok(Some(plugin_hit));
        }
        if !crate::postfix::applies(path) {
            return Ok(None);
        }
        Ok(crate::postfix::expand(content, pos, custom))
    }
    fn live_template_catalog(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        custom: &[open_deveco_core::model::LiveTemplate],
    ) -> CoreResult<Vec<open_deveco_core::LiveTemplateItem>> {
        let mut items = crate::templates::live_template_catalog(path, content, pos, custom);
        items.extend(self.plugin_live_templates(path, content, pos)?);
        items.sort_by(|a, b| a.abbreviation.cmp(&b.abbreviation));
        items.dedup_by(|a, b| a.abbreviation == b.abbreviation && a.body == b.body);
        Ok(items)
    }
    fn expand_live_template(
        &self,
        template: &str,
        variables: &open_deveco_core::LiveTemplateVariables,
    ) -> CoreResult<open_deveco_core::ExpandedTemplate> {
        Ok(crate::templates::expand_template(template, variables))
    }
    fn expand_live_template_with_variables(
        &self,
        template: &str,
        variables: &open_deveco_core::LiveTemplateVariables,
        definitions: &[open_deveco_core::model::LiveTemplateVariable],
    ) -> CoreResult<open_deveco_core::ExpandedTemplate> {
        Ok(crate::templates::expand_template_with_variables(
            template,
            variables,
            &std::collections::BTreeMap::new(),
            definitions,
        ))
    }
    fn complete_statement(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<open_deveco_core::EditorTransform>> {
        if !crate::postfix::applies(path) {
            return Ok(None);
        }
        Ok(crate::statement::complete_statement(content, pos))
    }
    fn rearrange_entries(&self, path: &Path, content: &str) -> CoreResult<String> {
        crate::source::rearrange_entries(path, content)
    }
    fn goto_implementation(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<SymbolSite>> {
        self.navigate(path, text, pos, Target::Implementation)
    }
    fn goto_type_definition(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<SymbolSite>> {
        self.navigate(path, text, pos, Target::TypeDefinition)
    }
    fn goto_super_method(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<SymbolSite>> {
        self.navigate(path, text, pos, Target::Super)
    }
    fn prepare_type_hierarchy(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<SymbolSite>> {
        self.navigate(path, text, pos, Target::TypeRoot)
    }
    fn prepare_call_hierarchy(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<SymbolSite>> {
        self.navigate(path, text, pos, Target::CallRoot)
    }
    fn incoming_calls(&self, site: &SymbolSite) -> CoreResult<Vec<SymbolSite>> {
        self.hierarchy(site, Hierarchy::Callers)
    }
    fn outgoing_calls(&self, site: &SymbolSite) -> CoreResult<Vec<SymbolSite>> {
        self.hierarchy(site, Hierarchy::Callees)
    }
    fn type_hierarchy(&self, site: &SymbolSite, supertypes: bool) -> CoreResult<Vec<SymbolSite>> {
        self.hierarchy(
            site,
            if supertypes {
                Hierarchy::Supertypes
            } else {
                Hierarchy::Subtypes
            },
        )
    }
    fn api_reference(&self, query: &str) -> CoreResult<Vec<ApiEntry>> {
        self.sdk_reference(query)
    }
    fn api_reference_for(
        &self,
        query: &str,
        sdk: Option<&Path>,
        api: Option<u32>,
    ) -> CoreResult<Option<Vec<ApiEntry>>> {
        self.sdk_reference_for(query, sdk, api)
    }
    fn export_docs(
        &self,
        req: &DocExport,
        job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        crate::source::export(req, job)
    }

    fn cpp_language(&self) -> Option<&dyn open_deveco_core::cpp::CppLanguage> {
        Some(self)
    }
    fn name(&self) -> &'static str {
        "lsp-manager(oxc+json5+sidecar)"
    }

    fn set_workspace_product(&self, workspace_root: &Path, product: &str) {
        self.select_product(workspace_root, product);
    }

    fn configure_workspace(&self, workspace_root: &Path, toolchain: &ToolchainSettings) {
        // The SDK manager may replace components at the same location. Do
        // not wait for an in-flight index build on the UI thread.
        self.api_index_dirty
            .store(true, std::sync::atomic::Ordering::Release);
        self.configure_backends(Some(workspace_root), toolchain);
    }

    fn generate_interfaces(
        &self,
        file: &Path,
        job: &mut open_deveco_core::LanguageBuildRequest<'_>,
    ) -> CoreResult<open_deveco_core::LanguageBuildReport> {
        crate::interfaces::generate(file, job)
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
        self.invalidate_offline_index();
        Ok(())
    }

    fn did_save(&self, path: &Path, content: &str) -> CoreResult<()> {
        self.invalidate_offline_index();
        self.notify_saved(path, content)
    }

    fn did_change_watched_files(
        &self,
        changes: &[open_deveco_core::WatchedFileChange],
    ) -> CoreResult<()> {
        if changes.is_empty() {
            return Ok(());
        }
        self.invalidate_offline_index();
        self.notify_changed(changes)
    }

    fn resolve_completion(
        &self,
        path: &Path,
        content: &str,
        item: &CompletionItem,
    ) -> CoreResult<CompletionItem> {
        self.resolve_in_session(path, content, item)
    }

    fn semantic_tokens(
        &self,
        path: &Path,
        content: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<Vec<open_deveco_core::SemanticToken>> {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(Vec::new());
        }
        let Some(revision) = self.document_revision(path, content) else {
            return Ok(Vec::new());
        };
        let native = |client: &crate::jsonrpc::LspClient| {
            let tokens = client.semantic_tokens(path, content, cancel)?;
            Ok((!tokens.is_empty()).then_some(tokens))
        };
        let result = self
            .dispatch(path, content)
            .first(Method::SemanticTokens, native, |doc| {
                doc.sidecar("semanticTokens", native)
            })?;
        if self.document_revision(path, content) != Some(revision)
            || cancel.load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(Vec::new());
        }
        Ok(result.unwrap_or_default())
    }

    fn format_document(&self, path: &Path, content: &str) -> CoreResult<String> {
        self.format_buffer(path, content, true)
    }

    fn format_document_with_options(
        &self,
        path: &Path,
        content: &str,
        options: &open_deveco_core::EditorConfigOptions,
    ) -> CoreResult<String> {
        if matches!(
            LanguageId::builtin(path),
            Some(LanguageId::Hml | LanguageId::Css)
        ) {
            return self.format_with_style(path, content, options, Some(Default::default()), true);
        }
        let formatted = self.format_buffer(path, content, true)?;
        Ok(crate::spell::apply_editorconfig(&formatted, options))
    }

    fn spell_check_document(
        &self,
        path: &Path,
        content: &str,
        extra_words: &[String],
    ) -> CoreResult<Vec<Diagnostic>> {
        Ok(crate::spell::spell_check(path, content, extra_words))
    }

    fn format_snapshot(&self, path: &Path, content: &str) -> CoreResult<String> {
        self.format_buffer(path, content, false)
    }

    fn format_with_style(
        &self,
        path: &Path,
        content: &str,
        options: &open_deveco_core::EditorConfigOptions,
        style: Option<open_deveco_core::model::LanguageStyle>,
        synchronized: bool,
    ) -> CoreResult<String> {
        let Some(mut style) = style else {
            return if synchronized {
                self.format_document_with_options(path, content, options)
            } else {
                self.format_snapshot_with_options(path, content, options)
            };
        };
        if !style.valid() {
            return Err(CoreError::InvalidInput("invalid editor style".into()));
        }
        let (indent_width, spaces) = options.indentation(style.indent_width.into(), style.spaces);
        style.indent_width = indent_width.clamp(1, 16) as u8;
        style.spaces = spaces;
        style.tab_width = options.tab_width(style.tab_width.into()).clamp(1, 16) as u8;
        if let Some(width) = options.max_line_length.filter(|w| (1..=320).contains(w)) {
            style.line_width = width as u16;
        }
        let mut config = options.clone();
        config.indent_style = Some(if spaces {
            open_deveco_core::IndentStyle::Space
        } else {
            open_deveco_core::IndentStyle::Tab
        });
        config.indent_size = Some(style.indent_width.into());
        config.tab_width = Some(style.tab_width.into());
        let formatted = self.format_styled_buffer(path, content, synchronized, Some(style))?;
        if matches!(
            LanguageId::builtin(path),
            Some(LanguageId::Hml | LanguageId::Css)
        ) {
            // The structural formatter has already applied indentation. A second
            // line-based pass would rewrite text and multiline template literals.
            config.indent_style = None;
            if config.end_of_line.is_none() && content.contains("\r\n") {
                config.end_of_line = Some(open_deveco_core::EndOfLine::Crlf);
            }
        }
        Ok(crate::spell::apply_editorconfig(&formatted, &config))
    }

    fn format_snapshot_with_options(
        &self,
        path: &Path,
        content: &str,
        options: &open_deveco_core::EditorConfigOptions,
    ) -> CoreResult<String> {
        if matches!(
            LanguageId::builtin(path),
            Some(LanguageId::Hml | LanguageId::Css)
        ) {
            return self.format_with_style(path, content, options, Some(Default::default()), false);
        }
        let formatted = self.format_snapshot(path, content)?;
        Ok(crate::spell::apply_editorconfig(&formatted, options))
    }

    fn selection_ranges(
        &self,
        path: &Path,
        content: &str,
        position: TextPosition,
    ) -> CoreResult<Vec<TextRange>> {
        if let Some(dialect) = idl::dialect(self.infer_language(path)) {
            return Ok(idl::ranges(dialect, content, position));
        }
        crate::selection::ranges(path, content, position)
    }

    fn breadcrumbs(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::BreadcrumbSymbol>> {
        if let Some(dialect) = idl::dialect(self.infer_language(path)) {
            return Ok(idl::breadcrumbs(dialect, content));
        }
        crate::selection::breadcrumbs(path, content)
    }

    fn structure_symbols(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::StructureSymbol>> {
        if let Some(dialect) = idl::dialect(self.infer_language(path)) {
            return Ok(idl::symbols(dialect, content));
        }
        crate::selection::structure::symbols(path, content)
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

    fn gutter_tests(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::GutterTestMarker>> {
        crate::gutter::tests(self, path, content)
    }

    fn gutter_previews(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::GutterPreviewMarker>> {
        crate::gutter::previews(self, path, content)
    }

    fn gutter_navigation(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::GutterNavigationMarker>> {
        match LanguageId::builtin(path) {
            Some(LanguageId::ArkTs | LanguageId::TypeScript) => {
                crate::source::gutter::navigation(self, path, content)
            }
            Some(LanguageId::Cpp) => crate::cpp::gutter::navigation(self, path, content),
            _ => Ok(Vec::new()),
        }
    }

    fn code_lenses(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::CodeLens>> {
        let route = self.dispatch(path, content);
        let native = |c: &crate::jsonrpc::LspClient| c.lenses(path);
        if let Some(mut lenses) =
            route.first(Method::CodeLens, native, |d| d.sidecar("codeLens", native))?
        {
            if route.script() {
                oxc_engine::vision::align_remote_lenses(path, route.kind, content, &mut lenses);
            }
            return Ok(lenses);
        }
        Ok(if route.script() {
            oxc_engine::vision::lenses(path, route.kind, content)
        } else {
            Vec::new()
        })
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

    fn api_versions(&self) -> Vec<(u32, String)> {
        self.sdk_root_snapshot()
            .as_deref()
            .map(crate::migration::versions)
            .unwrap_or_default()
    }
    fn api_migration(
        &self,
        request: &open_deveco_core::ApiMigrationRequest,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::ApiMigrationReport> {
        self.scan_apis(request, cancel)
    }

    fn lint_workspace(&self, root: &Path) -> CoreResult<Vec<Diagnostic>> {
        self.inspect_selection(root, None, &[], None, &Default::default())
    }

    fn lint_workspace_with_progress(
        &self,
        root: &Path,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<Vec<Diagnostic>> {
        self.inspect_selection(root, None, &[], None, task)
    }

    fn lint_changes(
        &self,
        root: &Path,
        changes: &[open_deveco_core::LintChange],
    ) -> CoreResult<Vec<Diagnostic>> {
        self.inspect_selection(root, None, &[], Some(changes), &Default::default())
    }

    fn lint_changes_with_progress(
        &self,
        root: &Path,
        changes: &[open_deveco_core::LintChange],
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<Vec<Diagnostic>> {
        self.inspect_selection(root, None, &[], Some(changes), task)
    }
    fn lint_selection(
        &self,
        root: &Path,
        under: Option<&Path>,
        groups: &[String],
        changes: Option<&[open_deveco_core::LintChange]>,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<Vec<Diagnostic>> {
        self.inspect_selection(root, under, groups, changes, task)
    }

    fn fix_lint_findings(
        &self,
        path: &Path,
        content: &str,
        rows: &[Diagnostic],
    ) -> CoreResult<Vec<open_deveco_core::TextEdit>> {
        if rows.is_empty() || rows.iter().any(|d| d.file != path) {
            return Ok(Vec::new());
        }
        let mut fixes = if self.dispatch(path, content).kind == LanguageId::Cpp {
            crate::cpp::tidy_fixes(self, path, rows)
        } else if self.dispatch(path, content).script() {
            self.script_fixes(path, content, Some(rows))?
        } else {
            Vec::new()
        };
        if let Ok(plugin_fixes) = self.plugin_inspection_fixes(path, content, rows)
            && !plugin_fixes.is_empty()
        {
            fixes.extend(plugin_fixes);
            return Ok(fixes);
        }
        if !fixes.is_empty() {
            return Ok(fixes);
        }
        // Resource repairs may replace an entire JSON5 object. Never smuggle
        // a filtered-out diagnostic into an apparently partial repair.
        let current = self.lint_document(path, content)?;
        if current.is_empty() || current.iter().any(|row| !rows.contains(row)) {
            return Ok(Vec::new());
        }
        self.fix_document(path, content)
    }

    fn generate_lint_config(&self, root: &Path) -> CoreResult<std::path::PathBuf> {
        crate::inspection::generate(root)
    }
    fn load_lint_rules(&self, root: &Path) -> CoreResult<Vec<open_deveco_core::LintRuleInfo>> {
        let policy = self.lint_policy.load(root)?;
        Ok(policy.rules_info_with_plugins(&self.plugin_lint_rules()))
    }
    fn default_lint_rules(&self) -> CoreResult<Vec<open_deveco_core::LintRuleInfo>> {
        let policy = crate::oxc_engine::policy::Policy::default();
        Ok(policy.rules_info_with_plugins(&self.plugin_lint_rules()))
    }
    fn lint_rule_docs(&self) -> CoreResult<Vec<open_deveco_core::LintRuleDocumentation>> {
        Ok(crate::oxc_engine::rule_docs::rule_docs())
    }
    fn lint_rule_doc(
        &self,
        code: &str,
    ) -> CoreResult<Option<open_deveco_core::LintRuleDocumentation>> {
        Ok(crate::oxc_engine::rule_docs::rule_docs()
            .into_iter()
            .find(|doc| doc.matches_code(code)))
    }
    fn save_lint_rules(
        &self,
        root: &Path,
        rules: &[open_deveco_core::LintRuleInfo],
    ) -> CoreResult<std::path::PathBuf> {
        crate::oxc_engine::policy::save_rules(root, rules)
    }
    fn export_lint(
        &self,
        root: &Path,
        rows: &[Diagnostic],
        format: open_deveco_core::LintFormat,
    ) -> CoreResult<String> {
        crate::reports::export(root, rows, format)
    }
    fn import_sarif(&self, root: &Path, text: &str) -> CoreResult<Vec<Diagnostic>> {
        crate::reports::import(root, text)
    }
    fn code_scanner_status(&self) -> open_deveco_core::CodeScannerAvailability {
        crate::codescanner::status(self)
    }
    fn scan_code(
        &self,
        request: &open_deveco_core::CodeScanRequest,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::CodeScannerReport> {
        crate::codescanner::scan(self, request, cancel)
    }
    fn export_code_scan(
        &self,
        root: &Path,
        report: &open_deveco_core::CodeScannerReport,
        format: open_deveco_core::CodeScannerFormat,
    ) -> CoreResult<String> {
        crate::codescanner::render_report(root, report, format)
    }
    fn whitescan_available(&self) -> bool {
        true
    }
    fn scan_whitescan(
        &self,
        request: &open_deveco_core::WhiteScanRequest,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::WhiteScanReport> {
        crate::whitescan::scan(self, request, cancel)
    }

    fn fix_document(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::TextEdit>> {
        if path.ends_with("module.json5") {
            return Ok(json5_validator::permission_actions(
                path,
                content,
                self.sdk_root_snapshot().as_deref(),
                None,
            )
            .into_iter()
            .filter_map(|a| a.edit)
            .flat_map(|e| e.file_edits)
            .flat_map(|f| f.edits)
            .collect());
        }
        self.script_fixes(path, content, None)
    }

    fn lint_document(&self, path: &Path, content: &str) -> CoreResult<Vec<Diagnostic>> {
        let route = self.dispatch(path, content);
        let policy = (route.script()
            || route.kind == LanguageId::Cpp
            || path.file_name().is_some_and(|name| name == "module.json5"))
        .then(|| self.policy_for(path))
        .transpose()?;
        let authoritative = std::cell::Cell::new(false);
        let mut diagnostics = route.merge(
            Method::Diagnostics,
            |adapter, client| {
                if adapter == Adapter::Linter && policy.as_ref().is_some_and(|p| !p.accepts(path)) {
                    return Ok(Vec::new());
                }
                let mut report = client.document_diagnostics(path);
                if adapter == Adapter::Linter
                    && let Some(p) = &policy
                    && let Some(rows) = report.as_mut()
                {
                    use oxc_engine::lint::suppress::*;
                    filter_external(rows, p, &Directives::for_oxk(path, route.kind, content));
                }
                // An empty report from the full typechecker is authoritative.
                // Separate lint rules still run on top of that report.
                if report.is_some() && adapter == Adapter::Arkts {
                    authoritative.set(true);
                }
                Ok(report.unwrap_or_default())
            },
            |d| d.diagnostics(),
            |_| match route.kind {
                LanguageId::Idl | LanguageId::Taihe => {
                    idl::diagnostics(path, idl::dialect(route.kind).unwrap(), content)
                }
                LanguageId::Hml | LanguageId::Css => {
                    crate::lite::diagnostics(path, route.kind, content)
                }
                LanguageId::Json5 => {
                    let mut rows = json5_validator::lint_with_plugins(
                        path,
                        content,
                        &self.resources_snapshot(),
                        self.workspace_root_snapshot().as_deref(),
                        self.sdk_root_snapshot().as_deref(),
                        &route.registry.catalog.extensions,
                    );
                    if let Some(p) = &policy {
                        rows.extend(
                            oxc_engine::lint::inspect(path, route.kind, content, p, false)
                                .diagnostics,
                        );
                    }
                    rows
                }
                kind => {
                    let mut result = policy
                        .as_ref()
                        .map(|p| {
                            oxc_engine::lint::inspect_with_rtl(
                                path,
                                kind,
                                content,
                                p,
                                !authoritative.get(),
                                self.rtl_project(path),
                            )
                            .diagnostics
                        })
                        .unwrap_or_default();
                    if !authoritative.get() && kind == LanguageId::ArkTs {
                        result.extend(self.annotate_calls(path, content, None).diagnostics);
                    }
                    result.extend(self.compatibility(path, content, None).0);
                    result.extend(self.interop_diagnostics(path, content, None).0);
                    result
                }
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
        )?;
        diagnostics.extend(
            self.resource_document(path, content, crate::i18n::Request::Diagnostics)?
                .diagnostics,
        );
        if self.has_plugin_inspection_providers()
            && let Some(resolved_policy) = policy
                .as_deref()
                .map(std::borrow::Cow::Borrowed)
                .or_else(|| {
                    self.policy_for(path)
                        .ok()
                        .map(|p| std::borrow::Cow::Owned((*p).clone()))
                })
            && let Ok(findings) =
                self.collect_plugin_inspections(path, content, &resolved_policy, None, &[])
        {
            for (diag, _) in findings {
                diagnostics.push(diag);
            }
        }
        Ok(diagnostics)
    }

    fn complete(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<CompletionItem>> {
        Ok(self
            .complete_labeled(path, content, pos)?
            .into_iter()
            .map(|(item, _)| item)
            .collect())
    }

    fn complete_labeled(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<(CompletionItem, Option<open_deveco_core::CodeLabel>)>> {
        let route = self.dispatch(path, content);
        let sidecar_items = std::cell::RefCell::new(Vec::<CompletionItem>::new());
        let mut import_refined: Option<Vec<CompletionItem>> = None;
        let result = route.merge(
            Method::Completion,
            |_, c| {
                let items = c.complete(path, pos)?;
                *sidecar_items.borrow_mut() = items.clone();
                Ok(items.into_iter().map(|item| (item, None)).collect())
            },
            |d| d.complete_labeled(pos),
            |native| {
                let items = match route.kind {
                    _ if native => vec![],
                    LanguageId::Hml | LanguageId::Css => {
                        self.lite_completion(path, route.kind, content, pos)
                    }
                    LanguageId::Json5 => json5_validator::complete_json5_with(
                        path,
                        content,
                        pos,
                        &self.resources_snapshot(),
                        self.sdk_root_snapshot().as_deref(),
                    ),
                    _ if route.script() => {
                        let docs = self.open_docs_snapshot();
                        let sdk_ets_dirs = self.sdk_ets_dirs();
                        let index = self.offline(&docs, Some((path, content)));
                        let sidecar = sidecar_items.borrow();
                        if let Some(mut items) = oxc_engine::refine_import_completions(
                            path,
                            content,
                            pos,
                            &docs,
                            Some(&sidecar),
                            &sdk_ets_dirs,
                        ) {
                            index.augment(path, content, pos, &mut items);
                            import_refined = Some(items);
                            vec![]
                        } else if !sidecar.is_empty() {
                            sidecar.clone()
                        } else {
                            let mut items = oxc_engine::complete_arkts(
                                path,
                                content,
                                pos,
                                &docs,
                                &self.resource_candidates(path, content, pos),
                            );
                            index.augment(path, content, pos, &mut items);
                            items
                        }
                    }
                    _ => vec![],
                };
                items.into_iter().map(|item| (item, None)).collect()
            },
            |pair| pair.0.label.clone(),
        )?;
        if let Some(mut items) = import_refined {
            let mut labeled: Vec<_> = items.drain(..).map(|item| (item, None)).collect();
            self.apply_completion_weighers(path, content, pos, &mut labeled);
            return Ok(labeled);
        }
        let mut final_items = result;
        self.apply_completion_weighers(path, content, pos, &mut final_items);
        Ok(final_items)
    }

    fn hover(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<HoverInfo>> {
        let route = self.dispatch(path, content);
        let result = route.first(Method::Hover, |c| c.hover(path, pos), |d| d.hover(pos))?;
        if result.is_none()
            && let Some(dialect) = idl::dialect(route.kind)
        {
            return Ok(self
                .interface_target(path, dialect, content, pos)
                .map(|target| target.1));
        }
        if result.is_none()
            && matches!(route.kind, LanguageId::Hml | LanguageId::Css)
            && route.local_enabled()
        {
            return Ok(self.lite_hover(path, route.kind, content, pos));
        }
        if result.is_none() && route.kind == LanguageId::Json5 && route.local_enabled() {
            return Ok(json5_validator::hover_json5(
                path,
                content,
                pos,
                &self.resource_candidates(path, content, pos),
                self.sdk_root_snapshot().as_deref(),
            ));
        }
        if result.is_none() && route.script() {
            let docs = self.open_docs_snapshot();
            let index = self.offline(&docs, Some((path, content)));
            return Ok(oxc_engine::hover_indexed(
                path,
                content,
                pos,
                &docs,
                &self.resource_candidates(path, content, pos),
                &index,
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
        if let Some(target) = self
            .native_links(path, content, pos, None)
            .into_iter()
            .next()
        {
            return Ok(Some(target));
        }
        let route = self.dispatch(path, content);
        let result = route.first(
            Method::Definition,
            |c| c.goto_definition(path, pos),
            |d| d.goto_definition(pos),
        )?;
        if result.is_none() && route.kind == LanguageId::Json5 && route.local_enabled() {
            return Ok(self.json_definition(path, content, pos));
        }
        if result.is_none()
            && let Some(dialect) = idl::dialect(route.kind)
        {
            return Ok(self
                .interface_target(path, dialect, content, pos)
                .map(|target| target.0));
        }
        if result.is_none()
            && matches!(route.kind, LanguageId::Hml | LanguageId::Css)
            && route.local_enabled()
        {
            return Ok(self.lite_definition(path, route.kind, content, pos));
        }
        if result.is_none() && route.script() {
            let docs = self.open_docs_snapshot();
            let index = self.offline(&docs, Some((path, content)));
            return Ok(oxc_engine::goto_indexed(
                path,
                content,
                pos,
                &docs,
                &self.resource_candidates(path, content, pos),
                &index,
            ));
        }
        Ok(result)
    }

    fn documentation(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<DocumentationInfo>> {
        let route = self.dispatch(path, content);
        if route.script() {
            let docs = self.open_docs_snapshot();
            let index = self.offline(&docs, Some((path, content)));
            if let Some(doc) = oxc_engine::documentation_indexed(
                path,
                content,
                pos,
                &docs,
                &self.resource_candidates(path, content, pos),
                &index,
            ) {
                return Ok(Some(doc));
            }
        }
        if let Some(info) = self.hover(path, content, pos)? {
            return Ok(Some(DocumentationInfo::from_hover(info)));
        }
        Ok(None)
    }

    fn documentation_for_symbol(
        &self,
        _path: Option<&Path>,
        symbol: &str,
    ) -> CoreResult<Option<DocumentationInfo>> {
        let target = symbol.trim().trim_start_matches("symbol:").trim();
        if target.is_empty() {
            return Ok(None);
        }
        let leaf = target.rsplit('.').next().unwrap_or(target);
        let docs = self.open_docs_snapshot();
        let index = self.offline(&docs, None);
        let mut matches = index.symbols(leaf);
        let desired_parent = target
            .rsplit_once('.')
            .map(|(parent, _)| parent.rsplit('.').next().unwrap_or(parent));
        matches.retain(|item| item.name.eq_ignore_ascii_case(leaf));
        matches.sort_by_key(|item| {
            let parent_match = desired_parent.is_some_and(|parent| {
                item.container
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(parent))
            });
            (!parent_match) as u8
        });
        let Some(symbol) = matches.into_iter().next() else {
            return Ok(None);
        };
        let text = self.source_text(&symbol.file).or_else(|_| {
            docs.iter()
                .find(|(file, _)| file == &symbol.file)
                .map(|(_, text)| text.clone())
                .ok_or_else(|| CoreError::InvalidInput("documentation source".into()))
        })?;
        let index = self.offline(&docs, Some((&symbol.file, &text)));
        let pos = symbol.range.start;
        Ok(oxc_engine::documentation_indexed(
            &symbol.file,
            &text,
            pos,
            &docs,
            &[],
            &index,
        ))
    }

    fn quick_definition(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<QuickDefinition>> {
        let route = self.dispatch(path, content);
        let docs = self.open_docs_snapshot();
        let index = self.offline(&docs, Some((path, content)));
        let mut out: Vec<QuickDefinition> = Vec::new();
        if route.script() {
            if let Some(owner) = index
                .at(path, content, pos)
                .filter(|owner| index.declaration(owner).is_some())
                .or_else(|| index.declaration_at(path, pos))
                && let Some(declaration) = index.declaration(&owner)
            {
                let text = self
                    .source_text(&owner.file)
                    .unwrap_or_else(|_| content.to_owned());
                push_quick(
                    &mut out,
                    oxc_engine::quick::snippet_from_declaration(&owner.file, &text, declaration),
                );
            }
            if let Ok(sites) = self.navigate(path, content, pos, Target::Implementation) {
                for site in sites {
                    let file = site.location.file.clone();
                    let text = self
                        .source_text(&file)
                        .or_else(|_| {
                            docs.iter()
                                .find(|(path, _)| path == &file)
                                .map(|(_, text)| text.clone())
                                .ok_or_else(|| {
                                    CoreError::InvalidInput("implementation source".into())
                                })
                        })
                        .unwrap_or_default();
                    let item = if let Some(owner) =
                        index.declaration_at(&file, site.location.range.start)
                        && let Some(declaration) = index.declaration(&owner)
                    {
                        oxc_engine::quick::snippet_from_declaration(&file, &text, declaration)
                    } else {
                        oxc_engine::quick::snippet_from_location(
                            &file,
                            &text,
                            site.location.range,
                            site.label,
                        )
                    };
                    push_quick(&mut out, item);
                }
            }
        }
        if out.is_empty()
            && let Some(link) = self.goto_definition(path, content, pos)?
        {
            let text = if link.file == path {
                content.to_owned()
            } else {
                self.source_text(&link.file).unwrap_or_default()
            };
            let label = link
                .file
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_owned();
            push_quick(
                &mut out,
                oxc_engine::quick::snippet_from_location(&link.file, &text, link.range, label),
            );
        }
        Ok(out)
    }

    fn type_info(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<TypeInfo>> {
        let route = self.dispatch(path, content);
        if !route.script() {
            return Ok(None);
        }
        let docs = self.open_docs_snapshot();
        let index = self.offline(&docs, Some((path, content)));
        let mut info = oxc_engine::type_info::type_info_indexed(path, content, pos, &docs, &index);
        if info
            .as_ref()
            .is_none_or(|item| item.type_name.trim().is_empty())
            && let Some(owner) = index
                .at(path, content, pos)
                .filter(|owner| index.declaration(owner).is_some())
                .or_else(|| index.declaration_at(path, pos))
            && let Some(declaration) = index.declaration(&owner)
            && let Some(type_name) =
                oxc_engine::type_info::return_type_from_signature(&declaration.signature)
        {
            let expression = info
                .as_ref()
                .map(|item| item.expression.clone())
                .filter(|expression| !expression.is_empty())
                .unwrap_or_else(|| oxc_engine::type_info::expression_text_at(content, pos));
            info = Some(TypeInfo {
                expression,
                type_name,
                signature: Some(declaration.signature.clone()),
                documentation: None,
                range: info.and_then(|item| item.range),
            });
        }
        Ok(info)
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
        // Resource keys are string literals, not TypeScript identifiers. A
        // language server may only know about one of their locale variants.
        if let Some(links) = self.resource_links(path, content, pos, include_declaration, None)? {
            return Ok(links);
        }
        let route = self.dispatch(path, content);
        let mut links = self.native_links(path, content, pos, Some(include_declaration));
        let local = route.merge(
            Method::References,
            |_, c| c.references(path, pos, include_declaration),
            |d| d.references(pos, include_declaration),
            |native| {
                if !native && route.script() {
                    let docs = self.open_docs_snapshot();
                    let index = self.offline(&docs, Some((path, content)));
                    oxc_engine::references_in_workspace(
                        path,
                        content,
                        pos,
                        include_declaration,
                        &docs,
                        &index,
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
        )?;
        for item in local {
            if !links
                .iter()
                .any(|l| l.file == item.file && l.range.start == item.range.start)
            {
                links.push(item)
            }
        }
        Ok(links)
    }

    fn reference_usages(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        include_declaration: bool,
    ) -> CoreResult<Vec<ReferenceUsage>> {
        let links = if let Some(links) =
            self.resource_links(path, content, pos, include_declaration, None)?
        {
            links
        } else {
            self.references(path, content, pos, include_declaration)?
        };
        let docs = self.open_docs_snapshot();
        Ok(links
            .into_iter()
            .map(|link| {
                let source = if link.file == path {
                    Some(content.to_owned())
                } else {
                    crate::oxc_engine::load_doc_text(&link.file, &docs)
                };
                crate::usages::usage_for(&link.file, link.range, source.as_deref())
            })
            .collect())
    }

    fn rename(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        new_name: &str,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        if let Some(links) = self.resource_links(path, content, pos, true, Some(new_name))? {
            return Ok(crate::source::resource_edit(links, new_name));
        }
        if let Some(edit) = self.native_rename(path, content, pos, new_name)? {
            return Ok(Some(edit));
        }
        let route = self.dispatch(path, content);
        let result = route.first(
            Method::Rename,
            |c| c.rename(path, pos, new_name),
            |d| d.rename(pos, new_name),
        )?;
        if result.is_none() && route.script() {
            let docs = self.open_docs_snapshot();
            let index = self.offline(&docs, Some((path, content)));
            return oxc_engine::rename_in_workspace(path, content, pos, new_name, &docs, &index);
        }
        Ok(result)
    }

    fn rename_with_options(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        new_name: &str,
        options: RenameOptions,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        let Some(mut edit) = self.rename(path, content, pos, new_name)? else {
            return Ok(None);
        };
        if edit.snapshot.is_some()
            || !(options.search_comments_and_strings || options.search_text_occurrences)
        {
            return Ok(Some(edit));
        }
        let docs = self.open_docs_snapshot();
        let index = self.offline(&docs, Some((path, content)));
        let mut candidates: Vec<PathBuf> = vec![path.to_owned()];
        for (file, _) in &docs {
            if !candidates.iter().any(|item| item == file) {
                candidates.push(file.clone());
            }
        }
        for (file, _) in index.files() {
            if index.editable(file) && !candidates.iter().any(|item| item.as_path() == file) {
                candidates.push(file.to_owned());
            }
        }
        let mut documents = Vec::new();
        for file in candidates {
            let text = if file.as_path() == path {
                Some(content.to_owned())
            } else if let Some((_, text)) = docs
                .iter()
                .find(|(candidate, _)| candidate.as_path() == file.as_path())
            {
                Some(text.clone())
            } else {
                crate::oxc_engine::load_doc_text(&file, &docs)
            };
            if let Some(text) = text {
                documents.push((file, text));
            }
        }
        crate::usages::extend_rename_edit(&mut edit, content, pos, new_name, options, &documents);
        Ok(Some(edit))
    }

    fn completion_imports(&self, path: &Path, content: &str) -> String {
        let Some(root) = self
            .workspace_root_snapshot()
            .filter(|p| !p.as_os_str().is_empty() && path.starts_with(p))
        else {
            return String::new();
        };
        if content.len() > 256 * 1024 {
            return String::new();
        }
        // Resolve imports against open project buffers only. Never read a file
        // from disk or include a declaration body, initializer or document path.
        let mut docs = self.open_docs_snapshot();
        docs.retain(|(file, source)| {
            if file == path
                || source.len() > 128 * 1024
                || !matches!(
                    LanguageId::builtin(file),
                    Some(LanguageId::ArkTs | LanguageId::TypeScript)
                )
            {
                return false;
            }
            file.strip_prefix(&root).is_ok_and(|rel| {
                rel.components().all(|part| {
                    let std::path::Component::Normal(name) = part else {
                        return false;
                    };
                    !name.to_string_lossy().starts_with('.')
                        && !name.eq_ignore_ascii_case("oh_modules")
                        && !name.eq_ignore_ascii_case("build")
                })
            })
        });
        docs.sort_by(|a, b| a.0.cmp(&b.0));
        docs.truncate(16);
        if docs.is_empty() {
            return String::new();
        }
        let index = oxc_engine::index::Snapshot::buffers(&docs, Some((path, content)));
        let Some(current) = index.file(path) else {
            return String::new();
        };
        let mut context = String::new();
        for import in current.imports.iter().take(48) {
            if import.is_namespace {
                continue;
            }
            let Some(owner) = index
                .resolve(path, &import.specifier)
                .and_then(|file| index.owner(&file, &import.imported))
            else {
                continue;
            };
            let Some(declaration) = index.declaration(&owner) else {
                continue;
            };
            let line = format!(
                "// {}: {:?} {}\n",
                import.local, declaration.kind, declaration.name
            );
            if context.len() + line.len() > 1024 {
                break;
            }
            context.push_str(&line);
        }
        context
    }

    fn unambiguous_import(
        &self,
        path: &Path,
        content: &str,
        position: TextPosition,
    ) -> CoreResult<Option<open_deveco_core::TextEdit>> {
        if self
            .workspace_root_snapshot()
            .is_none_or(|r| r.as_os_str().is_empty() || !path.starts_with(r))
        {
            return Ok(None);
        }
        let Some(language) = LanguageId::builtin(path) else {
            return Ok(None);
        };
        let Some(name) = oxc_engine::vision::unresolved(path, language, content, position) else {
            return Ok(None);
        };
        let docs = self.open_docs_snapshot();
        let index = self.offline(&docs, Some((path, content)));
        Ok(index.automatic(path, content, &name))
    }

    fn code_actions(
        &self,
        path: &Path,
        content: &str,
        range: TextRange,
    ) -> CoreResult<Vec<CodeAction>> {
        let route = self.dispatch(path, content);
        let policy = route.script().then(|| self.policy_for(path)).transpose()?;
        let mut actions = route.merge(
            Method::CodeAction,
            |adapter, c| {
                if adapter == Adapter::Linter
                    && let Some(p) = &policy
                {
                    use oxc_engine::lint::suppress::*;
                    if !p.accepts(path) {
                        return Ok(Vec::new());
                    }
                    let directives = Directives::for_oxk(path, route.kind, content);
                    let mut actions = c.filtered_actions(
                        path,
                        range,
                        Some(&|row| {
                            row.code.as_deref().is_none_or(|id| {
                                directives.allows(row.line.saturating_sub(1), id)
                                    && p.external_level_for(path, id, row.severity).is_some()
                            })
                        }),
                    )?;
                    let mut rows = c.diagnostics_for(path);
                    filter_external(&mut rows, p, &directives);
                    actions.extend(
                        rows.iter()
                            .filter_map(|row| directives.action(path, content, row, range)),
                    );
                    return Ok(actions);
                }
                c.code_actions(path, range)
            },
            |d| d.code_actions(range),
            |_| {
                if route.kind == LanguageId::Json5 {
                    json5_validator::permission_actions(
                        path,
                        content,
                        self.sdk_root_snapshot().as_deref(),
                        Some(range),
                    )
                } else {
                    let mut actions = if let Some(policy) = policy.as_deref() {
                        let docs = self.open_docs_snapshot();
                        let index = self.offline(&docs, Some((path, content)));
                        oxc_engine::configured_actions(
                            path,
                            route.kind,
                            content,
                            range,
                            &index,
                            policy,
                            self.rtl_project(path),
                        )
                    } else {
                        vec![]
                    };
                    actions.extend(self.compatibility(path, content, Some(range)).1);
                    actions.extend(self.interop_diagnostics(path, content, Some(range)).1);
                    actions
                }
            },
            |action| (action.title.clone(), action.kind.clone()),
        )?;
        actions.extend(
            self.resource_document(path, content, crate::i18n::Request::QuickFix(range))?
                .actions,
        );
        Ok(actions)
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
            let docs = self.open_docs_snapshot();
            if let Some(help) = oxc_engine::signature_help_local(path, content, pos, &docs) {
                return Ok(Some(help));
            }
            let index = self.offline(&docs, Some((path, content)));
            return Ok(oxc_engine::signature_help_indexed(
                path, content, pos, &docs, &index,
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
                    let mut hints = oxc_engine::inlay_hints_local(path, content, range);
                    hints.extend(self.annotate_calls(path, content, Some(range)).hints);
                    hints
                } else {
                    vec![]
                }
            },
            |hint| (hint.position.line, hint.position.column, hint.label.clone()),
        )
    }

    fn folding_ranges(&self, path: &Path, content: &str) -> CoreResult<Vec<FoldingRange>> {
        let route = self.dispatch(path, content);
        let mut folds = route.merge(
            Method::FoldingRange,
            |_, c| c.folding_ranges(path),
            |d| d.folding_ranges(),
            |native| {
                if !native && let Some(dialect) = idl::dialect(route.kind) {
                    return idl::folds(dialect, content);
                }
                if !native && (route.script() || route.kind == LanguageId::Json5) {
                    oxc_engine::folding_ranges_arkts(content)
                } else {
                    vec![]
                }
            },
            |fold| (fold.start_line, fold.end_line),
        )?;
        if folds.is_empty() && crate::selection::native::supports(path) {
            folds = crate::selection::native::folds(path, content)?;
        }
        Ok(folds)
    }

    fn set_workspace_files(&self, root: &Path, paths: Vec<std::path::PathBuf>) {
        self.replace_workspace_files(root, paths);
        self.invalidate_offline_index();
    }

    fn index_workspace(&self) -> CoreResult<usize> {
        let legacy = self.index_plugin_files(&Default::default())?;
        let stubs = self.sync_plugin_stub_index()?;
        Ok(legacy.max(stubs))
    }

    fn index_workspace_with_progress(
        &self,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<usize> {
        let legacy = self.index_plugin_files(task)?;
        let stubs = self.sync_plugin_stub_index_with_progress(task)?;
        Ok(legacy.max(stubs))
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
        Ok(self
            .document_symbols_labeled(path, content)?
            .into_iter()
            .map(|(sym, _)| sym)
            .collect())
    }

    fn document_symbols_labeled(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<
        Vec<(
            open_deveco_core::OutlineSymbol,
            Option<open_deveco_core::CodeLabel>,
        )>,
    > {
        let route = self.dispatch(path, content);
        let mut index = Vec::new();
        let outline = route.merge(
            Method::DocumentSymbol,
            |_, c| {
                Ok(
                    crate::plugin::decode_outline(path, content, &c.document_symbols(path)?)?
                        .into_iter()
                        .map(|s| (s, None))
                        .collect(),
                )
            },
            |d| {
                let symbols = d.read_symbols_with_labels()?;
                index.extend(symbols.index);
                Ok(symbols.outline)
            },
            |_| {
                idl::dialect(route.kind).map_or_else(Vec::new, |dialect| {
                    idl::symbols(dialect, content)
                        .into_iter()
                        .map(|s| (s.symbol, None))
                        .collect()
                })
            },
            |(symbol, _)| (symbol.name.clone(), symbol.line, symbol.depth),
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
        if outline.is_empty() && crate::selection::native::supports(path) {
            return Ok(crate::selection::structure::symbols(path, content)?
                .into_iter()
                .map(|s| (s.symbol, None))
                .collect());
        }
        Ok(outline)
    }

    fn workspace_symbols(&self, query: &str) -> CoreResult<Vec<WorkspaceSymbol>> {
        Ok(self
            .workspace_symbols_labeled(query)?
            .into_iter()
            .map(|(sym, _)| sym)
            .collect())
    }

    fn workspace_symbols_labeled(
        &self,
        query: &str,
    ) -> CoreResult<Vec<(WorkspaceSymbol, Option<open_deveco_core::CodeLabel>)>> {
        let registry = self.registry();
        let mut symbols: Vec<(WorkspaceSymbol, Option<open_deveco_core::CodeLabel>)> = Vec::new();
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
                    let mut rows = Vec::new();
                    for client in self.workspace_clients(adapter) {
                        match client.workspace_symbols(query) {
                            Ok(batch) => rows.extend(batch.into_iter().map(|s| (s, None))),
                            Err(err) => log::debug!("Workspace symbol provider failed: {err}"),
                        }
                    }
                    Ok(rows)
                }
                Source::Extension(index) => self
                    .server_symbols(&registry, index, query)
                    .map(|rows| rows.into_iter().map(|s| (s, None)).collect()),
                Source::PluginServer(spec_idx) => {
                    self.plugin_server_workspace_symbols(&registry, spec_idx, query)
                }
            };
            match result {
                Ok(mut items) => {
                    if !items.is_empty() && binding.source == Source::Native(Adapter::Arkts) {
                        fallback = false;
                    }
                    items.retain(|(item, _)| !claimed.contains(&item.file));
                    if binding.exclusive {
                        claimed.extend(items.iter().map(|(item, _)| item.file.clone()));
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
                .chain(self.stub_workspace_symbols(query))
                .filter(|item| !claimed.contains(&item.file))
                .map(|item| (item, None)),
        );
        if fallback {
            let docs = self.open_docs_snapshot();
            let index = self.offline(&docs, None);
            symbols.extend(
                index
                    .symbols(query)
                    .into_iter()
                    .chain(oxc_engine::workspace_symbols_local(query, &docs))
                    .filter(|item| !claimed.contains(&item.file))
                    .map(|item| (item, None)),
            );
        }
        let mut seen = std::collections::HashSet::new();
        symbols.retain(|(s, _)| {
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
        self.i18n.update(&entries);
        *self.resources.write().unwrap_or_else(|e| e.into_inner()) = entries;
    }

    fn shutdown(&self) -> CoreResult<()> {
        self.configure_backends(None, &ToolchainSettings::default());
        Ok(())
    }
}

impl LspManager {
    fn format_buffer(&self, path: &Path, content: &str, synchronized: bool) -> CoreResult<String> {
        self.format_styled_buffer(path, content, synchronized, None)
    }

    fn format_styled_buffer(
        &self,
        path: &Path,
        content: &str,
        synchronized: bool,
        style: Option<open_deveco_core::model::LanguageStyle>,
    ) -> CoreResult<String> {
        let route = self.dispatch(path, content);
        let local = route.local_enabled();
        if local && let Some(tool) = self.toolchains.get(&route.kind) {
            let settings = self
                .sidecars
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .settings
                .clone();
            let result = match style {
                Some(style) => tool.format_file_with_style(path, content, &settings, style),
                None => tool.format_file(path, content, &settings),
            };
            match result {
                // Only an unavailable tool may fall through to an LSP provider.
                Err(CoreError::NotImplemented(_) | CoreError::MissingFormatter(_)) => {}
                result => return result,
            }
        }
        if route.script()
            && let Some(options) = self.policy_for(path)?.format(route.kind)?
        {
            return oxc_engine::format_with_options(path, route.kind, content, options);
        }
        if local
            && let Some(style) = style
            && matches!(
                route.kind,
                LanguageId::ArkTs | LanguageId::TypeScript | LanguageId::Json5
            )
        {
            return oxc_engine::format_styled(path, route.kind, content, style);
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
        match route.kind {
            language if !local => Err(CoreError::UnsupportedFormatting(language)),
            LanguageId::Hml | LanguageId::Css => crate::lite::format(route.kind, content, style),
            LanguageId::Idl
            | LanguageId::Taihe
            | LanguageId::CMake
            | LanguageId::Plugin
            | LanguageId::PlainText => Err(CoreError::UnsupportedFormatting(route.kind)),
            LanguageId::Json5 => json5_validator::format_json5(content),
            LanguageId::Rust => Err(CoreError::MissingFormatter("rustfmt")),
            LanguageId::Cpp => Err(CoreError::MissingFormatter("clang-format")),
            LanguageId::Cangjie => Err(CoreError::MissingFormatter("cjfmt")),
            language => oxc_engine::format_source_code(path, language, content),
        }
    }
}

#[cfg(test)]
mod auto_import_tests {
    use super::*;

    #[test]
    fn completion_context_only_uses_open_imported_project_symbols() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lsp = LspManager::new();
        *lsp.workspace_root.write().unwrap() = Some(root.into());
        let path = root.join("Index.ets");
        let source = "import { Widget as Local } from './widget';";
        let file = root.join("widget.ts");
        std::fs::write(&file, "export class Widget {}").unwrap();
        assert!(lsp.completion_imports(&path, source).is_empty());
        lsp.open_document(
            &file,
            LanguageId::TypeScript,
            "export class Widget { secret = 'private'; } export class Other {}",
        )
        .unwrap();
        assert_eq!(
            lsp.completion_imports(&path, source),
            "// Local: Class Widget\n"
        );
    }

    #[test]
    fn imports_only_a_unique_unresolved_export_and_respects_unsaved_buffers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lsp = LspManager::new();
        *lsp.workspace_root.write().unwrap() = Some(root.into());
        let current = root.join("Index.ets");
        let library = root.join("foo.ts");
        std::fs::write(&library, "export const Widget = 3;").unwrap();
        let request = |text: &str| {
            lsp.unambiguous_import(&current, text, TextPosition { line: 1, column: 6 })
                .unwrap()
        };
        let sample = "'use strict';\nWidget";
        let edit = request(sample).unwrap();
        assert_eq!(edit.new_text, "import { Widget } from './foo';\n");
        assert_eq!(edit.range.start, TextPosition { line: 1, column: 0 });
        assert!(request("const Widget=1;\nWidget").is_none());
        assert!(request("/*\nWidget*/").is_none());
        assert!(request("\nWidget2").is_none());
        lsp.open_document(
            &root.join("other.ts"),
            LanguageId::TypeScript,
            "export class Widget {}",
        )
        .unwrap();
        assert!(request(sample).is_none());
        lsp.open_document(&library, LanguageId::TypeScript, "const Widget=3;")
            .unwrap();
        assert_eq!(
            request(sample).unwrap().new_text,
            "import { Widget } from './other';\n"
        );
    }
}
