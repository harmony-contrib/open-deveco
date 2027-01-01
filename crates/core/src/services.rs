use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::error::CoreResult;
use crate::model::{
    Bookmark, BookmarkWorkspaceLists, BuildArtifact, BuildReport, BuildRequest, BuildTarget,
    CertificateInfo, CodeAction, CompletionItem, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugThread, DeviceFileEntry, DeviceFilePreview, DeviceInfo, DeviceInput,
    DeviceScreen, Diagnostic, DocumentationInfo, ExceptionBreakpoints, FaultLogSummary,
    FoldingRange, GitCommitEntry, HiLogEntry, HoverInfo, InlayHint, KeyRequest,
    LanguageBuildAction, LanguageBuildReport, LanguageBuildRequest, LanguageId,
    LanguageToolchainReport, LaunchConfig, LocalHistoryEntry, LocationLink, LogRecordLevel,
    NewProjectConfig, OhpmCategoryCatalog, OhpmDepScope, OhpmModuleDeps, OhpmOperation,
    OhpmPackageChangelog, OhpmPackageDetail, OhpmPackageReadme, OhpmSearchResult, OutlineSymbol,
    PreviewInputEvent, PreviewRequest, PreviewSnapshot, PreviewState, PreviewUpdate, ProfileReport,
    ProfileSampleKind, ProjectInfo, ProjectTemplateKind, ProjectTreeItem, QuickDefinition,
    RecentProjectRecord, ResourceEntry, RunConfigurations, ScratchFile, SdkDownloadProgress,
    SdkInstalledVersion, SdkManagerConfig, SdkPackageInfo, SignatureHelp, SignatureVerification,
    SigningConfig, SigningSettings, SourceBreakpoint, TextPosition, TextRange, ToolchainSettings,
    TypeInfo, UiInspectorNode, UiInspectorSnapshot, WorkspaceEdit, WorkspaceSearchMatch,
    WorkspaceSymbol,
};
use crate::references::{ReferenceUsage, RenameOptions};

/// 语言服务抽象接口（由 `crates/lsp` 实现）。
pub trait LspService: Send + Sync {
    fn preview_move(&self, _from: &Path, _to: &Path) -> CoreResult<crate::source::SourcePlan> {
        Err(crate::CoreError::NotImplemented("move refactoring"))
    }
    fn refactor_options(
        &self,
        _file: &Path,
        _text: &str,
        _range: TextRange,
        _action: crate::source::ArkAction,
    ) -> CoreResult<Vec<crate::source::RefactorOption>> {
        Err(crate::CoreError::NotImplemented(
            "ArkTS refactoring options",
        ))
    }
    fn ark_refactor(
        &self,
        _file: &Path,
        _text: &str,
        _range: TextRange,
        _action: crate::source::ArkAction,
        _name: &str,
    ) -> CoreResult<crate::source::SourcePlan> {
        Err(crate::CoreError::NotImplemented("ArkTS refactoring"))
    }
    /// Extract a literal into `resources/<qualifier>/element/<kind>.json` and
    /// replace it with `$r('app.<kind>.<name>')`.
    fn create_resource(
        &self,
        file: &Path,
        text: &str,
        range: TextRange,
        spec: &crate::source::ResourceSpec,
    ) -> CoreResult<crate::source::SourcePlan> {
        if spec.kind.is_empty() && spec.qualifier.is_empty() {
            return self.ark_refactor(
                file,
                text,
                range,
                crate::source::ArkAction::Resource,
                &spec.name,
            );
        }
        Err(crate::CoreError::NotImplemented("resource extraction"))
    }
    /// Postfix completion for `expr.<abbreviation>` at the caret.
    fn postfix_expansion(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
        _custom: &[crate::PostfixTemplate],
    ) -> CoreResult<Option<crate::PostfixExpansion>> {
        Ok(None)
    }
    /// Live templates applicable at the caret, including custom templates.
    fn live_template_catalog(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
        _custom: &[crate::model::LiveTemplate],
    ) -> CoreResult<Vec<crate::LiveTemplateItem>> {
        Ok(Vec::new())
    }
    /// Render a live template with variables and tabstops.
    fn expand_live_template(
        &self,
        _template: &str,
        _variables: &crate::LiveTemplateVariables,
    ) -> CoreResult<crate::ExpandedTemplate> {
        Err(crate::CoreError::NotImplemented("live templates"))
    }
    /// Render a live template with user-defined variable defaults and dock order.
    fn expand_live_template_with_variables(
        &self,
        template: &str,
        variables: &crate::LiveTemplateVariables,
        _definitions: &[crate::model::LiveTemplateVariable],
    ) -> CoreResult<crate::ExpandedTemplate> {
        self.expand_live_template(template, variables)
    }
    /// Complete the current statement by closing delimiters and indenting.
    fn complete_statement(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
    ) -> CoreResult<Option<crate::EditorTransform>> {
        Ok(None)
    }
    /// Reorder class/interface members for the Reformat File dialog.
    fn rearrange_entries(&self, _path: &Path, content: &str) -> CoreResult<String> {
        Ok(content.to_owned())
    }
    fn goto_implementation(
        &self,
        _path: &Path,
        _text: &str,
        _pos: TextPosition,
    ) -> CoreResult<Vec<crate::source::SymbolSite>> {
        Ok(vec![])
    }
    fn goto_type_definition(
        &self,
        _path: &Path,
        _text: &str,
        _pos: TextPosition,
    ) -> CoreResult<Vec<crate::source::SymbolSite>> {
        Ok(vec![])
    }
    fn goto_super_method(
        &self,
        _path: &Path,
        _text: &str,
        _pos: TextPosition,
    ) -> CoreResult<Vec<crate::source::SymbolSite>> {
        Ok(vec![])
    }
    fn prepare_type_hierarchy(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<crate::source::SymbolSite>> {
        self.goto_type_definition(path, text, pos)
    }
    fn prepare_call_hierarchy(
        &self,
        _path: &Path,
        _text: &str,
        _pos: TextPosition,
    ) -> CoreResult<Vec<crate::source::SymbolSite>> {
        Ok(vec![])
    }
    fn incoming_calls(
        &self,
        _site: &crate::source::SymbolSite,
    ) -> CoreResult<Vec<crate::source::SymbolSite>> {
        Ok(vec![])
    }
    fn outgoing_calls(
        &self,
        _site: &crate::source::SymbolSite,
    ) -> CoreResult<Vec<crate::source::SymbolSite>> {
        Ok(vec![])
    }
    fn type_hierarchy(
        &self,
        _site: &crate::source::SymbolSite,
        _supertypes: bool,
    ) -> CoreResult<Vec<crate::source::SymbolSite>> {
        Ok(vec![])
    }
    fn api_reference(&self, _query: &str) -> CoreResult<Vec<crate::source::ApiEntry>> {
        Ok(vec![])
    }
    /// Search the saved SDK for the selected product's API level. No usable
    /// declarations yield `None`; a valid index can have zero matches.
    fn api_reference_for(
        &self,
        query: &str,
        sdk: Option<&Path>,
        _api: Option<u32>,
    ) -> CoreResult<Option<Vec<crate::source::ApiEntry>>> {
        sdk.map(|_| self.api_reference(query)).transpose()
    }
    fn export_docs(
        &self,
        _req: &crate::source::DocExport,
        _job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        Err(crate::CoreError::NotImplemented("ArkTSDoc"))
    }
    fn cpp_language(&self) -> Option<&dyn crate::cpp::CppLanguage> {
        None
    }
    fn name(&self) -> &'static str;
    /// Strictly nested syntax selections from the innermost node to the root,
    /// using zero-based, half-open UTF-16 ranges in the supplied snapshot.
    /// An empty result delegates selection to the editor.
    fn selection_ranges(
        &self,
        _path: &Path,
        _content: &str,
        _position: TextPosition,
    ) -> CoreResult<Vec<TextRange>> {
        Ok(Vec::new())
    }
    /// Named scopes for editor breadcrumbs, in source order with outer nodes first.
    fn breadcrumbs(
        &self,
        _path: &Path,
        _content: &str,
    ) -> CoreResult<Vec<crate::BreadcrumbSymbol>> {
        Ok(Vec::new())
    }
    /// Nested declarations in source order with an exact identifier target.
    /// An empty result delegates to the existing document outline.
    fn structure_symbols(
        &self,
        _path: &Path,
        _content: &str,
    ) -> CoreResult<Vec<crate::StructureSymbol>> {
        Ok(Vec::new())
    }
    fn document_highlight(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<Vec<crate::DocumentHighlight>> {
        Ok(Vec::new())
    }
    fn code_lenses(&self, _path: &Path, _content: &str) -> CoreResult<Vec<crate::CodeLens>> {
        Ok(Vec::new())
    }
    /// Runnable tests parsed from the supplied in-memory buffer.
    fn gutter_tests(
        &self,
        _path: &Path,
        _content: &str,
    ) -> CoreResult<Vec<crate::GutterTestMarker>> {
        Ok(Vec::new())
    }
    /// ArkUI preview decorators parsed from the supplied in-memory buffer.
    fn gutter_previews(
        &self,
        _path: &Path,
        _content: &str,
    ) -> CoreResult<Vec<crate::GutterPreviewMarker>> {
        Ok(Vec::new())
    }
    /// Override / implemented / subclass / C++ declaration-definition markers.
    fn gutter_navigation(
        &self,
        _path: &Path,
        _content: &str,
    ) -> CoreResult<Vec<crate::GutterNavigationMarker>> {
        Ok(Vec::new())
    }
    fn linked_editing_ranges(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::LinkedEditingRanges> {
        Ok(Default::default())
    }
    /// Format an intermediate buffer without querying a sidecar that still
    /// holds the original document.
    fn format_snapshot(&self, path: &Path, content: &str) -> CoreResult<String> {
        self.format_document(path, content)
    }
    /// Apply project formatting rules to an intermediate buffer. Providers
    /// without EditorConfig support retain their snapshot formatter.
    /// Apply language-specific editor preferences to the current revision or
    /// an immutable snapshot. Existing providers retain their standard formatter.
    fn format_with_style(
        &self,
        path: &Path,
        content: &str,
        options: &crate::EditorConfigOptions,
        _style: Option<crate::model::LanguageStyle>,
        synchronized: bool,
    ) -> CoreResult<String> {
        if synchronized {
            self.format_document_with_options(path, content, options)
        } else {
            self.format_snapshot_with_options(path, content, options)
        }
    }
    fn format_snapshot_with_options(
        &self,
        path: &Path,
        content: &str,
        _options: &crate::EditorConfigOptions,
    ) -> CoreResult<String> {
        self.format_snapshot(path, content)
    }
    fn organize_imports(&self, _path: &Path, content: &str) -> CoreResult<String> {
        Ok(content.to_owned())
    }
    fn configure_workspace(&self, _workspace_root: &Path, _toolchain: &ToolchainSettings) {}
    /// Warm enabled native servers for detected project manifests. After a
    /// CMake/Hvigor build, reload the compilation database and live buffers.
    fn prepare_native(&self, _root: &Path, _languages: &[LanguageId], _reload_cpp: bool) {}
    /// Compile an IDL or Taihe source using the selected SDK and return generated files.
    fn generate_interfaces(
        &self,
        _file: &Path,
        _job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        Err(crate::CoreError::NotImplemented("IDL/Taihe"))
    }
    fn open_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()>;
    fn change_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        self.open_document(path, language, content)
    }
    fn close_document(&self, _path: &Path) -> CoreResult<()> {
        Ok(())
    }
    /// Notify open servers only after a successful disk write. The text is
    /// the saved snapshot, which may differ from a subsequent editor revision.
    fn did_save(&self, _path: &Path, _content: &str) -> CoreResult<()> {
        Ok(())
    }
    /// Forward project filesystem changes independently of buffer changes.
    fn did_change_watched_files(&self, _changes: &[crate::WatchedFileChange]) -> CoreResult<()> {
        Ok(())
    }
    /// Request full semantic tokens for the exact supplied document.
    fn semantic_tokens(
        &self,
        _path: &Path,
        _content: &str,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<Vec<crate::SemanticToken>> {
        Ok(Vec::new())
    }
    /// Resolve only the candidate chosen by the user. Never apply an
    /// unresolved edit when its originating provider has gone away.
    fn resolve_completion(
        &self,
        _path: &Path,
        _content: &str,
        item: &CompletionItem,
    ) -> CoreResult<CompletionItem> {
        if item.resolve_id.is_some() {
            return Err(crate::CoreError::InvalidInput("Completion expired".into()));
        }
        Ok(item.clone())
    }
    /// Refine scenario requirements using declarations from the selected SDK.
    fn kit_metadata(&self, _items: &mut crate::kit::KitCatalog) {}
    fn kit_code(
        &self,
        _target: &crate::kit::KitTarget,
        _snippet: &crate::kit::KitSnippet,
        _plan: &mut crate::kit::KitPlan,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("Kit code"))
    }
    /// An unchanged result means a formatter ran and found nothing to edit.
    /// Report absent providers as `CoreError::UnsupportedFormatting` and
    /// missing native tools as `CoreError::MissingFormatter`.
    fn format_document(&self, path: &Path, content: &str) -> CoreResult<String>;
    fn format_document_with_options(
        &self,
        path: &Path,
        content: &str,
        _options: &crate::EditorConfigOptions,
    ) -> CoreResult<String> {
        self.format_document(path, content)
    }
    fn spell_check_document(
        &self,
        _path: &Path,
        _content: &str,
        _extra_words: &[String],
    ) -> CoreResult<Vec<Diagnostic>> {
        Ok(Vec::new())
    }
    /// Set the product for API compatibility checks in the configured workspace.
    fn set_workspace_product(&self, _workspace_root: &Path, _product: &str) {}
    /// Selectable API levels and display names from installed SDK metadata.
    fn api_versions(&self) -> Vec<(u32, String)> {
        Vec::new()
    }
    /// Compare the selected modules across SDK levels, preserving source locations.
    fn api_migration(
        &self,
        _request: &crate::ApiMigrationRequest,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::ApiMigrationReport> {
        Err(crate::CoreError::NotImplemented("API Change Assistant"))
    }
    fn lint_document(&self, path: &Path, content: &str) -> CoreResult<Vec<Diagnostic>>;
    /// Inspect scripts under this root, including open editor snapshots.
    fn lint_workspace(&self, _root: &Path) -> CoreResult<Vec<Diagnostic>> {
        Err(crate::CoreError::NotImplemented("workspace inspection"))
    }
    /// Worker variant with task-scoped cancellation and optional progress.
    fn lint_workspace_with_progress(
        &self,
        root: &Path,
        task: &crate::TaskContext,
    ) -> CoreResult<Vec<Diagnostic>> {
        task.check()?;
        self.lint_workspace(root)
    }
    /// Inspect only the specified Git worktree snapshots, never unrelated files.
    fn lint_changes(
        &self,
        _root: &Path,
        _changes: &[crate::LintChange],
    ) -> CoreResult<Vec<Diagnostic>> {
        Err(crate::CoreError::NotImplemented("incremental inspection"))
    }
    /// Worker variant with task-scoped cancellation and optional progress.
    fn lint_changes_with_progress(
        &self,
        root: &Path,
        changes: &[crate::LintChange],
        task: &crate::TaskContext,
    ) -> CoreResult<Vec<Diagnostic>> {
        task.check()?;
        self.lint_changes(root, changes)
    }
    /// A preflight selection. None means the entire root, empty groups means
    /// all enabled rules, and Some(changes) always means saved Git ranges.
    fn lint_selection(
        &self,
        root: &Path,
        under: Option<&Path>,
        groups: &[String],
        changes: Option<&[crate::LintChange]>,
        task: &crate::TaskContext,
    ) -> CoreResult<Vec<Diagnostic>> {
        let mut rows = match changes {
            Some(changes) => self.lint_changes_with_progress(root, changes, task)?,
            None => self.lint_workspace_with_progress(root, task)?,
        };
        if let Some(under) = under {
            rows.retain(|row| row.file.starts_with(under));
        }
        if !groups.is_empty() {
            let enabled = self
                .load_lint_rules(root)?
                .into_iter()
                .filter(|rule| rule.enabled && groups.contains(&rule.group))
                .map(|rule| rule.code)
                .collect::<std::collections::HashSet<_>>();
            rows.retain(|row| row.code.as_ref().is_some_and(|code| enabled.contains(code)));
        }
        Ok(rows)
    }
    /// Only return automatic edits belonging to the supplied report rows.
    /// Third-party implementations must explicitly opt in to partial fixes.
    fn fix_lint_findings(
        &self,
        _path: &Path,
        _content: &str,
        _rows: &[Diagnostic],
    ) -> CoreResult<Vec<crate::TextEdit>> {
        Err(crate::CoreError::NotImplemented("selected lint fixes"))
    }
    fn generate_lint_config(&self, _root: &Path) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented(
            "generate code-linter.json5",
        ))
    }
    /// Load known lint rules merged with the workspace `code-linter.json5`.
    fn load_lint_rules(&self, _root: &Path) -> CoreResult<Vec<crate::LintRuleInfo>> {
        Err(crate::CoreError::NotImplemented("load code-linter rules"))
    }
    /// Load the catalog defaults without a workspace `code-linter.json5`.
    fn default_lint_rules(&self) -> CoreResult<Vec<crate::LintRuleInfo>> {
        self.load_lint_rules(Path::new(""))
    }
    /// Update `rules` and file-scope `overrides` inside `code-linter.json5` and return the written path.
    fn save_lint_rules(&self, _root: &Path, _rules: &[crate::LintRuleInfo]) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("save code-linter rules"))
    }
    /// Complete rule reference for the Code Linter help pane. An empty list
    /// means documentation is unavailable on this host.
    fn lint_rule_docs(&self) -> CoreResult<Vec<crate::LintRuleDocumentation>> {
        Ok(Vec::new())
    }
    /// Look up one rule by canonical code or alias.
    fn lint_rule_doc(&self, code: &str) -> CoreResult<Option<crate::LintRuleDocumentation>> {
        Ok(self
            .lint_rule_docs()?
            .into_iter()
            .find(|doc| doc.matches_code(code)))
    }
    fn export_lint(
        &self,
        _root: &Path,
        _rows: &[Diagnostic],
        _format: crate::LintFormat,
    ) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("export inspection"))
    }
    fn import_sarif(&self, _root: &Path, _text: &str) -> CoreResult<Vec<Diagnostic>> {
        Err(crate::CoreError::NotImplemented("read SARIF"))
    }
    /// Built-in CodeScanner rules and optional SDK-bundled tool detection.
    fn code_scanner_status(&self) -> crate::codescanner::CodeScannerAvailability {
        Default::default()
    }
    /// Run the security and compliance scanner over the configured targets.
    fn scan_code(
        &self,
        _request: &crate::codescanner::CodeScanRequest,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::codescanner::CodeScannerReport> {
        Err(crate::CoreError::NotImplemented("CodeScanner"))
    }
    /// Render a portable report with project-relative locations only.
    fn export_code_scan(
        &self,
        _root: &Path,
        _report: &crate::codescanner::CodeScannerReport,
        _format: crate::codescanner::CodeScannerFormat,
    ) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented(
            "CodeScanner report export",
        ))
    }
    fn whitescan_available(&self) -> bool {
        false
    }
    /// Static ArkGuard trusted-list analysis for the selected project modules.
    fn scan_whitescan(
        &self,
        _request: &crate::whitescan::WhiteScanRequest,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::whitescan::WhiteScanReport> {
        Err(crate::CoreError::NotImplemented("WhiteScan"))
    }
    /// Merge selected WhiteScan entries into an ArkGuard rule file without
    /// touching existing comments or unrelated directives.
    fn merge_whitescan_rules(
        &self,
        existing: &str,
        entries: &[crate::whitescan::WhiteScanEntry],
    ) -> String {
        crate::whitescan::merge_whitescan_rules(existing, entries)
    }
    /// Non-overlapping fixes against exactly this buffer, in UTF-16 source order.
    fn fix_document(&self, _path: &Path, _content: &str) -> CoreResult<Vec<crate::TextEdit>> {
        Err(crate::CoreError::NotImplemented("document fixes"))
    }
    fn complete(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
    ) -> CoreResult<Vec<CompletionItem>> {
        Ok(Vec::new())
    }
    /// Completions enriched with optional plugin-formatted `CodeLabel` segments.
    fn complete_labeled(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<(CompletionItem, Option<crate::CodeLabel>)>> {
        Ok(self
            .complete(path, content, pos)?
            .into_iter()
            .map(|item| (item, None))
            .collect())
    }
    fn hover(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
    ) -> CoreResult<Option<HoverInfo>> {
        Ok(None)
    }
    fn goto_definition(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
    ) -> CoreResult<Option<LocationLink>> {
        Ok(None)
    }
    /// Structured ArkTSDoc/hover documentation for Quick Documentation and the
    /// mouse hover card. Backends without structured docs fall back to `hover`.
    fn documentation(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<DocumentationInfo>> {
        Ok(self
            .hover(path, content, pos)?
            .map(DocumentationInfo::from_hover))
    }
    /// Resolve a symbol reference from inside documentation to its own doc.
    fn documentation_for_symbol(
        &self,
        _path: Option<&Path>,
        symbol: &str,
    ) -> CoreResult<Option<DocumentationInfo>> {
        let leaf = symbol
            .trim()
            .trim_start_matches("symbol:")
            .rsplit('.')
            .next()
            .unwrap_or_default();
        if leaf.is_empty() {
            return Ok(None);
        }
        let entries = match self.api_reference(leaf) {
            Ok(entries) => entries,
            Err(_) => return Ok(None),
        };
        Ok(entries
            .iter()
            .find(|entry| entry.site.label.eq_ignore_ascii_case(leaf))
            .map(DocumentationInfo::from_api))
    }
    /// Read-only source previews for Quick Definition (definition first, then
    /// implementations for the multi-implementation selector).
    fn quick_definition(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<QuickDefinition>> {
        let Some(link) = self.goto_definition(path, content, pos)? else {
            return Ok(Vec::new());
        };
        let label = link
            .file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        let language = LanguageId::builtin(&link.file)
            .map(|language| format!("{language:?}").to_ascii_lowercase())
            .unwrap_or_else(|| "arkts".into());
        Ok(vec![QuickDefinition {
            file: link.file,
            range: link.range,
            label,
            language,
            source: String::new(),
            line: link.range.start.line.saturating_add(1),
            kind: None,
        }])
    }
    /// Inferred type of the expression at the caret.
    fn type_info(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<TypeInfo>> {
        let Some(info) = self.hover(path, content, pos)? else {
            return Ok(None);
        };
        let type_name = info
            .contents
            .lines()
            .map(str::trim)
            .find(|line| {
                !line.is_empty()
                    && !line.starts_with("```")
                    && !line.starts_with('@')
                    && !line.starts_with('#')
            })
            .unwrap_or_default()
            .trim_matches('`')
            .to_owned();
        if type_name.is_empty() {
            return Ok(None);
        }
        Ok(Some(TypeInfo {
            expression: String::new(),
            type_name,
            signature: None,
            documentation: Some(info.contents),
            range: info.range,
        }))
    }
    fn implementations(
        &self,
        _path: &Path,
        _text: &str,
        _position: TextPosition,
    ) -> CoreResult<Vec<LocationLink>> {
        Ok(Vec::new())
    }
    fn references(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
        _include_declaration: bool,
    ) -> CoreResult<Vec<LocationLink>> {
        Ok(Vec::new())
    }
    /// References with usage kind and code-line context for Find Usages.
    /// Providers without richer data inherit `references`.
    fn reference_usages(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        include_declaration: bool,
    ) -> CoreResult<Vec<ReferenceUsage>> {
        Ok(self
            .references(path, content, pos, include_declaration)?
            .into_iter()
            .map(|link| ReferenceUsage::from_location(link, crate::UsageKind::Reference))
            .collect())
    }
    fn rename(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
        _new_name: &str,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        Ok(None)
    }
    /// Rename honoring optional comment/string and text occurrence scopes.
    /// Providers that cannot extend the search keep the exact rename result.
    fn rename_with_options(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
        new_name: &str,
        _options: RenameOptions,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        self.rename(path, content, pos, new_name)
    }
    /// Names and kinds of imported symbols from other open project buffers.
    /// The caller must explicitly opt in before sharing this context.
    fn completion_imports(&self, _path: &Path, _content: &str) -> String {
        String::new()
    }
    /// A single safe insertion for a currently unresolved identifier. None for
    /// bound symbols, ambiguous exports or providers without this capability.
    fn unambiguous_import(
        &self,
        _path: &Path,
        _content: &str,
        _position: crate::TextPosition,
    ) -> CoreResult<Option<crate::TextEdit>> {
        Ok(None)
    }
    fn code_actions(
        &self,
        _path: &Path,
        _content: &str,
        _range: TextRange,
    ) -> CoreResult<Vec<CodeAction>> {
        Ok(Vec::new())
    }
    fn signature_help(
        &self,
        _path: &Path,
        _content: &str,
        _pos: TextPosition,
    ) -> CoreResult<Option<SignatureHelp>> {
        Ok(None)
    }
    fn inlay_hints(
        &self,
        _path: &Path,
        _content: &str,
        _range: TextRange,
    ) -> CoreResult<Vec<InlayHint>> {
        Ok(Vec::new())
    }
    fn folding_ranges(&self, _path: &Path, _content: &str) -> CoreResult<Vec<FoldingRange>> {
        Ok(Vec::new())
    }
    /// Replace the host file inventory and invalidate outdated disk results.
    fn set_workspace_files(&self, _root: &Path, _paths: Vec<PathBuf>) {}
    /// Build the permission-filtered disk index. Run on a worker.
    fn index_workspace(&self) -> CoreResult<usize> {
        Ok(0)
    }
    /// Worker variant with task-scoped cancellation and optional progress.
    fn index_workspace_with_progress(&self, task: &crate::TaskContext) -> CoreResult<usize> {
        task.check()?;
        self.index_workspace()
    }
    /// Symbols in the current buffer, including unsaved edits.
    fn document_symbols(
        &self,
        _path: &Path,
        _content: &str,
    ) -> CoreResult<Vec<crate::OutlineSymbol>> {
        Ok(Vec::new())
    }
    /// Document symbols paired with optional plugin-formatted `CodeLabel` segments.
    fn document_symbols_labeled(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<(crate::OutlineSymbol, Option<crate::CodeLabel>)>> {
        Ok(self
            .document_symbols(path, content)?
            .into_iter()
            .map(|symbol| (symbol, None))
            .collect())
    }
    /// Compute a preview against one host-owned snapshot without editing buffers.
    fn refactor(
        &self,
        _path: &Path,
        _content: &str,
        _provider: &str,
        _range: TextRange,
        _parameter: &str,
    ) -> CoreResult<WorkspaceEdit> {
        Err(crate::CoreError::InvalidInput(
            "Refactoring unavailable".into(),
        ))
    }
    /// Reject stale or out-of-scope workspace edits before any buffer is modified.
    fn validate_workspace_edit(&self, _edit: &WorkspaceEdit) -> CoreResult<()> {
        Ok(())
    }
    fn workspace_symbols(&self, _query: &str) -> CoreResult<Vec<WorkspaceSymbol>> {
        Ok(Vec::new())
    }
    /// Workspace symbols paired with optional plugin-formatted `CodeLabel` segments.
    fn workspace_symbols_labeled(
        &self,
        query: &str,
    ) -> CoreResult<Vec<(WorkspaceSymbol, Option<crate::CodeLabel>)>> {
        Ok(self
            .workspace_symbols(query)?
            .into_iter()
            .map(|symbol| (symbol, None))
            .collect())
    }
    fn update_resource_index(&self, _entries: Vec<ResourceEntry>) {}
    fn shutdown(&self) -> CoreResult<()> {
        Ok(())
    }
}

/// 工程识别、持久化与文件树加载抽象接口（由 `crates/project` 实现）。
pub trait ProjectService: Send + Sync {
    fn arkui_x_health(
        &self,
        _tools: &crate::arkui_x::ArkUiXToolchainSettings,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::arkui_x::ArkUiXHealth> {
        Err(crate::CoreError::NotImplemented("arkui_x_health"))
    }

    fn create_arkui_x(
        &self,
        _config: &NewProjectConfig,
        _tools: &crate::arkui_x::ArkUiXToolchainSettings,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<ProjectInfo> {
        Err(crate::CoreError::NotImplemented("create_arkui_x"))
    }

    fn convert_arkui_x(
        &self,
        _root: &Path,
        _module: &str,
        _tools: &crate::arkui_x::ArkUiXToolchainSettings,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("convert_arkui_x"))
    }

    fn convert_arkui_x_for(
        &self,
        root: &Path,
        module: &str,
        target: &crate::arkui_x::ArkUiXPlatforms,
        tools: &crate::arkui_x::ArkUiXToolchainSettings,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<()> {
        if target.android && target.ios {
            self.convert_arkui_x(root, module, tools, cancel)
        } else {
            Err(crate::CoreError::NotImplemented(
                "single-platform conversion",
            ))
        }
    }

    fn cloud_project(&self) -> Option<&dyn crate::cloud::CloudProject> {
        None
    }
    fn needs_ohpm_migration(&self, _root: &Path) -> CoreResult<bool> {
        Ok(false)
    }
    fn review_transfer(
        &self,
        _root: &Path,
        _request: &crate::transfer::ProjectTransfer,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::transfer::TransferReview> {
        Err(crate::CoreError::NotImplemented("project transfer"))
    }
    fn apply_transfer(
        &self,
        _root: &Path,
        _review: &crate::transfer::TransferReview,
        _choices: &[crate::transfer::TransferChoice],
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::transfer::TransferReport> {
        Err(crate::CoreError::NotImplemented("project transfer"))
    }
    fn name(&self) -> &'static str;
    /// Validate module SysCap/RPCID inputs before launching a build.
    fn validate_syscap(
        &self,
        _request: &BuildRequest,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<()> {
        Ok(())
    }
    fn detect_project(&self, workspace_root: &Path) -> CoreResult<ProjectInfo>;
    /// Hosts without reliable native folder selection can provide a default project directory.
    fn project_directory(&self) -> Option<&Path> {
        None
    }
    /// List the immediate child directories, without indexing projects or reading their files.
    fn child_directories(&self, _parent: &Path) -> CoreResult<Vec<PathBuf>> {
        Err(crate::CoreError::NotImplemented("directory browser"))
    }
    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>>;
    /// Best-effort badge for a recent project, without opening or indexing it.
    fn project_template_hint(&self, _root: &Path) -> Option<ProjectTemplateKind> {
        None
    }
    /// Detect Stage or FA from an entry module without guessing for unknown layouts.
    fn project_model(&self, _project: &ProjectInfo) -> Option<crate::ProjectModel> {
        None
    }
    fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()>;
    fn list_project_files(&self, workspace_root: &Path) -> CoreResult<Vec<ProjectTreeItem>>;
    /// Inventory that skips descending into unloaded module roots while keeping
    /// the module directory rows visible in the tree.
    fn list_project_files_excluding(
        &self,
        workspace_root: &Path,
        excluded_roots: &[PathBuf],
    ) -> CoreResult<Vec<ProjectTreeItem>> {
        Ok(self
            .list_project_files(workspace_root)?
            .into_iter()
            .filter(|item| {
                let path = workspace_root.join(&item.relative_path);
                !excluded_roots
                    .iter()
                    .any(|root| path.as_path() != root.as_path() && path.starts_with(root))
            })
            .collect())
    }
    /// Direct children, with the same root-relative paths as the full inventory.
    /// An empty directory path selects the workspace root.
    fn list_project_children(
        &self,
        root: &Path,
        relative_dir: &Path,
        _show_excluded: bool,
    ) -> CoreResult<Vec<ProjectTreeItem>> {
        Ok(self
            .list_project_files(root)?
            .into_iter()
            .filter(|item| {
                Path::new(item.parent_relative_path.as_deref().unwrap_or_default()) == relative_dir
            })
            .collect())
    }
    fn external_library_roots(
        &self,
        _root: &Path,
        _tools: &ToolchainSettings,
    ) -> CoreResult<Vec<crate::ExternalLibraryRoot>> {
        Ok(Vec::new())
    }
    /// List one level under a read-only root returned by external_library_roots.
    fn list_library_children(
        &self,
        _library_root: &Path,
        _relative_dir: &Path,
    ) -> CoreResult<Vec<ProjectTreeItem>> {
        Ok(Vec::new())
    }
    /// Pairs of source and destination paths, relative to a single workspace
    /// root. A move may also rename entries. Never overwrite existing files.
    fn transfer_project_entries(
        &self,
        _root: &Path,
        _entries: &[(PathBuf, PathBuf)],
        _copy: bool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("project transfer"))
    }
    /// Preflight the entire selection before removing any entry.
    fn delete_project_entries(&self, root: &Path, entries: &[PathBuf]) -> CoreResult<()> {
        match entries {
            [one] => self.delete_project_entry(root, one),
            [] => Ok(()),
            _ => Err(crate::CoreError::NotImplemented("batch deletion")),
        }
    }
    fn read_project_file(&self, file_path: &Path) -> CoreResult<String>;
    /// Read the raw bytes of a project file in one snapshot. Encoding
    /// detection and reload must resolve and decode the same bytes.
    fn read_project_file_bytes(&self, file_path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(file_path)
    }
    fn write_project_file(&self, file_path: &Path, content: &str) -> CoreResult<()>;
    /// Write raw bytes to a project file. UTF-8 content (including a UTF-8
    /// BOM) delegates to `write_project_file` so existing service wrappers
    /// keep intercepting saves; byte-only services override this directly.
    fn write_project_file_bytes(&self, file_path: &Path, content: &[u8]) -> CoreResult<()> {
        let text = std::str::from_utf8(content).map_err(|err| {
            crate::CoreError::InvalidInput(format!(
                "cannot write non-UTF-8 project file bytes to {}: {err}",
                file_path.display()
            ))
        })?;
        self.write_project_file(file_path, text)
    }
    /// Save a tracked document through the project's local-history write
    /// path so its pre-save bytes are recorded before the file changes.
    /// Services that only implement the legacy text history API keep working
    /// for UTF-8 content; byte-aware services override this for every
    /// encoding.
    fn write_history_bytes_document(
        &self,
        root: &Path,
        path: &Path,
        content: &[u8],
    ) -> CoreResult<()> {
        let relative = crate::path::to_posix_rel_path(Path::new(""), path)
            .filter(|path| !path.is_empty())
            .ok_or_else(|| {
                crate::CoreError::InvalidInput("Expected project-relative file".into())
            })?;
        if let Ok(text) = std::str::from_utf8(content) {
            return self.write_history_document(root, path, text);
        }
        self.write_project_file_bytes(&root.join(relative), content)
    }
    /// Encoding-aware variant of [`Self::write_history_bytes_document`].
    /// `encoding` describes the document bytes before the save when the
    /// service can recover a legacy text encoding; the default falls back to
    /// automatic byte detection in byte-aware services.
    fn write_history_encoded_document(
        &self,
        root: &Path,
        path: &Path,
        content: &[u8],
        _encoding: crate::FileEncoding,
    ) -> CoreResult<()> {
        self.write_history_bytes_document(root, path, content)
    }
    fn prepare_resource(
        &self,
        _root: &Path,
        _edit: &crate::ResourceEdit,
    ) -> CoreResult<crate::source::SourceChange> {
        Err(crate::CoreError::NotImplemented("resource preview"))
    }
    fn apply_source_plan(
        &self,
        _root: &Path,
        _plan: &crate::source::SourcePlan,
        _undo: bool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("source changes"))
    }
    fn rename_project_file(&self, old_path: &Path, new_path: &Path) -> CoreResult<()>;
    fn create_project_entry(
        &self,
        workspace_root: &Path,
        relative_path: &Path,
        is_dir: bool,
    ) -> CoreResult<()>;
    /// Check the complete relative output set before looking up formatting configuration.
    fn validate_template_targets(&self, _root: &Path, _files: &[PathBuf]) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented(
            "validate_template_targets",
        ))
    }
    /// Revalidate and publish the template and optional siblings without replacing existing files.
    fn create_template_files(&self, _root: &Path, _files: &[(PathBuf, String)]) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("create_template_files"))
    }
    /// Create a new resource descriptor, including missing qualifier directories.
    fn create_resource_file(
        &self,
        _root: &Path,
        _relative: &Path,
        _content: &str,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("create_resource_file"))
    }
    fn delete_project_entry(&self, workspace_root: &Path, relative_path: &Path) -> CoreResult<()>;
    fn index_resources(&self, workspace_root: &Path) -> CoreResult<Vec<ResourceEntry>>;
    /// Inspect static resource usage in saved project files.
    fn unused_resources(&self, _root: &Path) -> CoreResult<Vec<crate::UnusedResource>> {
        Ok(Vec::new())
    }
    /// Worker variant with task-scoped cancellation and optional progress.
    fn unused_resources_with_progress(
        &self,
        root: &Path,
        task: &crate::TaskContext,
    ) -> CoreResult<Vec<crate::UnusedResource>> {
        task.check()?;
        self.unused_resources(root)
    }
    /// Recheck the selected revisions and references. Return the recovery directory.
    fn clean_unused_resources(
        &self,
        _root: &Path,
        _selected: &[crate::UnusedResource],
    ) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("resource cleanup"))
    }
    fn extract_outline(&self, file_path: &Path, content: &str) -> CoreResult<Vec<OutlineSymbol>>;
    /// Extract members for a saved source file without exposing file reads to the UI.
    fn project_file_outline(&self, path: &Path) -> CoreResult<Vec<OutlineSymbol>> {
        let content = self.read_project_file(path)?;
        self.extract_outline(path, &content)
    }
    /// Directory holding user scratch files outside any workspace.
    fn scratch_directory(&self) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("scratch files"))
    }
    fn list_scratch_files(&self) -> CoreResult<Vec<ScratchFile>> {
        Ok(Vec::new())
    }
    fn create_scratch_file(&self, _name: &str) -> CoreResult<ScratchFile> {
        Err(crate::CoreError::NotImplemented("scratch files"))
    }
    fn rename_scratch_file(&self, _path: &Path, _new_name: &str) -> CoreResult<ScratchFile> {
        Err(crate::CoreError::NotImplemented("scratch files"))
    }
    fn delete_scratch_file(&self, _path: &Path) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("scratch files"))
    }
    fn load_run_configurations(&self, _root: &Path) -> CoreResult<Option<RunConfigurations>> {
        Ok(None)
    }
    fn save_run_configurations(
        &self,
        _root: &Path,
        _profiles: &RunConfigurations,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("save run configurations"))
    }
    fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings>;
    fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()>;
    fn load_watches(&self, _root: &Path) -> CoreResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn save_watches(&self, _root: &Path, _expressions: &[String]) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("save watches"))
    }
    /// Per-project line/symbolic breakpoints and exception pause preferences.
    fn load_breakpoints(&self, _root: &Path) -> CoreResult<crate::DebugBreakpoints> {
        Ok(Default::default())
    }
    /// Replace the workspace breakpoint and exception preferences in one transaction.
    fn save_breakpoints(&self, _root: &Path, _state: &crate::DebugBreakpoints) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("save breakpoints"))
    }
    fn project_directory_exists(&self, _root: &Path) -> bool {
        true
    }
    fn samples(&self, _refresh: bool) -> CoreResult<Vec<crate::SampleProject>> {
        Ok(Vec::new())
    }
    fn sample_readme(&self, _sample: &crate::SampleProject) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("sample documentation"))
    }
    fn clone_sample(
        &self,
        _sample: &crate::SampleProject,
        _parent: &Path,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("sample import"))
    }
    fn load_welcome(&self) -> CoreResult<crate::WelcomeSettings> {
        Ok(Default::default())
    }
    fn save_welcome(&self, _value: &crate::WelcomeSettings) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("welcome settings"))
    }
    fn load_theme(&self) -> CoreResult<crate::ThemeSettings> {
        let mode = match self.load_welcome()?.dark {
            None => crate::ThemeMode::System,
            Some(true) => crate::ThemeMode::Dark,
            Some(false) => crate::ThemeMode::Light,
        };
        Ok(crate::ThemeSettings {
            mode,
            ..Default::default()
        })
    }
    fn save_theme(&self, _settings: &crate::ThemeSettings) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("theme settings"))
    }
    /// Return None if the same file revision is already displayed.
    fn read_theme(
        &self,
        _path: &Path,
        _known: Option<(std::time::SystemTime, u64)>,
    ) -> CoreResult<Option<crate::ThemeUpdate>> {
        Err(crate::CoreError::NotImplemented("theme import"))
    }
    fn export_theme(&self, _path: &Path, _data: &crate::ThemeDocument) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("theme export"))
    }
    fn load_preferences(&self) -> CoreResult<crate::IdePreferences> {
        Ok(Default::default())
    }
    /// Read a bounded JSON document or single-entry ZIP into a reviewable selection.
    fn read_ide_settings(&self, _path: &Path) -> CoreResult<crate::PortableIdeSettings> {
        Err(crate::CoreError::NotImplemented("read_ide_settings"))
    }
    /// Export only the supplied groups to a new file, refusing replacement.
    fn write_ide_settings(
        &self,
        _path: &Path,
        _settings: &crate::PortableIdeSettings,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("write_ide_settings"))
    }
    /// Read one bounded inspection profile JSON document for preview.
    fn read_inspection_profile(
        &self,
        _path: &Path,
    ) -> CoreResult<crate::InspectionProfileDocument> {
        Err(crate::CoreError::NotImplemented(
            "inspection profile import",
        ))
    }
    /// Export one validated inspection profile JSON document to a chosen file.
    fn write_inspection_profile(
        &self,
        _path: &Path,
        _profile: &crate::InspectionProfileDocument,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented(
            "inspection profile export",
        ))
    }
    fn save_preferences(&self, _prefs: &crate::IdePreferences) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("IDE preferences"))
    }
    fn obfuscation(
        &self,
        _root: &Path,
        _module: &str,
        _file: usize,
    ) -> CoreResult<crate::Obfuscation> {
        Err(crate::CoreError::NotImplemented("ArkGuard"))
    }
    fn obfuscation_for_mode(
        &self,
        root: &Path,
        module: &str,
        file: usize,
        mode: &str,
    ) -> CoreResult<crate::Obfuscation> {
        if mode == "release" {
            self.obfuscation(root, module, file)
        } else {
            Err(crate::CoreError::NotImplemented("Custom ArkGuard mode"))
        }
    }
    fn save_obfuscation(
        &self,
        _root: &Path,
        _draft: &crate::Obfuscation,
    ) -> CoreResult<crate::Obfuscation> {
        Err(crate::CoreError::NotImplemented("ArkGuard"))
    }
    fn release_plan(&self, _root: &Path, _product: &str) -> CoreResult<crate::ReleasePlan> {
        Err(crate::CoreError::NotImplemented("Release"))
    }
    fn release_plan_for_mode(
        &self,
        root: &Path,
        product: &str,
        mode: &str,
    ) -> CoreResult<crate::ReleasePlan> {
        if mode == "release" {
            self.release_plan(root, product)
        } else {
            Err(crate::CoreError::NotImplemented("Custom release mode"))
        }
    }
    fn project_structure(&self, _root: &Path) -> CoreResult<crate::ProjectStructureSnapshot> {
        Err(crate::CoreError::NotImplemented("project structure"))
    }
    fn save_project_structure(
        &self,
        _root: &Path,
        _draft: &crate::ProjectStructureSnapshot,
    ) -> CoreResult<crate::ProjectStructureSnapshot> {
        Err(crate::CoreError::NotImplemented("project structure"))
    }
    /// Archived release mapping sets under `build/releases`, newest first.
    fn archived_releases(&self, _root: &Path) -> CoreResult<Vec<crate::ArchivedRelease>> {
        Ok(Vec::new())
    }
    /// Unstripped native `.so` debug symbols associated with a release archive.
    fn release_symbol_dir(&self, _root: &Path, directory: &Path) -> Option<PathBuf> {
        let mut candidates = vec![directory.join("symbols")];
        if let Some(parent) = directory.parent() {
            candidates.push(parent.join("symbols"));
        }
        candidates.into_iter().find(|path| {
            path.symlink_metadata()
                .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
        })
    }
    fn preview_presets(&self, _root: &Path) -> CoreResult<Vec<crate::PreviewPreset>> {
        Ok(Vec::new())
    }
    fn save_preview_presets(
        &self,
        _root: &Path,
        _presets: &[crate::PreviewPreset],
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("preview profiles"))
    }
    /// Recent HDC socket addresses in this local profile, newest first.
    fn wireless_history(&self) -> CoreResult<Vec<String>> {
        Err(crate::CoreError::NotImplemented("wireless history"))
    }
    fn save_wireless_history(&self, _addresses: &[String]) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("wireless history"))
    }
    fn load_keymap(&self) -> CoreResult<crate::KeymapSettings> {
        Ok(crate::KeymapSettings::default())
    }
    fn save_keymap(&self, _settings: &crate::KeymapSettings) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("save_keymap"))
    }
    /// Application-wide tool window layouts, absent until the first save.
    fn load_layouts(&self) -> CoreResult<Option<crate::LayoutSettings>> {
        Ok(None)
    }
    /// Returns the committed snapshot with its new revision. A stale draft
    /// returns `Ok(None)` so the caller can reload without overwriting changes.
    fn save_layouts(
        &self,
        _settings: &crate::LayoutSettings,
    ) -> CoreResult<Option<crate::LayoutSettings>> {
        Err(crate::CoreError::NotImplemented("save_layouts"))
    }
    fn load_workspace_session(&self, _root: &Path) -> CoreResult<Option<crate::WorkspaceSession>> {
        Ok(None)
    }
    fn save_workspace_session(
        &self,
        _root: &Path,
        _session: &crate::WorkspaceSession,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("save_workspace_session"))
    }

    /// Persistent mnemonic/described bookmarks for a workspace, ordered by location.
    fn load_bookmarks(&self, _root: &Path) -> CoreResult<Vec<Bookmark>> {
        Ok(Vec::new())
    }
    /// Replace the workspace bookmark collection in one transaction.
    fn save_bookmarks(&self, _root: &Path, _bookmarks: &[Bookmark]) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("save_bookmarks"))
    }
    /// Persistent named bookmark lists, target list, and group collapse state.
    fn load_bookmark_lists(&self, _root: &Path) -> CoreResult<BookmarkWorkspaceLists> {
        Ok(BookmarkWorkspaceLists::default())
    }
    /// Replace persisted named bookmark lists and group collapse state in one transaction.
    fn save_bookmark_lists(&self, _root: &Path, _lists: &BookmarkWorkspaceLists) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("save_bookmark_lists"))
    }

    fn load_ui_locale(&self) -> CoreResult<Option<String>>;
    fn save_ui_locale(&self, locale: Option<&str>) -> CoreResult<()>;
    fn load_log_level(&self) -> CoreResult<Option<String>>;
    fn save_log_level(&self, level: LogRecordLevel) -> CoreResult<()>;
    fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings>;
    /// Hosts may restrict file and directory inspection to a sandbox.
    fn validate_toolchain_path(
        &self,
        kind: crate::path::PathKind,
        raw: &str,
    ) -> crate::path::PathValidation {
        kind.validate(raw)
    }
    fn picker_directory(&self, raw: &str) -> Option<PathBuf> {
        let path = crate::path::expand_user_input_path(raw);
        if path.as_os_str().is_empty() {
            return None;
        }
        if path.is_dir() {
            Some(path)
        } else {
            path.parent().filter(|p| p.is_dir()).map(Path::to_owned)
        }
    }
    fn normalize_toolchain_settings(&self, settings: ToolchainSettings) -> ToolchainSettings {
        settings
    }
    fn sdk_version_paths(
        &self,
        tools: &mut ToolchainSettings,
        root: &Path,
        _version: &SdkInstalledVersion,
    ) {
        tools.sdk_path = Some(root.display().to_string());
    }

    fn diagnose_environment(
        &self,
        _settings: &ToolchainSettings,
        _registry: Option<&str>,
        _proxy: Option<&str>,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::EnvironmentReport> {
        Err(crate::CoreError::NotImplemented("environment diagnostics"))
    }
    fn export_diagnostics(
        &self,
        _report: &crate::EnvironmentReport,
        _logs: &[String],
        _archive: &Path,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("diagnostic archive"))
    }
    fn analyze_ohpm(&self, _root: &Path) -> CoreResult<crate::OhpmAnalysis> {
        Err(crate::CoreError::NotImplemented("OHPM dependency analysis"))
    }
    fn pin_ohpm_version(
        &self,
        _root: &Path,
        _conflict: &crate::OhpmVersionConflict,
        _version: &str,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("OHPM version override"))
    }
    /// Current Hvigor/OHPM modelVersion declarations and supported migration targets.
    fn migration_model_versions(
        &self,
        _root: &Path,
    ) -> CoreResult<crate::migration::MigrationModelVersions> {
        Err(crate::CoreError::NotImplemented("migration model versions"))
    }
    /// Build a reviewable migration plan of configuration, dependency and model changes.
    fn plan_migration(
        &self,
        _request: &crate::migration::MigrationPlanRequest,
    ) -> CoreResult<crate::migration::MigrationPlan> {
        Err(crate::CoreError::NotImplemented("migration plan"))
    }
    /// Apply reviewed changes atomically after verifying every file still matches.
    fn apply_migration(
        &self,
        _root: &Path,
        _changes: &[crate::migration::MigrationChange],
    ) -> CoreResult<crate::migration::MigrationApplyReport> {
        Err(crate::CoreError::NotImplemented("migration apply"))
    }
    fn watch_workspace(&self, workspace_root: &Path) -> CoreResult<()>;
    fn watch_folders(&self, folders: &[PathBuf]) -> CoreResult<()> {
        match folders {
            [root] => self.watch_workspace(root),
            _ => Err(crate::CoreError::NotImplemented("watch multiple folders")),
        }
    }
    /// Native Git only. Extra folders never expand plugin workspace grants.
    fn git_roots(&self, folders: &[PathBuf]) -> CoreResult<Vec<PathBuf>> {
        let mut roots = Vec::new();
        for root in folders {
            if self.git_branch(root)?.is_some() {
                roots.push(root.clone());
            }
        }
        Ok(roots)
    }
    fn git_init(&self, _folder: &Path) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("git init"))
    }
    fn take_workspace_changed(&self) -> bool;
    /// Consume the same notifications as `take_workspace_changed`. None means
    /// no event, and an empty batch means the affected files are unknown.
    fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
        self.take_workspace_changed().then(Vec::new)
    }
    /// Consume coalesced source and resource writes, excluding build output.
    fn take_preview_changed(&self) -> bool {
        false
    }
    /// Index and ref events do not require re-scanning the entire project.
    fn take_git_changed(&self) -> bool {
        false
    }
    fn resolve_resource(
        &self,
        workspace_root: &Path,
        resource_expr: &str,
    ) -> CoreResult<Option<String>>;
    fn kit_catalog(&self, _sdk: &Path) -> CoreResult<crate::kit::KitCatalog> {
        Err(crate::CoreError::NotImplemented("Kit catalog"))
    }
    fn kit_plan(
        &self,
        _target: &crate::kit::KitTarget,
        _snippet: &crate::kit::KitSnippet,
    ) -> CoreResult<crate::kit::KitPlan> {
        Err(crate::CoreError::NotImplemented("Kit applicability"))
    }
    /// Writes only after the user explicitly confirms the named registry.
    fn ohpm_repository(&self, _root: &Path, _registry: &str, _confirm: bool) -> CoreResult<bool> {
        Err(crate::CoreError::NotImplemented("OHPM registry"))
    }
    fn list_ohpm_modules(&self, _workspace_root: &Path) -> CoreResult<Vec<OhpmModuleDeps>> {
        Ok(Vec::new())
    }
    fn update_ohpm_dependency(
        &self,
        _oh_package_path: &Path,
        _package_name: &str,
        _version: Option<&str>,
    ) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("oh-package.json5 update"))
    }
    fn search_ohpm_registry(
        &self,
        _custom_host: Option<&str>,
        _keywords: &str,
        _page: u32,
    ) -> CoreResult<OhpmSearchResult> {
        Err(crate::CoreError::NotImplemented("ohpm registry search"))
    }
    fn search_ohpm_registry_in(
        &self,
        _dir: &Path,
        custom_host: Option<&str>,
        keywords: &str,
        page: u32,
    ) -> CoreResult<OhpmSearchResult> {
        self.search_ohpm_registry(custom_host, keywords, page)
    }
    /// Read the registry's category tree and categorized package metadata
    /// through the configured OHPM registry and project `.ohpmrc`.
    /// Implementations must apply the same transport and credential rules as
    /// registry search. A registry without category metadata returns
    /// `available = false` instead of an error, so the UI can keep keyword
    /// search working and show a hint.
    fn fetch_ohpm_categories(
        &self,
        _dir: &Path,
        _custom_host: Option<&str>,
    ) -> CoreResult<OhpmCategoryCatalog> {
        Ok(OhpmCategoryCatalog::default())
    }
    /// Read registered package metadata (currently the declared source
    /// repository) through the configured OHPM registry and project `.ohpmrc`.
    /// Implementations must apply the same transport and credential rules as
    /// registry search and must not fall back to the registry detail page.
    fn fetch_ohpm_package_detail(
        &self,
        _dir: &Path,
        _custom_host: Option<&str>,
        _package_name: &str,
    ) -> CoreResult<OhpmPackageDetail> {
        Err(crate::CoreError::NotImplemented("ohpm package detail"))
    }
    /// Read the changelog declared by the selected package version through
    /// the configured OHPM registry and project `.ohpmrc`. `version` selects
    /// the version metadata; `None` lets the registry choose its latest.
    /// `language` selects localized changelog metadata when available.
    fn fetch_ohpm_package_changelog(
        &self,
        _dir: &Path,
        _custom_host: Option<&str>,
        _package_name: &str,
        _version: Option<&str>,
        _language: Option<&str>,
    ) -> CoreResult<OhpmPackageChangelog> {
        Err(crate::CoreError::NotImplemented("ohpm package changelog"))
    }
    /// Read the README declared by the selected package version through the
    /// configured OHPM registry and project `.ohpmrc`. `version` selects the
    /// version metadata; `None` lets the registry choose its latest.
    /// `language` selects localized README metadata when available.
    fn fetch_ohpm_package_readme(
        &self,
        _dir: &Path,
        _custom_host: Option<&str>,
        _package_name: &str,
        _version: Option<&str>,
        _language: Option<&str>,
    ) -> CoreResult<OhpmPackageReadme> {
        Err(crate::CoreError::NotImplemented("ohpm package readme"))
    }
    fn update_ohpm_dependency_scoped(
        &self,
        oh_package_path: &Path,
        scope: OhpmDepScope,
        package_name: &str,
        version: Option<&str>,
    ) -> CoreResult<PathBuf> {
        let _ = scope;
        self.update_ohpm_dependency(oh_package_path, package_name, version)
    }
    fn load_ohpm_custom_host(&self) -> CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_ohpm_custom_host(&self, _host: Option<&str>) -> CoreResult<()> {
        Ok(())
    }
    fn remove_recent_project(&self, _root: &Path) -> CoreResult<()> {
        Ok(())
    }
    /// Recheck the selected paths and forget only recent entries that no longer exist.
    /// This never removes a project directory or its local history.
    fn remove_missing_recent_projects(&self, _paths: &[PathBuf]) -> CoreResult<Vec<PathBuf>> {
        Err(crate::CoreError::NotImplemented("clean recent projects"))
    }
    /// Start the host's terminal in an existing project directory without opening the IDE workspace.
    fn open_project_terminal(&self, _root: &Path) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("project terminal"))
    }
    fn add_module(
        &self,
        _root: &Path,
        _config: &crate::NewModuleConfig,
    ) -> CoreResult<crate::ScaffoldResult> {
        Err(crate::CoreError::NotImplemented("add module"))
    }
    fn add_page(
        &self,
        _root: &Path,
        _config: &crate::NewPageConfig,
    ) -> CoreResult<crate::ScaffoldResult> {
        Err(crate::CoreError::NotImplemented("add page"))
    }
    fn add_widget(
        &self,
        _root: &Path,
        _config: &crate::NewWidgetConfig,
    ) -> CoreResult<crate::ScaffoldResult> {
        Err(crate::CoreError::NotImplemented("add service widget"))
    }
    /// Read the editor buffer, including unsaved changes.
    fn read_manifest(
        &self,
        _kind: crate::ManifestKind,
        _source: &str,
    ) -> CoreResult<serde_json::Value> {
        Err(crate::CoreError::NotImplemented("read manifest"))
    }
    /// Return validated source without writing the buffer to disk.
    fn patch_manifest(
        &self,
        _kind: crate::ManifestKind,
        _source: &str,
        _edited: &serde_json::Value,
    ) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("patch manifest"))
    }
    fn manifest_catalog(&self, _file: &Path, _sdk: &Path) -> CoreResult<crate::ManifestCatalog> {
        Ok(crate::ManifestCatalog::default())
    }
    fn add_worker(
        &self,
        _root: &Path,
        _config: &crate::NewWorkerConfig,
    ) -> CoreResult<crate::ScaffoldResult> {
        Err(crate::CoreError::NotImplemented("add worker"))
    }
    fn add_startup_task(
        &self,
        _root: &Path,
        _config: &crate::NewStartupTaskConfig,
    ) -> CoreResult<crate::ScaffoldResult> {
        Err(crate::CoreError::NotImplemented("add startup_task"))
    }
    fn add_insight_intent(
        &self,
        _root: &Path,
        _config: &crate::NewInsightIntentConfig,
    ) -> CoreResult<crate::ScaffoldResult> {
        Err(crate::CoreError::NotImplemented("add insight_intent"))
    }
    fn add_ability(
        &self,
        _root: &Path,
        _config: &crate::NewAbilityConfig,
    ) -> CoreResult<crate::ScaffoldResult> {
        Err(crate::CoreError::NotImplemented("add ability"))
    }
    /// Cancellable variants used by the creation dialogs. Hosts may keep the
    /// default which delegates to the synchronous method after a cancel check.
    fn add_module_with_progress(
        &self,
        root: &Path,
        config: &crate::NewModuleConfig,
        task: &crate::TaskContext,
    ) -> CoreResult<crate::ScaffoldResult> {
        task.check()?;
        self.add_module(root, config)
    }
    fn add_page_with_progress(
        &self,
        root: &Path,
        config: &crate::NewPageConfig,
        task: &crate::TaskContext,
    ) -> CoreResult<crate::ScaffoldResult> {
        task.check()?;
        self.add_page(root, config)
    }
    fn add_ability_with_progress(
        &self,
        root: &Path,
        config: &crate::NewAbilityConfig,
        task: &crate::TaskContext,
    ) -> CoreResult<crate::ScaffoldResult> {
        task.check()?;
        self.add_ability(root, config)
    }
    fn add_widget_with_progress(
        &self,
        root: &Path,
        config: &crate::NewWidgetConfig,
        task: &crate::TaskContext,
    ) -> CoreResult<crate::ScaffoldResult> {
        task.check()?;
        self.add_widget(root, config)
    }
    /// Create a Kit helper class such as AVSession in the selected module.
    fn add_kit(
        &self,
        _root: &Path,
        _config: &crate::NewKitConfig,
    ) -> CoreResult<crate::ScaffoldResult> {
        Err(crate::CoreError::NotImplemented("add kit"))
    }
    fn add_kit_with_progress(
        &self,
        root: &Path,
        config: &crate::NewKitConfig,
        task: &crate::TaskContext,
    ) -> CoreResult<crate::ScaffoldResult> {
        task.check()?;
        self.add_kit(root, config)
    }
    /// Add a Node-API C++ library and its ArkTS declarations to a module.
    fn add_napi(
        &self,
        _root: &Path,
        _config: &crate::NewNapiConfig,
    ) -> CoreResult<crate::ScaffoldResult> {
        Err(crate::CoreError::NotImplemented("add napi"))
    }
    fn add_napi_with_progress(
        &self,
        root: &Path,
        config: &crate::NewNapiConfig,
        task: &crate::TaskContext,
    ) -> CoreResult<crate::ScaffoldResult> {
        task.check()?;
        self.add_napi(root, config)
    }
    fn create_project_with_entry(
        &self,
        _config: &NewProjectConfig,
        _source: &str,
    ) -> CoreResult<ProjectInfo> {
        Err(crate::CoreError::NotImplemented("custom project template"))
    }

    /// Include read-only SDKs bundled with an IDE, without exposing them as uninstallable packages.
    /// API levels and installation health using the same checks as Diagnose.
    fn project_sdk_health(&self, _root: &Path) -> Vec<(u32, crate::HealthStatus)> {
        Vec::new()
    }

    fn project_sdk_versions(&self, _root: &Path) -> Vec<crate::ProjectSdkVersion> {
        Vec::new()
    }
    /// Optional cached device share snapshot with explicit source and update
    /// time. Hosts must return local data without network I/O so offline project
    /// creation is never blocked.
    fn api_version_distribution(&self, _runtime_os: &str) -> Option<crate::ApiVersionDistribution> {
        None
    }
    /// Check a draft without reserving a folder. Creation validates it again.
    fn project_input_error(&self, _config: &NewProjectConfig) -> Option<crate::ProjectInputError> {
        None
    }
    /// Load declarative presets from a user-selected directory, file or HTTPS URL.
    fn project_templates(&self, _source: &str) -> CoreResult<Vec<crate::ProjectTemplateMeta>> {
        Err(crate::CoreError::NotImplemented("project_templates"))
    }
    fn project_templates_with_progress(
        &self,
        source: &str,
        task: &crate::TaskContext,
    ) -> CoreResult<Vec<crate::ProjectTemplateMeta>> {
        task.check()?;
        self.project_templates(source)
    }
    fn create_project(&self, _config: &NewProjectConfig) -> CoreResult<ProjectInfo> {
        Err(crate::CoreError::NotImplemented("create project template"))
    }
    /// Cancellable project creation used by the asynchronous wizard.
    fn create_project_with_progress(
        &self,
        config: &NewProjectConfig,
        task: &crate::TaskContext,
    ) -> CoreResult<ProjectInfo> {
        task.check()?;
        self.create_project(config)
    }
    fn create_project_with_entry_with_progress(
        &self,
        config: &NewProjectConfig,
        source: &str,
        task: &crate::TaskContext,
    ) -> CoreResult<ProjectInfo> {
        task.check()?;
        self.create_project_with_entry(config, source)
    }
    /// Create an Empty Ability project from a declarative v2 template. The
    /// files use workspace-relative slash paths and are applied after the base
    /// scaffold so templates can add modules or override build configuration.
    fn create_project_with_files_with_progress(
        &self,
        _config: &NewProjectConfig,
        _source: Option<&str>,
        _files: &[(String, String)],
        _task: &crate::TaskContext,
    ) -> CoreResult<ProjectInfo> {
        Err(crate::CoreError::NotImplemented(
            "multi-file project template",
        ))
    }
    /// Write a validated set of new scaffold files into an existing workspace.
    /// Parent directories are created; existing paths and symlinks are refused.
    fn create_scaffold_files(&self, _root: &Path, _files: &[(String, String)]) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("scaffold files"))
    }
    fn search_workspace_text(
        &self,
        _workspace_root: &Path,
        _query: &str,
        _case_sensitive: bool,
        _limit: usize,
    ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
        Ok(Vec::new())
    }
    fn search_workspace(
        &self,
        root: &Path,
        options: &crate::WorkspaceSearchOptions,
    ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
        if options.scope.is_some()
            || options.use_regex
            || options.whole_word
            || !options.include_globs.is_empty()
            || !options.exclude_globs.is_empty()
            || !options.respect_gitignore
            || options.lexical_scope.requires_lexical_ranges()
        {
            return Err(crate::CoreError::NotImplemented(
                "advanced workspace search",
            ));
        }
        self.search_workspace_text(root, &options.query, options.case_sensitive, options.limit)
    }
    /// Find against the latest editor snapshots, without writing the files.
    fn search_workspace_buffers(
        &self,
        root: &Path,
        options: &crate::WorkspaceSearchOptions,
        buffers: &std::collections::BTreeMap<std::path::PathBuf, String>,
    ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
        if !buffers.is_empty() {
            return Err(crate::CoreError::NotImplemented(
                "search with modified buffers",
            ));
        }
        self.search_workspace(root, options)
    }

    /// Resolve one displayed search hit against the current editor buffer
    /// or disk. None means the original match can no longer be located.
    fn workspace_search_line(
        &self,
        _root: &Path,
        _options: &crate::WorkspaceSearchOptions,
        _hit: &WorkspaceSearchMatch,
        _buffer: Option<&str>,
    ) -> CoreResult<Option<String>> {
        Err(crate::CoreError::NotImplemented("copy search result line"))
    }

    fn preview_workspace_replace(
        &self,
        _root: &Path,
        _request: &crate::WorkspaceReplaceRequest,
    ) -> CoreResult<crate::WorkspaceReplacePreview> {
        Err(crate::CoreError::NotImplemented(
            "preview workspace replace",
        ))
    }
    fn replace_workspace_text(
        &self,
        _root: &Path,
        _request: &crate::WorkspaceReplaceRequest,
        _preview: &crate::WorkspaceReplacePreview,
    ) -> CoreResult<crate::WorkspaceReplaceReport> {
        Err(crate::CoreError::NotImplemented("workspace replace"))
    }
    fn resource_catalog(&self, _root: &Path) -> CoreResult<crate::ResourceCatalog> {
        Err(crate::CoreError::NotImplemented("resource catalog"))
    }
    /// Persist an empty column for one source set without inventing a resource.
    fn add_resource_qualifier(
        &self,
        _root: &Path,
        _directory: &Path,
        _qualifier: &str,
    ) -> CoreResult<std::path::PathBuf> {
        Err(crate::CoreError::NotImplemented("add resource qualifier"))
    }
    /// Import one selected image into an indexed directory. Never replace an asset.
    fn import_resource_media(
        &self,
        _root: &Path,
        _directory: &Path,
        _qualifier: &str,
        _source: &Path,
    ) -> CoreResult<std::path::PathBuf> {
        Err(crate::CoreError::NotImplemented("import media"))
    }
    /// Copy an indexed asset unchanged to a user-selected new file.
    fn export_resource_media(
        &self,
        _root: &Path,
        _file: &Path,
        _destination: &Path,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("export media"))
    }
    fn upsert_resource(
        &self,
        _root: &Path,
        _edit: &crate::ResourceEdit,
    ) -> CoreResult<std::path::PathBuf> {
        Err(crate::CoreError::NotImplemented("edit resource"))
    }
    /// Create one absent localized element file without replacing an existing translation.
    fn create_translation_file(
        &self,
        _root: &Path,
        _file: &Path,
        _contents: &str,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("create translation file"))
    }
    fn resource_thumbnail(
        &self,
        _root: &Path,
        _file: &Path,
    ) -> CoreResult<crate::ResourceThumbnail> {
        Err(crate::CoreError::NotImplemented("resource thumbnail"))
    }
    /// Decode an image or read an SVG document for the editor media preview.
    fn read_media_preview(&self, _root: &Path, _file: &Path) -> CoreResult<crate::MediaPreview> {
        Err(crate::CoreError::NotImplemented("media preview"))
    }
    /// Encode a batch of images in memory and report per-file sizes without writing.
    fn estimate_image_conversion(
        &self,
        _root: &Path,
        _request: &crate::ImageConvertRequest,
    ) -> CoreResult<crate::ImageConvertReport> {
        Err(crate::CoreError::NotImplemented(
            "image conversion estimate",
        ))
    }
    /// Convert a batch of project images to WebP or PNG and write new files atomically.
    fn convert_images(
        &self,
        _root: &Path,
        _request: &crate::ImageConvertRequest,
    ) -> CoreResult<crate::ImageConvertReport> {
        Err(crate::CoreError::NotImplemented("image conversion"))
    }
    /// Decode the candidate output for one source image without writing it.
    fn preview_image_conversion(
        &self,
        _root: &Path,
        _source: &Path,
        _options: &crate::ImageConvertOptions,
    ) -> CoreResult<crate::ImageConvertPreview> {
        Err(crate::CoreError::NotImplemented("image conversion preview"))
    }
    /// Read every qualifier column of one `element/string.json` or `color.json`.
    fn resource_table(
        &self,
        _root: &Path,
        _directory: &Path,
        _kind: &str,
    ) -> CoreResult<crate::ResourceTable> {
        Err(crate::CoreError::NotImplemented("resource table"))
    }
    /// Delete one scalar resource entry from a qualifier's element file.
    fn delete_resource(
        &self,
        _root: &Path,
        _request: &crate::ResourceDelete,
    ) -> CoreResult<std::path::PathBuf> {
        Err(crate::CoreError::NotImplemented("delete resource"))
    }
    /// Generate layered icon foreground/background assets and `layered_image.json`.
    fn create_layered_icon(
        &self,
        _root: &Path,
        _request: &crate::LayeredIconRequest,
    ) -> CoreResult<crate::LayeredIconResult> {
        Err(crate::CoreError::NotImplemented("layered icon"))
    }
    /// Read the current project's explicit user prompts and assistant replies only.
    fn list_ai_chats(&self, _root: &Path) -> CoreResult<Vec<crate::ai::ChatRecord>> {
        Ok(Vec::new())
    }
    /// Save or rename a project conversation, ignoring superseded revisions.
    fn save_ai_chat(&self, _root: &Path, _chat: &crate::ai::ChatRecord) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("AI history"))
    }
    fn save_local_history(
        &self,
        _workspace_root: &Path,
        _relative_path: &str,
        _content: &str,
        _label: Option<&str>,
    ) -> CoreResult<()> {
        Ok(())
    }
    /// Record raw pre-save document bytes. UTF-8 content delegates to
    /// `save_local_history`; services that cannot store legacy encodings
    /// reject the save before the caller writes the file.
    fn save_local_history_bytes(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        content: &[u8],
        label: Option<&str>,
    ) -> CoreResult<()> {
        let text = std::str::from_utf8(content).map_err(|err| {
            crate::CoreError::InvalidInput(format!(
                "local history cannot store non-UTF-8 bytes for {relative_path}: {err}"
            ))
        })?;
        self.save_local_history(workspace_root, relative_path, text, label)
    }
    /// Encoding-aware byte history snapshot used by byte-aware project
    /// services and rollback paths.
    fn save_local_history_encoded(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        content: &[u8],
        _encoding: crate::FileEncoding,
        label: Option<&str>,
    ) -> CoreResult<()> {
        self.save_local_history_bytes(workspace_root, relative_path, content, label)
    }
    fn editorconfig_for_file(&self, _root: &Path, _file: &Path) -> crate::EditorConfigOptions {
        crate::EditorConfigOptions::default()
    }
    fn load_copyright_settings(&self, _root: &Path) -> CoreResult<crate::CopyrightSettings> {
        Ok(crate::CopyrightSettings::default())
    }
    fn save_copyright_settings(
        &self,
        _root: &Path,
        _settings: &crate::CopyrightSettings,
    ) -> CoreResult<()> {
        Ok(())
    }
    fn format_copyright_header(
        &self,
        _path: &Path,
        _settings: &crate::CopyrightSettings,
        _project_name: &str,
        _year: u32,
    ) -> Option<String> {
        None
    }
    fn update_copyright_headers(
        &self,
        _root: &Path,
        _settings: &crate::CopyrightSettings,
        _year: u32,
    ) -> CoreResult<crate::CopyrightUpdate> {
        Ok(crate::CopyrightUpdate::default())
    }
    fn shared_search_scopes(&self, _root: &Path) -> CoreResult<Vec<crate::model::SearchScope>> {
        Ok(Vec::new())
    }
    fn save_shared_search_scopes(
        &self,
        _root: &Path,
        _before: &[crate::model::SearchScope],
        _next: &[crate::model::SearchScope],
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("shared scopes"))
    }
    fn load_todo_patterns(&self, _root: &Path) -> CoreResult<Vec<crate::TodoPattern>> {
        Ok(crate::TodoPattern::defaults())
    }
    fn save_todo_patterns(&self, _root: &Path, _patterns: &[crate::TodoPattern]) -> CoreResult<()> {
        Ok(())
    }
    fn scan_todos(
        &self,
        _root: &Path,
        _patterns: &[crate::TodoPattern],
    ) -> CoreResult<Vec<crate::TodoMatch>> {
        Ok(Vec::new())
    }
    fn scan_todos_in_file(
        &self,
        _path: &Path,
        _patterns: &[crate::TodoPattern],
    ) -> CoreResult<Vec<crate::TodoMatch>> {
        Ok(Vec::new())
    }
    fn scan_todo_patterns(
        &self,
        path: &Path,
        is_file: bool,
        patterns: &[crate::TodoPattern],
        _multiline: bool,
    ) -> CoreResult<Vec<crate::TodoMatch>> {
        if is_file {
            self.scan_todos_in_file(path, patterns)
        } else {
            self.scan_todos(path, patterns)
        }
    }
    /// Apply the same project rules to an unsaved editor buffer, without reading or writing its file.
    fn scan_todo_buffer(
        &self,
        _path: &Path,
        _text: &str,
        _patterns: &[crate::TodoPattern],
        _multiline: bool,
    ) -> CoreResult<Vec<crate::TodoMatch>> {
        Err(crate::CoreError::NotImplemented("TODO editor buffer"))
    }
    fn load_spell_dictionary(&self, _root: &Path) -> CoreResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn save_spell_dictionary(&self, _root: &Path, _words: &[String]) -> CoreResult<()> {
        Ok(())
    }
    fn unified_diff(
        &self,
        _left_label: &str,
        _left: &str,
        _right_label: &str,
        _right: &str,
    ) -> String {
        String::new()
    }
    /// Recursively compare two directories by relative path and content.
    fn compare_directories(
        &self,
        _left: &Path,
        _right: &Path,
    ) -> CoreResult<crate::diff::DirectoryComparison> {
        Err(crate::CoreError::NotImplemented("directory comparison"))
    }
    /// Copy a compared entry (file or directory tree) to the other side,
    /// creating parent directories and replacing the destination file.
    fn sync_comparison_entry(&self, _source: &Path, _target: &Path) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented(
            "directory comparison sync",
        ))
    }
    /// Write a file from a compare editor, creating its parent directory when
    /// the entry exists on only one side.
    fn write_compare_file(&self, path: &Path, content: &str) -> CoreResult<()> {
        self.write_project_file(path, content)
    }
    /// Record the actual pre-save contents of an existing editor document.
    fn write_history_document(&self, root: &Path, path: &Path, content: &str) -> CoreResult<()> {
        let relative = crate::path::to_posix_rel_path(Path::new(""), path)
            .filter(|path| !path.is_empty())
            .ok_or_else(|| {
                crate::CoreError::InvalidInput("Expected project-relative file".into())
            })?;
        self.write_project_file(&root.join(relative), content)
    }
    fn review_local_history(
        &self,
        _root: &Path,
        _scope: &str,
        _directory: bool,
        _selected: i64,
        _mode: crate::history::ReviewMode,
    ) -> CoreResult<crate::history::Review> {
        Err(crate::CoreError::NotImplemented("local history review"))
    }
    fn apply_history_review(
        &self,
        _root: &Path,
        _review: &crate::history::Review,
    ) -> CoreResult<Vec<PathBuf>> {
        Err(crate::CoreError::NotImplemented("local history revert"))
    }
    fn export_history_patch(
        &self,
        _root: &Path,
        _review: &crate::history::Review,
        _destination: &Path,
        _reverse: bool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("local history patch"))
    }
    /// A directory scope includes its descendants. The empty directory is the project.
    fn local_history_timeline(
        &self,
        _root: &Path,
        _path: &str,
        _directory: bool,
        _query: &str,
    ) -> CoreResult<crate::history::Timeline> {
        Err(crate::CoreError::NotImplemented("local history timeline"))
    }
    fn preview_local_history(&self, _root: &Path, _id: i64) -> CoreResult<crate::history::Preview> {
        Err(crate::CoreError::NotImplemented("local history preview"))
    }
    /// Restore missing entries from one change without overwriting. Only a
    /// single text revision may replace an existing file, with its expected body.
    fn restore_local_history(
        &self,
        _root: &Path,
        _ids: &[i64],
        _expected: Option<&str>,
    ) -> CoreResult<Vec<PathBuf>> {
        Err(crate::CoreError::NotImplemented("local history restore"))
    }
    fn label_local_history_entry(&self, _root: &Path, _path: &str, _label: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("local history label"))
    }
    /// Retention applies to all workspaces in the current IDE profile.
    fn set_local_history_days(&self, _days: u16) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("local history retention"))
    }
    fn list_local_history(
        &self,
        _workspace_root: &Path,
        _relative_path: &str,
    ) -> CoreResult<Vec<LocalHistoryEntry>> {
        Ok(Vec::new())
    }
    /// Preview and confirm Git operations against the current repository revision.
    fn git_vcs(
        &self,
        _workspace_root: &Path,
        _request: &crate::plugin::vcs::Request,
    ) -> CoreResult<crate::plugin::vcs::Response> {
        Err(crate::CoreError::NotImplemented("git vcs"))
    }
    /// Review a native branch, transfer or staged commit in all selected roots.
    fn git_sync_plan(
        &self,
        _roots: &[PathBuf],
        _operation: &crate::plugin::vcs::Operation,
        _generation: u64,
        _task: &crate::TaskContext,
    ) -> CoreResult<crate::git_sync::Plan> {
        Err(crate::CoreError::NotImplemented("Git root synchronization"))
    }
    fn git_sync_apply(
        &self,
        _plan: &crate::git_sync::Plan,
        _task: &crate::TaskContext,
    ) -> CoreResult<crate::git_sync::Outcome> {
        Err(crate::CoreError::NotImplemented("Git root synchronization"))
    }
    /// Worker variant with task-scoped cancellation and optional progress.
    fn git_vcs_with_progress(
        &self,
        workspace_root: &Path,
        request: &crate::plugin::vcs::Request,
        task: &crate::TaskContext,
    ) -> CoreResult<crate::plugin::vcs::Response> {
        task.check()?;
        self.git_vcs(workspace_root, request)
    }
    /// Native per-worktree changelists. Commit and shelf operations require a reviewed snapshot.
    fn git_change_lists(
        &self,
        _root: &Path,
        _request: &crate::change_lists::Request,
    ) -> CoreResult<crate::change_lists::Snapshot> {
        Err(crate::CoreError::NotImplemented("Git changelists"))
    }
    /// Net worktree changes relative to HEAD, including new untracked source files.
    fn git_lint_changes(&self, _root: &Path) -> CoreResult<Vec<crate::LintChange>> {
        Err(crate::CoreError::NotImplemented("Git inspection scope"))
    }
    /// Compare an editor snapshot (including unsaved edits) to HEAD.
    /// Select formatting edits wholly inside new or modified lines of the live buffer.
    fn git_format_changes(
        &self,
        _root: &Path,
        _path: &str,
        _buffer: &str,
        _formatted: &str,
    ) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("format Git changes"))
    }
    fn git_line_changes(
        &self,
        _workspace_root: &Path,
        _relative_path: &str,
        _buffer: &str,
        _annotate: bool,
    ) -> CoreResult<crate::plugin::vcs::GitEditorInfo> {
        Ok(Default::default())
    }
    /// Compare an editor snapshot and, when requested, annotate its lines with
    /// the exact host options (whitespace, movement detection) in one pass.
    fn git_editor_info(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        buffer: &str,
        annotate: Option<&crate::plugin::vcs::AnnotateOptions>,
    ) -> CoreResult<crate::plugin::vcs::GitEditorInfo> {
        self.git_line_changes(workspace_root, relative_path, buffer, annotate.is_some())
    }
    /// Read a file's content and line annotations at one historical revision.
    fn git_annotate_revision(
        &self,
        _workspace_root: &Path,
        _relative_path: &str,
        _revision: &str,
        _options: &crate::plugin::vcs::AnnotateOptions,
    ) -> CoreResult<crate::plugin::vcs::AnnotatedRevision> {
        Err(crate::CoreError::NotImplemented("git annotate revision"))
    }
    /// Resolve a saved editor change to a precise, repository-generated
    /// Stage/Unstage request. Overlapping index edits are not actionable.
    fn git_editor_hunk(
        &self,
        _workspace_root: &Path,
        _relative_path: &str,
        _buffer: &str,
        _change: &crate::plugin::vcs::GitLineChange,
    ) -> CoreResult<Option<crate::plugin::vcs::Operation>> {
        Ok(None)
    }

    fn git_branch(&self, _workspace_root: &Path) -> CoreResult<Option<String>> {
        Ok(None)
    }
    fn git_clone(&self, _repo_url: &str, _target_dir: &Path) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("git clone"))
    }
    fn git_clone_with_progress(
        &self,
        repo_url: &str,
        target_dir: &Path,
        task: &crate::TaskContext,
    ) -> CoreResult<()> {
        task.check()?;
        self.git_clone(repo_url, target_dir)
    }
    fn git_file_history(
        &self,
        _workspace_root: &Path,
        _relative_path: &str,
        _limit: usize,
    ) -> CoreResult<Vec<GitCommitEntry>> {
        Ok(Vec::new())
    }
    fn git_diff_file(
        &self,
        _workspace_root: &Path,
        _relative_path: &str,
        _commit: Option<&str>,
    ) -> CoreResult<String> {
        Ok(String::new())
    }
    fn git_show_file_at_commit(
        &self,
        _workspace_root: &Path,
        _relative_path: &str,
        _commit: &str,
    ) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("git show"))
    }
    fn git_rollback_file(&self, _workspace_root: &Path, _relative_path: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("git rollback"))
    }
    /// Canonical full Git branch references (`refs/heads/...`, `refs/remotes/...`) starred for this repository.
    fn load_git_favorite_branches(&self, _repo_root: &Path) -> CoreResult<Vec<String>> {
        Ok(Vec::new())
    }
    /// Replace the starred canonical Git branch references (`refs/heads/...`, `refs/remotes/...`) for this repository.
    fn save_git_favorite_branches(&self, _repo_root: &Path, _refs: &[String]) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented(
            "save git favorite branches",
        ))
    }
}

/// An optional host adapter owns AGC authentication, provisioning and transport.
/// Only public certificates and signed attributes cross the signing boundary.
pub trait RemoteSigner: Send + Sync {
    fn provision(&self, team: &str, bundle: &str, name: &str) -> CoreResult<SigningConfig>;
    /// Device-bound provisioning. Existing adapters can keep their own device management.
    fn provision_debug(
        &self,
        team: &str,
        bundle: &str,
        name: &str,
        _udid: &str,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<SigningConfig> {
        self.provision(team, bundle, name)
    }
    fn certificates(&self, alias: &str) -> CoreResult<Vec<Vec<u8>>>;
    fn sign(&self, alias: &str, attributes_der: &[u8], algorithm: &str) -> CoreResult<Vec<u8>>;
    fn distribute(&self, team: &str, app: &Path) -> CoreResult<()>;
    /// Optional team directory for team selector dropdowns.
    fn list_teams(&self) -> CoreResult<Vec<crate::SigningTeam>> {
        Ok(Vec::new())
    }
    /// Optional lookup of registered AGC apps matching the supplied bundle names.
    fn list_apps(&self, _team: &str, _bundles: &[String]) -> CoreResult<Vec<crate::SigningApp>> {
        Ok(Vec::new())
    }
}

/// Project signing configuration and the key / certificate wizard.
pub trait SigningProvider: Send + Sync {
    fn settings(&self, root: &Path) -> CoreResult<SigningSettings>;
    fn save(&self, root: &Path, settings: &SigningSettings) -> CoreResult<SigningSettings>;
    fn generate_key_and_csr(&self, request: &KeyRequest) -> CoreResult<()>;
    fn generate_debug(&self, name: &str, bundle: &str) -> CoreResult<SigningConfig>;
    fn certificate(&self, path: &Path) -> CoreResult<CertificateInfo>;
    fn verify(&self, path: &Path) -> CoreResult<SignatureVerification>;
    fn remote(&self) -> Option<&dyn RemoteSigner> {
        None
    }
}

/// Session-only pairing. A node owns one disposable workspace on a trusted machine.
pub trait CompanionService: Send + Sync {
    /// Pair and synchronize a project on a worker. The key must never be persisted.
    fn connect(&self, root: &Path, endpoint: &str, key: &str) -> CoreResult<()>;
    fn disconnect(&self);
    fn connected_root(&self) -> Option<PathBuf>;
    fn has_local_terminal(&self) -> bool;
}

/// Minimum supported `@ohos-rs/arkdown` CLI version (0.1.10 adds dynamic
/// `hvigorfile.ts` / `hvigorconfig.ts` evaluation).
pub const MIN_ARKDOWN_VERSION: &str = "0.1.10";

/// Latest Arkdown package requested by the global npm installer.
pub const ARKDOWN_NPM_PACKAGE: &str = "@ohos-rs/arkdown@latest";

/// Global install operation described to the user before asking for consent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolInstallPlan {
    /// Display form of the command the user authorizes. It is never executed
    /// as a shell string.
    pub command: String,
    /// Directory receiving the global package installation.
    pub target_dir: PathBuf,
    /// Exact argument vector passed to the resolved package manager.
    pub args: Vec<String>,
    /// Explicit `--prefix` directory when a writable user fallback is needed.
    pub prefix: Option<PathBuf>,
}

/// Build the display and execution plan for a global npm package installation
/// without invoking npm or any other process. Open-DevEco always installs into
/// its own user tools directory and never into a bundled IDE/SDK prefix.
pub fn npm_tool_install_plan(_npm: Option<&Path>, package: &str) -> ToolInstallPlan {
    let prefix = crate::AppPaths::discover().data_dir.join("tools");
    let mut args = vec!["install".to_owned(), "-g".to_owned(), package.to_owned()];
    args.push("--prefix".to_owned());
    args.push(prefix.display().to_string());
    let command = format!(
        "npm {}",
        args.iter()
            .map(|arg| display_shell_arg(arg))
            .collect::<Vec<_>>()
            .join(" ")
    );
    ToolInstallPlan {
        command,
        target_dir: prefix.clone(),
        args,
        prefix: Some(prefix),
    }
}

fn display_shell_arg(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_alphanumeric() || "_-./:=+@,".contains(c))
    {
        arg.to_owned()
    } else {
        format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

fn resolve_npm_on_path() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["npm.cmd", "npm.exe", "npm"]
    } else {
        &["npm"]
    };
    names
        .iter()
        .find_map(|name| crate::path::resolve_executable(Path::new(name), &[]))
}

/// Returns `true` when `current` parses as a valid `major.minor.patch` version
/// (with optional `v` / `arkdown v` prefix and optional prerelease suffix) that
/// is strictly older than `minimum`.
pub fn is_arkdown_version_outdated(current: &str, minimum: &str) -> bool {
    type ParsedVersion<'a> = ((u64, u64, u64), Option<&'a str>);
    fn parse(raw: &str) -> Option<ParsedVersion<'_>> {
        let trimmed = raw
            .trim()
            .strip_prefix("arkdown")
            .map_or(raw.trim(), str::trim);
        let stripped = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let token = stripped.split_whitespace().next()?;
        let without_build = token.split('+').next()?;
        let (core, pre) = match without_build.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (without_build, None),
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next()?.parse::<u64>().ok()?;
        let patch = parts.next()?.parse::<u64>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(((major, minor, patch), pre))
    }

    let (Some((cur_core, cur_pre)), Some((min_core, min_pre))) = (parse(current), parse(minimum))
    else {
        return false;
    };
    match cur_core.cmp(&min_core) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => match (cur_pre, min_pre) {
            (Some(_), None) => true,
            (Some(a), Some(b)) => a < b,
            _ => false,
        },
    }
}

/// 构建与签名流水线抽象接口（由 `crates/build` 实现）。
pub trait BuildService: Send + Sync {
    /// Inspect the installed `arkdown` CLI version without installing or
    /// mutating anything. Returns `Ok(None)` when `arkdown` is not installed
    /// or its version cannot be read.
    fn arkdown_version(&self, _toolchain: &ToolchainSettings) -> CoreResult<Option<String>> {
        Ok(None)
    }
    /// Describe the global Arkdown install command and target directory for
    /// user consent without starting npm or any other process.
    fn arkdown_install_plan(&self, _toolchain: &ToolchainSettings) -> ToolInstallPlan {
        let npm = resolve_npm_on_path();
        npm_tool_install_plan(npm.as_deref(), ARKDOWN_NPM_PACKAGE)
    }
    /// Install `@ohos-rs/arkdown` globally via npm, streaming output lines to
    /// `on_log`. Returns the resolved executable path when discoverable.
    fn install_arkdown(
        &self,
        _toolchain: &ToolchainSettings,
        _on_log: &mut (dyn FnMut(String) + Send),
    ) -> CoreResult<Option<PathBuf>> {
        Err(crate::CoreError::NotImplemented("install_arkdown"))
    }
    /// Install `ohpm-rs` (`ohpm-cli-v0.7.0`) via Cargo, streaming output lines
    /// to `on_log`. Returns the resolved executable path when discoverable.
    fn install_ohpm_rs(
        &self,
        _toolchain: &ToolchainSettings,
        _on_log: &mut (dyn FnMut(String) + Send),
    ) -> CoreResult<Option<PathBuf>> {
        Err(crate::CoreError::NotImplemented("install_ohpm_rs"))
    }
    /// Terminate any active tool installation process tree and wait briefly
    /// for it to be reaped. Host exit hooks call this so no installer process
    /// outlives the IDE. It never starts an installation or affects builds.
    fn cancel_tool_installs(&self) -> CoreResult<()> {
        Ok(())
    }
    /// Present on hosts that can pair the current project with a build node.
    fn companion(&self) -> Option<&dyn CompanionService> {
        None
    }
    fn hvigor_tasks(
        &self,
        _req: &BuildRequest,
        _modules: &[(String, String)],
    ) -> CoreResult<Vec<crate::HvigorTask>> {
        Err(crate::CoreError::NotImplemented("Hvigor tasks"))
    }
    fn hvigor_daemon(
        &self,
        _req: &BuildRequest,
        _command: crate::HvigorDaemon,
    ) -> CoreResult<BuildReport> {
        Err(crate::CoreError::NotImplemented("Hvigor daemon"))
    }
    fn run_hvigor_task(
        &self,
        _req: &BuildRequest,
        _task: &crate::HvigorTask,
    ) -> CoreResult<BuildReport> {
        Err(crate::CoreError::NotImplemented("Hvigor task"))
    }
    /// Available even before the user selects an AGC executable.
    fn agc_adapter(&self) -> Option<&dyn crate::cloud::AgcAdapter> {
        None
    }
    fn cloud_runtime(&self) -> Option<&dyn crate::cloud::CloudRuntime> {
        None
    }
    fn analyze_package(&self, _path: &Path) -> CoreResult<crate::PackageAnalysisReport> {
        Err(crate::CoreError::NotImplemented("package analysis"))
    }
    /// Compare two packages leaf by leaf. The default composes the host's
    /// own analysis so remote build services inherit the behavior.
    fn compare_packages(&self, base: &Path, target: &Path) -> CoreResult<crate::PackageComparison> {
        let old = self.analyze_package(base)?;
        let new = self.analyze_package(target)?;
        Ok(crate::PackageComparison::between(&old, &new))
    }
    /// Write one entry from a package archive to `destination`.
    fn extract_package_entry(
        &self,
        _archive: &Path,
        _entry: &str,
        _destination: &Path,
    ) -> CoreResult<u64> {
        Err(crate::CoreError::NotImplemented("package entry extraction"))
    }
    fn build_history(&self, _root: &Path) -> CoreResult<Vec<crate::BuildAnalysis>> {
        Ok(Vec::new())
    }
    fn analyze_trace(&self, _path: &Path) -> CoreResult<crate::BuildAnalysis> {
        Err(crate::CoreError::NotImplemented("build trace"))
    }

    fn release(
        &self,
        _root: &Path,
        _tools: &crate::ToolchainSettings,
        _plans: &[crate::ReleasePlan],
    ) -> CoreResult<Vec<crate::ReleaseArchive>> {
        Err(crate::CoreError::NotImplemented("Release"))
    }
    /// Release with heap limits from the current developer preferences.
    fn release_with_memory(
        &self,
        root: &Path,
        tools: &crate::ToolchainSettings,
        plans: &[crate::ReleasePlan],
        _memory: &crate::model::MemorySettings,
    ) -> CoreResult<Vec<crate::ReleaseArchive>> {
        self.release(root, tools, plans)
    }
    /// Merge selected WhiteScan trusted entries into one module's primary
    /// ArkGuard rule file for the selected release mode. Comments and
    /// unrelated directives remain untouched.
    fn apply_whitescan_rules(
        &self,
        _root: &Path,
        _module: &str,
        _mode: &str,
        _entries: &[crate::WhiteScanEntry],
    ) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("WhiteScan trust list"))
    }
    fn signing_provider(&self) -> Option<&dyn SigningProvider> {
        None
    }

    fn name(&self) -> &'static str;
    fn sync_project(&self, workspace_root: &Path) -> CoreResult<()>;
    fn build(
        &self,
        workspace_root: &Path,
        target: BuildTarget,
        sign: bool,
    ) -> CoreResult<BuildArtifact>;
    fn run_sync(
        &self,
        workspace_root: &Path,
        toolchain: &ToolchainSettings,
    ) -> CoreResult<BuildReport> {
        let _ = toolchain;
        self.sync_project(workspace_root)?;
        Ok(BuildReport {
            success: true,
            ..BuildReport::default()
        })
    }
    fn run_sync_for(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        self.run_sync(&req.workspace_root, &req.toolchain)
    }
    /// Sign a freshly packaged HAP with the selected product's identity.
    fn sign_hap(
        &self,
        _root: &Path,
        _product: &str,
        _unsigned: &Path,
    ) -> CoreResult<BuildArtifact> {
        Err(crate::CoreError::NotImplemented("sign HAP"))
    }
    fn run_reloadable(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        self.run_build(req)
    }
    fn build_patch(
        &self,
        _req: &BuildRequest,
        _installed: &Path,
    ) -> CoreResult<crate::HotReloadPatch> {
        Err(crate::CoreError::NotImplemented("build HQF"))
    }
    /// Build an update for a deployed module. An unchanged module has no HQF.
    fn build_update(
        &self,
        req: &BuildRequest,
        installed: &Path,
    ) -> CoreResult<Option<crate::HotReloadPatch>> {
        self.build_patch(req, installed).map(Some)
    }
    /// Acknowledge only after the device has accepted the signed update.
    fn patch_applied(&self, _req: &BuildRequest, _patch: &crate::HotReloadPatch) -> CoreResult<()> {
        Ok(())
    }
    fn run_build(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        if req.task != crate::BuildTask::Build {
            return Err(crate::CoreError::NotImplemented("clean/rebuild"));
        }
        let artifact = self.build(
            &req.workspace_root,
            req.target.unwrap_or(BuildTarget::Hap),
            req.sign,
        )?;
        Ok(BuildReport {
            success: true,
            artifact: Some(artifact),
            ..BuildReport::default()
        })
    }
    fn drain_output(&self) -> Vec<String> {
        Vec::new()
    }
    fn cancel_active(&self) -> CoreResult<()> {
        Ok(())
    }
    fn run_restool(
        &self,
        _root: &Path,
        _args: &[String],
        _toolchain: &ToolchainSettings,
    ) -> CoreResult<BuildReport> {
        Err(crate::CoreError::NotImplemented("restool"))
    }
    fn run_ohpm_rs(
        &self,
        _package_dir: &Path,
        _operation: &OhpmOperation,
        _registry: Option<&str>,
    ) -> CoreResult<BuildReport> {
        Err(crate::CoreError::NotImplemented("ohpm-rs"))
    }
    fn run_ohpm_with_proxy(
        &self,
        package_dir: &Path,
        operation: &OhpmOperation,
        registry: Option<&str>,
        _proxy: Option<&str>,
    ) -> CoreResult<BuildReport> {
        self.run_ohpm_rs(package_dir, operation, registry)
    }
    fn prepare_ohpm_tool(
        &self,
        _request: &crate::ohpm::ToolRequest,
    ) -> CoreResult<crate::ohpm::Plan> {
        Err(crate::CoreError::NotImplemented("OHPM tools"))
    }
    fn run_ohpm_tool(&self, _plan: &crate::ohpm::Plan) -> CoreResult<BuildReport> {
        Err(crate::CoreError::NotImplemented("OHPM tools"))
    }
}

/// Commands may block on disk, network or process startup. Snapshots only read memory.
pub trait EmulatorService: Send + Sync {
    fn capabilities(&self, _id: &str) -> CoreResult<crate::EmulatorCapabilities> {
        Ok(Default::default())
    }
    fn control(&self, _id: &str, _command: crate::EmulatorControl) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("emulator controls"))
    }
    fn display_size(&self, _id: &str) -> CoreResult<Option<(u32, u32)>> {
        Ok(None)
    }
    fn playback(&self, _id: &str) -> crate::GpxPlayback {
        Default::default()
    }
    fn inventory(&self) -> crate::EmulatorInventory;
    fn execute(&self, command: crate::EmulatorCommand) -> CoreResult<()>;
    fn cancel_download(&self);
    fn startup_log(&self, id: &str) -> CoreResult<String>;
    fn shutdown(&self);
}

/// Independent HiLog capture. Dropping a session releases only its reader.
pub trait HiLogSession: Send {
    fn drain(&self) -> CoreResult<Vec<crate::hilog::HiLogRecord>>;
}

/// A private, bounded process stream. Dropping it stops this stream only.
pub trait RunLogStream: Send {
    fn drain(&self) -> CoreResult<Vec<HiLogEntry>>;
}

/// Host-owned pairing keeps credentials and vendor UI out of the IDE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteRequest {
    Catalog,
    Discover,
    PairPin,
    PairQr,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct RemoteDevice {
    pub name: String,
    pub endpoint: std::net::SocketAddr,
}

/// 设备与模拟器管理抽象接口（由 `crates/device` 实现）。
pub trait DeviceService: Send + Sync {
    fn arkui_x_devices(
        &self,
        _target: crate::arkui_x::ArkUiXTarget,
        _tools: &crate::arkui_x::ArkUiXToolchainSettings,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<Vec<DeviceInfo>> {
        Err(crate::CoreError::NotImplemented("arkui_x_devices"))
    }

    fn run_arkui_x(
        &self,
        _run: &crate::arkui_x::ArkUiXRun,
        _cancel: &std::sync::atomic::AtomicBool,
        _output: &mut dyn FnMut(String),
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("run_arkui_x"))
    }

    fn inspect_app(
        &self,
        _device_id: &str,
        _bundle: &str,
    ) -> CoreResult<Arc<dyn crate::AppInspection>> {
        Err(crate::CoreError::NotImplemented("inspect_app"))
    }
    fn network_log(
        &self,
        _device_id: &str,
        _bundle: &str,
    ) -> CoreResult<Arc<dyn crate::NetworkLog>> {
        Err(crate::CoreError::NotImplemented("network_log"))
    }
    fn list_processes(&self, _device_id: &str) -> CoreResult<Vec<crate::DeviceProcessInfo>> {
        Err(crate::CoreError::NotImplemented(
            "list application processes",
        ))
    }
    fn push_file(&self, _device_id: &str, _local: &Path, _remote: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("hdc file send"))
    }
    /// An executable and literal arguments. No shell operators or scripts.
    fn exec_shell(&self, _device_id: &str, _cmd: &[&str]) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("hdc shell"))
    }
    /// Attach only in the debug application selected by the user.
    fn start_app_lldb_server(
        &self,
        _device_id: &str,
        _bundle: &str,
        _server: &Path,
        _pid: u32,
        _port: u16,
    ) -> CoreResult<Box<dyn DebugServer>> {
        Err(crate::CoreError::NotImplemented("application lldb-server"))
    }
    /// Monitor an application's live debug endpoints. Never falls back to release PIDs.
    fn track_ark_targets(
        &self,
        _device_id: &str,
        _bundle: &str,
        _pid: u32,
    ) -> CoreResult<Box<dyn ArkTargetMonitor>> {
        Err(crate::CoreError::NotImplemented(
            "Ark debug target monitoring",
        ))
    }
    fn start_lldb_server(
        &self,
        _device_id: &str,
        _server: &Path,
        _pid: u32,
        _port: u16,
    ) -> CoreResult<Box<dyn DebugServer>> {
        Err(crate::CoreError::NotImplemented("start lldb-server"))
    }

    fn emulators(&self) -> Option<&dyn EmulatorService> {
        None
    }

    fn name(&self) -> &'static str;
    fn configure_toolchain(&self, _toolchain: &ToolchainSettings) {}
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>>;
    fn has_remote_provider(&self) -> bool {
        false
    }
    fn remote_devices(
        &self,
        _request: RemoteRequest,
        _task: &crate::TaskContext,
    ) -> CoreResult<Vec<RemoteDevice>> {
        Err(crate::CoreError::NotImplemented("remote device provider"))
    }
    fn device_hardware(&self, _device_id: &str) -> CoreResult<crate::DeviceHardware> {
        Err(crate::CoreError::NotImplemented("device hardware"))
    }
    /// Authorize the selected project's debug bundle. Never use an unscoped fallback.
    fn open_debug_files(
        &self,
        _device_id: &str,
        _bundle: &str,
        _task: &crate::TaskContext,
    ) -> CoreResult<Arc<dyn crate::DebugFiles>> {
        Err(crate::CoreError::NotImplemented("debug application files"))
    }
    fn list_device_files(&self, _device_id: &str, _path: &str) -> CoreResult<Vec<DeviceFileEntry>> {
        Err(crate::CoreError::NotImplemented("list_device_files"))
    }
    /// A single file uses the Save As destination. Other selections use a folder.
    fn prepare_device_download(
        &self,
        _device_id: &str,
        _bundle: Option<&str>,
        _selection: &[DeviceFileEntry],
        _destination: &Path,
        _task: &crate::TaskContext,
    ) -> CoreResult<Arc<dyn crate::DeviceDownload>> {
        Err(crate::CoreError::NotImplemented("Device file download"))
    }
    fn pull_device_file(&self, _device_id: &str, _remote: &str, _local: &Path) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("pull_device_file"))
    }
    fn pull_device_directory(
        &self,
        _device_id: &str,
        _remote: &str,
        _local: &Path,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("pull_device_directory"))
    }
    fn push_device_file(&self, _device_id: &str, _local: &Path, _remote: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("push_device_file"))
    }
    fn push_device_directory(
        &self,
        _device_id: &str,
        _local: &Path,
        _remote: &str,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("push_device_directory"))
    }
    fn create_device_directory(&self, _device_id: &str, _path: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("create_device_directory"))
    }
    fn delete_device_file(&self, _device_id: &str, _path: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("delete_device_file"))
    }
    fn preview_device_file(&self, _device_id: &str, _path: &str) -> CoreResult<DeviceFilePreview> {
        Err(crate::CoreError::NotImplemented("preview_device_file"))
    }
    fn connect_remote_device(&self, _addr: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("connect_remote_device"))
    }
    fn disconnect_remote_device(&self, _addr: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("disconnect_remote_device"))
    }
    fn enable_wireless_debugging(&self, _device_id: &str, _port: u16) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented(
            "enable_wireless_debugging",
        ))
    }
    fn check_hdc(
        &self,
        _tools: &ToolchainSettings,
        _step: crate::HdcStep,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::HdcCheck> {
        Err(crate::CoreError::NotImplemented("HDC connection checks"))
    }
    fn restart_hdc(&self) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("restart_hdc"))
    }
    /// Re-enumerate or reconnect one exact target without restarting HDC.
    fn reconnect_device(&self, _device_id: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("reconnect device"))
    }
    /// Reboot one online target selected by the user.
    fn reboot_device(&self, _device_id: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("reboot device"))
    }
    fn list_installed_bundles(&self, _device_id: &str) -> CoreResult<Vec<String>> {
        Err(crate::CoreError::NotImplemented("list_installed_bundles"))
    }
    fn uninstall_bundle(&self, _device_id: &str, _bundle: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("uninstall_bundle"))
    }
    fn force_stop_bundle(&self, _device_id: &str, _bundle: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("force_stop_bundle"))
    }
    fn clean_bundle_data(
        &self,
        _device_id: &str,
        _bundle: &str,
        _cache_only: bool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("clean_bundle_data"))
    }
    fn dump_bundle(&self, _device_id: &str, _bundle: &str) -> CoreResult<crate::BundleDetails> {
        Err(crate::CoreError::NotImplemented("dump_bundle"))
    }
    fn set_bundle_permission(
        &self,
        _device_id: &str,
        _bundle: &str,
        _permission: &str,
        _granted: bool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("set_bundle_permission"))
    }
    fn apply_device_appearance(
        &self,
        _device_id: &str,
        _appearance: crate::DeviceAppearance,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("apply_device_appearance"))
    }
    /// Read a live view debugging switch from the selected device.
    fn view_debugging_enabled(
        &self,
        _device_id: &str,
        _feature: crate::ViewDebuggingFeature,
    ) -> CoreResult<bool> {
        Err(crate::CoreError::NotImplemented("view debugging state"))
    }
    /// Toggle a view debugging switch and wait for the device confirmation.
    fn set_view_debugging(
        &self,
        _device_id: &str,
        _feature: crate::ViewDebuggingFeature,
        _enabled: bool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("set view debugging"))
    }
    fn take_screenshot(&self, _device_id: &str) -> CoreResult<DeviceScreen> {
        Err(crate::CoreError::NotImplemented("take_screenshot"))
    }
    /// Capture a full-size PNG, save it, and return the same frame for display.
    fn save_device_screenshot(&self, _device_id: &str, _local: &Path) -> CoreResult<DeviceScreen> {
        Err(crate::CoreError::NotImplemented("save_device_screenshot"))
    }
    /// Stop streaming and finalize the optional GIF when the frame callback returns false.
    fn mirror_device_screen(
        &self,
        _device_id: &str,
        _recording: Option<&Path>,
        _present: &mut dyn FnMut(DeviceScreen) -> bool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("mirror_device_screen"))
    }
    fn send_device_input(&self, _device_id: &str, _input: DeviceInput) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("send_device_input"))
    }
    /// Read the debug device identifier only when the user requests provisioning.
    fn signing_udid(&self, _device_id: &str) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("signing UDID"))
    }
    fn apply_patch(&self, _device_id: &str, _patch: &Path) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("apply HQF"))
    }
    fn install_package(&self, device_id: &str, package_path: &Path) -> CoreResult<()>;
    fn install_packages(
        &self,
        device_id: &str,
        packages: &[PathBuf],
        replace: bool,
        flags: &[String],
    ) -> CoreResult<()> {
        if let [path] = packages
            && replace
            && flags.is_empty()
        {
            return self.install_package(device_id, path);
        }
        Err(crate::CoreError::NotImplemented(
            "install packages with options",
        ))
    }
    fn launch_ability(&self, config: &LaunchConfig) -> CoreResult<String> {
        let _ = config;
        Err(crate::CoreError::NotImplemented("hdc aa start"))
    }
    fn port_forward(&self, device_id: &str, local: &str, remote: &str) -> CoreResult<()> {
        let _ = (device_id, local, remote);
        Err(crate::CoreError::NotImplemented("hdc fport"))
    }
    fn hdc_executable(&self, toolchain: &ToolchainSettings) -> CoreResult<std::path::PathBuf> {
        Ok(toolchain.hdc_path.as_deref().unwrap_or("hdc").into())
    }
    fn remove_port_forward(&self, device_id: &str, local: &str, remote: &str) -> CoreResult<()> {
        let _ = (device_id, local, remote);
        Err(crate::CoreError::NotImplemented("hdc fport rm"))
    }
    fn resolve_pid(&self, device_id: &str, bundle_name: &str) -> CoreResult<Option<u32>> {
        let _ = (device_id, bundle_name);
        Ok(None)
    }
    /// A nonblocking lookup for a launch owned by this host. A stale or
    /// ambiguous PID must not confer permission to stop a bundle.
    fn run_identity(&self, _device: &str, _bundle: &str, _pid: u32) -> Option<u64> {
        None
    }
    /// Validate both the launch identity and the unique live PID immediately
    /// before stopping. Return false if ownership has changed.
    fn stop_run_if_current(
        &self,
        _device: &str,
        _bundle: &str,
        _pid: u32,
        _identity: u64,
        _cancelled: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<bool> {
        Err(crate::CoreError::NotImplemented("stop_run_if_current"))
    }
    fn supports_run_log(&self) -> bool {
        false
    }

    /// Open a stream independent of the user-selected HiLog panel.
    fn open_run_log(&self, _device: &str, _pid: u32) -> CoreResult<Box<dyn RunLogStream>> {
        Err(crate::CoreError::NotImplemented("open_run_log"))
    }
    /// Only local hosts with per-session streams should opt in. Legacy
    /// companion nodes keep their single, explicitly negotiated subscription.
    fn supports_hilog_sessions(&self) -> bool {
        false
    }
    fn open_hilog(
        &self,
        _device: &str,
        _options: crate::hilog::HiLogOptions,
    ) -> CoreResult<Box<dyn HiLogSession>> {
        Err(crate::CoreError::NotImplemented("open_hilog"))
    }
    fn list_hilog_processes(&self, device: &str) -> CoreResult<Vec<crate::DeviceProcessInfo>> {
        self.list_processes(device)
    }
    fn clear_device_hilog(&self, _device: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("clear_device_hilog"))
    }
    fn hilog_archives(&self, _device: &str) -> CoreResult<Vec<DeviceFileEntry>> {
        Err(crate::CoreError::NotImplemented("hilog_archives"))
    }
    fn read_hilog_archive(
        &self,
        _device: &str,
        _archive: &DeviceFileEntry,
        _capacity: usize,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<Vec<crate::hilog::HiLogRecord>> {
        Err(crate::CoreError::NotImplemented("read_hilog_archive"))
    }
    fn start_hilog(&self, device_id: &str, pid_or_tag: Option<&str>) -> CoreResult<()> {
        let _ = (device_id, pid_or_tag);
        Err(crate::CoreError::NotImplemented("hdc shell hilog"))
    }
    fn drain_launch_messages(&self) -> Vec<String> {
        Vec::new()
    }
    fn drain_hilog(&self) -> Vec<HiLogEntry> {
        Vec::new()
    }
    fn stop_hilog(&self) -> CoreResult<()> {
        Ok(())
    }
    /// Record one bounded session on a worker. Stop finalizes the current
    /// gestures, cancellation discards them. The opaque token is valid only
    /// for the latest recording in this window/project scope and on this device.
    fn record_ui_test(
        &self,
        _device_id: &str,
        _scope: &str,
        _stop: &std::sync::atomic::AtomicBool,
        _cancel: &std::sync::atomic::AtomicBool,
        _started: &mut dyn FnMut(),
    ) -> CoreResult<(String, usize)> {
        Err(crate::CoreError::NotImplemented("uitest uiRecord"))
    }
    /// Replay the validated in-memory recording, never arbitrary command text.
    fn replay_ui_test(
        &self,
        _device_id: &str,
        _scope: &str,
        _token: &str,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("uitest uiInput replay"))
    }

    fn dump_ui_layout(&self, _device_id: &str) -> CoreResult<Vec<UiInspectorNode>> {
        Err(crate::CoreError::NotImplemented("uitest dumpLayout"))
    }

    /// Download the newest ArkVM OOM snapshot for one exact bundle. The
    /// caller owns the new local file. Never replace an existing destination.
    fn pull_latest_rawheap(
        &self,
        _device_id: &str,
        _bundle: &str,
        _local: &Path,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("ArkVM OOM snapshots"))
    }

    fn record_device_profile(
        &self,
        _target: &crate::ProfileTarget,
    ) -> CoreResult<Box<dyn crate::ProfileRecorder>> {
        Err(crate::CoreError::NotImplemented("device profiling"))
    }
    fn sample_energy(
        &self,
        _target: &crate::ProfileTarget,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::energy::EnergyReading> {
        Err(crate::CoreError::NotImplemented("Energy"))
    }
    fn sample_device_metric(&self, _target: &crate::ProfileTarget) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("device metric"))
    }
    fn read_smaps_rollup(&self, _device_id: &str, _pid: u32) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("process memory rollup"))
    }
    /// Exact foreground ownership is required before sampling or sending input.
    fn foreground_bundle(&self, _device_id: &str) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("foreground bundle"))
    }
    fn display_density(&self, _device_id: &str) -> CoreResult<f64> {
        Err(crate::CoreError::NotImplemented("display density"))
    }
    fn render_tree(&self, _device_id: &str) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("RenderService"))
    }
    fn fault_names(&self, _device_id: &str) -> CoreResult<Vec<String>> {
        Err(crate::CoreError::NotImplemented("fault listing"))
    }
    fn background_locks(&self, _device_id: &str) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("power locks"))
    }
    /// Capture the live ArkUI layout tree together with a device screenshot.
    fn capture_ui_inspector(&self, device_id: &str) -> CoreResult<UiInspectorSnapshot> {
        let nodes = self.dump_ui_layout(device_id)?;
        Ok(UiInspectorSnapshot {
            nodes,
            ..UiInspectorSnapshot::default()
        })
    }
    /// Runs on a worker. Re-read options before each frame. None closes the stream.
    fn watch_ui_inspector(
        &self,
        device_id: &str,
        _pid: u32,
        options: &dyn Fn() -> Option<crate::InspectorOptions>,
        present: &mut dyn FnMut(UiInspectorSnapshot, Option<String>),
    ) -> CoreResult<()> {
        if options().is_some() {
            present(self.capture_ui_inspector(device_id)?, Some("uitest".into()));
        }
        Ok(())
    }
    fn load_ui_snapshot(&self, _path: &Path) -> CoreResult<UiInspectorSnapshot> {
        Err(crate::CoreError::NotImplemented("load ArkUI snapshot"))
    }
    fn save_ui_snapshot(&self, _path: &Path, _snapshot: &UiInspectorSnapshot) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("save ArkUI snapshot"))
    }
    fn read_fault_log_full(&self, _device_id: &str, _file_name: &str) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("read full FaultLog"))
    }
    fn pull_fault_logs(&self, _device_id: &str, _limit: usize) -> CoreResult<Vec<FaultLogSummary>> {
        Ok(Vec::new())
    }
    /// Discover authorized `device.inspectorAction` plugin contributions.
    fn plugin_inspector_actions(&self) -> Vec<crate::plugin::DeviceInspectorActionSpec> {
        Vec::new()
    }
    /// Execute a `device.inspectorAction` against the current inspector snapshot/node.
    fn run_plugin_inspector_action(
        &self,
        _action_id: &str,
        _device_id: &str,
        _snapshot: &UiInspectorSnapshot,
        _selected_node: Option<&UiInspectorNode>,
    ) -> CoreResult<crate::plugin::PluginDeviceDecoration> {
        Err(crate::CoreError::NotImplemented("device.inspectorAction"))
    }
}

/// A session-owned subscription. An error invalidates every previous endpoint.
pub trait ArkTargetMonitor: Send + Sync {
    fn snapshot(&self) -> CoreResult<Vec<crate::ArkDebugTarget>>;
    fn stop(&mut self) -> CoreResult<()>;
}

/// Owns only the uploaded debugger and its temporary files, never the application.
pub trait DebugServer: Send + Sync {
    fn stop(&mut self) -> CoreResult<()>;
}

/// 调试适配器抽象接口（由 `crates/dap` 实现）。
pub trait DapService: Send + Sync {
    /// Each child has its own pause, stack and execution state.
    fn ark_sessions(&self, _id: &str) -> Vec<(crate::ArkDebugTarget, DebugSessionHandle)> {
        Vec::new()
    }

    fn mute_breakpoints(&self, _id: &str, _muted: bool) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("Mute breakpoints"))
    }

    fn force_step_into(&self, _id: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("Force Step Into"))
    }

    fn set_native_exceptions(&self, _id: &str, _catch: bool, _throw: bool) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented(
            "C++ exception breakpoints",
        ))
    }

    /// Release all managed device sessions before a project host shuts down.
    /// Implementations without managed sessions have nothing to release.
    fn shutdown_device_sessions(&self) {}

    fn subscribe_network(
        &self,
        _device_id: &str,
        _bundle: &str,
        _pid: Option<u32>,
        _cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> CoreResult<Box<dyn crate::InspectorNetwork>> {
        Err(crate::CoreError::NotImplemented("ArkJS Inspector Network"))
    }
    /// Run a command in the current suspended frame. Reject stale frame handles.
    fn debug_command(
        &self,
        _session_id: &str,
        _revision: u64,
        _command: crate::DebugCommand,
    ) -> CoreResult<crate::DebugResponse> {
        Err(crate::CoreError::NotImplemented("debug command"))
    }
    fn attach_node(
        &self,
        _inspector: &crate::cloud::Inspector,
        _config: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        Err(crate::CoreError::NotImplemented("Node Inspector"))
    }
    fn execution_control(
        &self,
        _sid: &str,
        _command: crate::DebugExecutionControl,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("debug execution control"))
    }
    fn variable_display(
        &self,
        _sid: &str,
        _options: crate::VariableDisplayOptions,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("variable options"))
    }
    fn variable_json(&self, _sid: &str, _parent: i64, _name: &str) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("copy JSON"))
    }
    /// Copy a variable tree that is not necessarily stored in Watches.
    /// Hover and Evaluate rows keep only their adapter-provided reference.
    fn variable_json_at(
        &self,
        sid: &str,
        parent: i64,
        variable: &crate::DebugVariable,
    ) -> CoreResult<String> {
        self.variable_json(sid, parent, &variable.name)
    }
    /// Snapshot every thread's stack at one paused revision for Export Threads.
    fn thread_stacks(
        &self,
        session_id: &str,
        revision: u64,
    ) -> CoreResult<Vec<(DebugThread, Vec<crate::DebugStackFrame>)>> {
        let snap = self.snapshot(session_id).ok_or_else(|| {
            crate::CoreError::InvalidInput(
                "The selected debug context is no longer available".into(),
            )
        })?;
        if snap.revision != revision {
            return Err(crate::CoreError::InvalidInput(
                "The selected debug context is no longer available".into(),
            ));
        }
        Ok(snap
            .threads
            .into_iter()
            .map(|thread| {
                let frames = if Some(thread.id) == snap.active_thread_id {
                    snap.frames.clone()
                } else {
                    Vec::new()
                };
                (thread, frames)
            })
            .collect())
    }
    fn import_launch_json(&self, _root: &Path) -> CoreResult<Vec<crate::LaunchJsonImport>> {
        Err(crate::CoreError::NotImplemented("launch.json"))
    }
    fn launch_native(
        &self,
        _launch: &crate::LaunchJsonImport,
        _config: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        Err(crate::CoreError::NotImplemented("native launch"))
    }
    fn attach_previewer(
        &self,
        _config: DebugSessionConfig,
        _source_map: &Path,
    ) -> CoreResult<DebugSessionHandle> {
        Err(crate::CoreError::NotImplemented("Previewer (Debug)"))
    }
    fn record_ark_profile(
        &self,
        _target: &crate::ProfileTarget,
    ) -> CoreResult<Box<dyn crate::ProfileRecorder>> {
        Err(crate::CoreError::NotImplemented("Ark profiling"))
    }
    fn select_debug_engine(&self, _session_id: &str, _native: bool) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("dual debugger"))
    }
    /// Declared debug adapters contributed by enabled extensions.
    fn plugin_debug_adapters(&self) -> Vec<crate::PluginDebugAdapterSpec> {
        Vec::new()
    }
    /// Declared debug locators contributed by enabled extensions.
    fn plugin_debug_locators(&self) -> Vec<crate::PluginDebugLocatorSpec> {
        Vec::new()
    }
    /// Validate a JSON debug configuration against the plugin adapter's `schema_path`.
    fn validate_debug_adapter_config(
        &self,
        _plugin_id: &str,
        _adapter_name: &str,
        _config: &str,
    ) -> CoreResult<()> {
        Ok(())
    }
    /// Resolve whether a JSON debug configuration uses `launch` or `attach`.
    fn plugin_dap_request_kind(
        &self,
        _plugin_id: &str,
        _adapter_name: &str,
        _config: &str,
    ) -> CoreResult<crate::PluginDebugStartRequest> {
        Err(crate::CoreError::NotImplemented("plugin debug adapter"))
    }
    /// Convert a generic debug config into an adapter-specific debug scenario.
    fn plugin_dap_config_to_scenario(
        &self,
        _plugin_id: &str,
        _config: &crate::PluginDebugConfig,
    ) -> CoreResult<crate::PluginDebugScenario> {
        Err(crate::CoreError::NotImplemented("plugin debug scenario"))
    }
    /// Create a debug scenario from a build task template via a plugin locator.
    fn plugin_dap_locator_scenario(
        &self,
        _plugin_id: &str,
        _locator_name: &str,
        _template: &crate::PluginTaskTemplate,
        _resolved_label: &str,
        _debug_adapter_name: &str,
    ) -> CoreResult<Option<crate::PluginDebugScenario>> {
        Ok(None)
    }
    /// Resolve concrete launch/attach request fields from a task template locator.
    fn plugin_run_dap_locator(
        &self,
        _plugin_id: &str,
        _locator_name: &str,
        _template: &crate::PluginTaskTemplate,
    ) -> CoreResult<crate::PluginDebugRequest> {
        Err(crate::CoreError::NotImplemented("plugin debug locator"))
    }
    /// Start a plugin-resolved DAP session (stdio or strictly loopback TCP).
    fn start_plugin_debug_session(
        &self,
        _request: &crate::PluginDebugLaunchRequest,
        _config: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        Err(crate::CoreError::NotImplemented("plugin debug adapter"))
    }
    /// Host-internal bridge exposing the plugin DAP/AI provider to workspace assembly.
    #[doc(hidden)]
    fn plugin_dap_ai_provider(&self) -> Option<Arc<dyn crate::PluginDapAiProvider>> {
        None
    }
    fn name(&self) -> &'static str;
    fn start_session(&self, config: DebugSessionConfig) -> CoreResult<DebugSessionHandle>;
    fn stop_session(&self, handle: &DebugSessionHandle) -> CoreResult<()>;
    fn set_breakpoints(
        &self,
        _session_id: &str,
        _file: &Path,
        _lines: &[u32],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        Ok(Vec::new())
    }
    fn set_source_breakpoints(
        &self,
        session_id: &str,
        file: &Path,
        points: &[SourceBreakpoint],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        if points.iter().any(|p| {
            p.enabled
                && (p.condition.is_some() || p.hit_condition.is_some() || p.log_message.is_some())
        }) {
            return Err(crate::CoreError::NotImplemented("advanced breakpoints"));
        }
        self.set_breakpoints(
            session_id,
            file,
            &points
                .iter()
                .filter(|p| p.enabled)
                .map(|p| p.line)
                .collect::<Vec<_>>(),
        )
    }
    fn update_source_map(&self, _session_id: &str, _map: &[u8]) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("source map update"))
    }
    fn set_exception_breakpoints(
        &self,
        _session_id: &str,
        _mode: ExceptionBreakpoints,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("exception breakpoints"))
    }
    fn list_threads(&self, _session_id: &str) -> CoreResult<Vec<DebugThread>> {
        Err(crate::CoreError::NotImplemented("threads"))
    }
    fn switch_thread(&self, _session_id: &str, _thread_id: i64) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("switch thread"))
    }
    fn expand_variables(
        &self,
        _session_id: &str,
        _variables_reference: i64,
    ) -> CoreResult<Vec<crate::DebugVariable>> {
        Err(crate::CoreError::NotImplemented("variables"))
    }
    fn set_variable(
        &self,
        _session_id: &str,
        _variables_reference: i64,
        _name: &str,
        _value: &str,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("setVariable"))
    }
    fn set_watches(&self, _session_id: &str, _expressions: &[String]) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("watches"))
    }
    fn list_watch_results(&self, session_id: &str) -> CoreResult<Vec<crate::DebugVariable>> {
        self.snapshot(session_id)
            .map(|snap| snap.watches)
            .ok_or_else(|| crate::CoreError::InvalidInput("unknown session".into()))
    }
    fn hover(&self, _session_id: &str, _frame_id: i64, _expression: &str) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("debug hover"))
    }
    fn hover_variable(
        &self,
        session_id: &str,
        frame_id: i64,
        expression: &str,
    ) -> CoreResult<crate::DebugVariable> {
        self.hover(session_id, frame_id, expression)
            .map(|value| crate::DebugVariable {
                memory_reference: None,
                name: expression.to_owned(),
                value,
                var_type: None,
                variables_reference: 0,
            })
    }
    fn continue_execution(&self, _session_id: &str) -> CoreResult<()> {
        Ok(())
    }
    fn pause_execution(&self, _session_id: &str) -> CoreResult<()> {
        Ok(())
    }
    fn step_over(&self, _session_id: &str) -> CoreResult<()> {
        Ok(())
    }
    fn step_into(&self, _session_id: &str) -> CoreResult<()> {
        Ok(())
    }
    fn step_out(&self, _session_id: &str) -> CoreResult<()> {
        Ok(())
    }
    fn select_frame(&self, _session_id: &str, _frame_id: i64) -> CoreResult<()> {
        Ok(())
    }
    fn evaluate(
        &self,
        _session_id: &str,
        _frame_id: Option<i64>,
        _expression: &str,
    ) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("dap evaluate"))
    }
    fn evaluate_variable(
        &self,
        session_id: &str,
        frame_id: Option<i64>,
        expression: &str,
    ) -> CoreResult<crate::DebugVariable> {
        self.evaluate(session_id, frame_id, expression)
            .map(|value| crate::DebugVariable {
                memory_reference: None,
                name: expression.to_owned(),
                value,
                var_type: None,
                variables_reference: 0,
            })
    }
    /// Evaluate a multi-statement code fragment in the selected frame.
    /// Adapters without a separate code-fragment evaluator use the REPL
    /// expression path.
    fn evaluate_code_fragment(
        &self,
        session_id: &str,
        frame_id: Option<i64>,
        code: &str,
    ) -> CoreResult<crate::DebugVariable> {
        self.evaluate_variable(session_id, frame_id, code.trim())
    }
    fn snapshot(&self, _session_id: &str) -> Option<DebugSessionSnapshot> {
        None
    }
}

/// ArkUI Previewer 抽象接口（由 `crates/preview` 实现）。
pub trait PreviewService: Send + Sync {
    fn start_debug_preview(
        &self,
        _request: PreviewRequest,
        _config: DebugSessionConfig,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("Previewer (Debug)"))
    }
    fn preview_debug_target(&self) -> Option<crate::PreviewDebugTarget> {
        None
    }
    fn name(&self) -> &'static str;
    fn state(&self) -> PreviewState;
    /// Explain why a file cannot be previewed before a session is started.
    fn preview_entry_problem(&self, entry_file: &Path) -> Option<crate::PreviewEntryProblem> {
        crate::preview_entry_problem(entry_file)
    }
    fn start_preview(&self, entry_file: &Path) -> CoreResult<()>;
    fn stop_preview(&self) -> CoreResult<()>;
    /// Queue an incremental build and replace the old session, even on a repeated path.
    fn reload_preview(&self, request: PreviewRequest) -> CoreResult<()> {
        self.start_preview(&request.entry_file)
    }
    fn reload_profiles(
        &self,
        mut request: PreviewRequest,
        profiles: &[crate::PreviewDeviceProfile],
        _mode: crate::PreviewReload,
    ) -> CoreResult<()> {
        let [profile] = profiles else {
            return Err(crate::CoreError::NotImplemented(
                "multiple preview profiles",
            ));
        };
        request.target.profile = profile.clone();
        self.reload_preview(request)
    }
    fn poll_profile(&self, index: usize) -> (PreviewState, PreviewUpdate) {
        if index == 0 {
            (self.state(), self.poll_preview())
        } else {
            (PreviewState::Stopped, PreviewUpdate::default())
        }
    }
    fn send_profile_input(&self, index: usize, event: PreviewInputEvent) -> CoreResult<()> {
        if index == 0 {
            self.send_input(event)
        } else {
            Err(crate::CoreError::NotImplemented(
                "multiple preview profiles",
            ))
        }
    }
    /// Save the bitmap displayed at capture time, without host selection overlays.
    fn save_preview_frame(&self, _path: &Path, _frame: &crate::PreviewFrame) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("preview screenshot"))
    }
    fn create_preview_mocks(&self, _root: &Path, _entry: &Path) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("preview mock generation"))
    }
    fn send_input(&self, _event: PreviewInputEvent) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("preview input"))
    }
    /// Consume pending changes. Unchanged frames are never copied into the UI.
    fn poll_preview(&self) -> PreviewUpdate {
        PreviewUpdate::default()
    }
    fn render_snapshot(
        &self,
        entry_file: &Path,
        _source: Option<&str>,
        _toolchain: &ToolchainSettings,
    ) -> CoreResult<PreviewSnapshot> {
        Err(crate::CoreError::NotImplemented(
            if entry_file.as_os_str().is_empty() {
                "previewer"
            } else {
                "ArkUI Previewer snapshot"
            },
        ))
    }
    /// Discover authorized `preview.inspectorExtension` plugin contributions.
    fn plugin_preview_extensions(&self) -> Vec<crate::plugin::PreviewExtensionSpec> {
        Vec::new()
    }
    /// Evaluate authorized `preview.inspectorExtension` contributions on a preview snapshot.
    fn inspect_with_plugins(
        &self,
        _snapshot: &PreviewSnapshot,
        _selected: Option<&crate::PreviewNode>,
    ) -> Vec<crate::plugin::PluginPreviewInspection> {
        Vec::new()
    }
}

/// Profiler 性能与内存分析抽象接口（由 `crates/profiler` 实现）。
pub trait ProfilerService: Send + Sync {
    fn quality_history(&self, _project: &Path) -> CoreResult<Vec<crate::AppQualityReport>> {
        Ok(Vec::new())
    }
    fn save_quality_report(
        &self,
        _project: &Path,
        _report: &crate::AppQualityReport,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("AppAnalyzer history"))
    }
    fn analyze_quality(
        &self,
        _request: &crate::AppQualityRequest,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::AppQualityReport> {
        Err(crate::CoreError::NotImplemented("AppAnalyzer"))
    }
    /// Run AppAnalyzer and report coarse progress stages. Hosts without live
    /// progress fall back to `analyze_quality`.
    fn analyze_quality_with_progress(
        &self,
        request: &crate::AppQualityRequest,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &(dyn Fn(crate::QualityStage) + Send + Sync),
    ) -> CoreResult<crate::AppQualityReport> {
        let _ = progress;
        self.analyze_quality(request, cancel)
    }
    fn capture_graphics(
        &self,
        _device: &str,
        _bundle: &str,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::GraphicsFrameCapture> {
        Err(crate::CoreError::NotImplemented("Graphics Profiler"))
    }
    fn overdraw(
        &self,
        _frame: &crate::GraphicsFrameCapture,
        _count: usize,
    ) -> Vec<crate::OverdrawRegion> {
        Vec::new()
    }
    /// Capture one or more Graphics Profiler frames. Implementations that
    /// only support the AppAnalyzer frame return a single capture.
    fn capture_graphics_profiler(
        &self,
        device_id: &str,
        bundle: &str,
        _settings: &crate::GraphicsProfilerPreferences,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<Vec<crate::GraphicsFrameCapture>> {
        self.capture_graphics(device_id, bundle, cancel)
            .map(|frame| vec![frame])
    }
    fn render_quality_report(
        &self,
        _report: &crate::AppQualityReport,
        _format: crate::QualityFormat,
    ) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("AppAnalyzer export"))
    }

    /// Attach to exactly one running, debuggable application. No HiLog fallback
    /// unless explicitly requested by calling inspect_network separately.
    fn inspect_ark_network(
        &self,
        _device_id: &str,
        _bundle: &str,
        _pid: Option<u32>,
        _cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> CoreResult<Arc<dyn crate::NetworkCapture>> {
        Err(crate::CoreError::NotImplemented("ArkJS Inspector Network"))
    }

    fn inspect_network(
        &self,
        _device_id: &str,
        _bundle: &str,
    ) -> CoreResult<Arc<dyn crate::NetworkCapture>> {
        Err(crate::CoreError::NotImplemented("inspect_network"))
    }
    fn symbolicate_cloud_fault(
        &self,
        _fault: &crate::cloud::Fault,
        _root: &Path,
        _archive: Option<&Path>,
        _tools: &ToolchainSettings,
        _cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> CoreResult<crate::SymbolicatedFaultLog> {
        Err(crate::CoreError::NotImplemented("APM symbolication"))
    }
    fn start_target(&self, target: crate::ProfileTarget) -> CoreResult<()> {
        self.start_capture(&target.device_id, target.kind)
    }
    fn live_monitor(&self) -> Vec<crate::MonitorSample> {
        Vec::new()
    }
    fn stop_monitor(&self) -> CoreResult<ProfileReport> {
        Err(crate::CoreError::NotImplemented("Realtime Monitor"))
    }
    fn export_profile(&self, _report: &ProfileReport, _path: &Path) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("Session export"))
    }
    fn symbolize_profile(
        &self,
        _report: &mut ProfileReport,
        _root: &Path,
        _tools: &crate::ToolchainSettings,
        _options: &crate::FaultLogOptions,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("Profile symbols"))
    }
    fn import_profile(&self, _path: &Path) -> CoreResult<ProfileReport> {
        Err(crate::CoreError::NotImplemented("profile import"))
    }
    /// Discard an insight recording without interrupting a parallel monitor.
    fn cancel_recording(&self) {
        self.cancel_capture()
    }
    fn cancel_capture(&self) {}
    fn live_timeline(&self) -> Vec<crate::ProfilePoint> {
        Vec::new()
    }
    fn live_energy(&self) -> Vec<crate::energy::EnergySample> {
        Vec::new()
    }
    fn compare_heap(
        &self,
        _before: &crate::HeapSnapshotReport,
        _after: &crate::HeapSnapshotReport,
    ) -> CoreResult<crate::HeapSnapshotReport> {
        Err(crate::CoreError::NotImplemented("heap comparison"))
    }
    fn name(&self) -> &'static str;
    fn start_capture(&self, device_id: &str, kind: ProfileSampleKind) -> CoreResult<()>;
    fn stop_capture(&self, device_id: &str) -> CoreResult<()>;
    fn latest_report(&self) -> Option<ProfileReport> {
        None
    }
    fn parse_cpuprofile(&self, _raw_json: &str) -> CoreResult<ProfileReport> {
        Err(crate::CoreError::NotImplemented("cpuprofile parser"))
    }
    fn symbolicate_faultlog(
        &self,
        raw: &str,
        workspace_root: &Path,
        toolchain: &ToolchainSettings,
    ) -> CoreResult<crate::SymbolicatedFaultLog> {
        self.symbolicate_faultlog_with_options(raw, workspace_root, toolchain, &Default::default())
    }
    fn symbolicate_faultlog_with_options(
        &self,
        _raw: &str,
        _workspace_root: &Path,
        _toolchain: &ToolchainSettings,
        _options: &crate::FaultLogOptions,
    ) -> CoreResult<crate::SymbolicatedFaultLog> {
        Err(crate::CoreError::NotImplemented("FaultLog symbolication"))
    }
    /// Discover authorized `profiler.analyzer` plugin contributions.
    fn plugin_profiler_analyzers(&self) -> Vec<crate::plugin::ProfilerAnalyzerSpec> {
        Vec::new()
    }
    /// Execute authorized `profiler.analyzer` plugins on `report` and append lanes/findings.
    fn analyze_with_plugins(
        &self,
        _report: &mut ProfileReport,
    ) -> CoreResult<Vec<crate::plugin::PluginProfilerAnalysis>> {
        Ok(Vec::new())
    }
}

/// PTY programs are selected by purpose. A target ID is never shell source.
#[derive(Clone, Copy)]
pub enum TerminalTarget<'a> {
    Local(Option<&'a Path>),
    Hdc(&'a str),
}
#[derive(Clone, Copy)]
pub struct TerminalLaunch<'a> {
    pub cwd: &'a Path,
    pub target: TerminalTarget<'a>,
    pub environment: &'a std::collections::BTreeMap<String, String>,
    pub toolchain: &'a ToolchainSettings,
    pub cols: u16,
    pub rows: u16,
}

/// 交互式伪终端会话抽象接口（由 `crates/device` 实现）。
pub trait TerminalService: Send + Sync {
    fn name(&self) -> &'static str;
    /// Installed interactive shells available to the predefined-session menu.
    fn shells(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    /// Open an IDE session with the current project tools and user overrides.
    fn open_terminal(&self, launch: TerminalLaunch<'_>) -> CoreResult<u64> {
        match launch.target {
            TerminalTarget::Local(shell) => self.open_session_with_env(
                launch.cwd,
                shell,
                launch.cols,
                launch.rows,
                launch.environment,
            ),
            TerminalTarget::Hdc(_) => Err(crate::CoreError::NotImplemented("HDC terminal")),
        }
    }
    /// An absent shell selects the platform default.
    fn open_session(
        &self,
        cwd: &Path,
        shell: Option<&Path>,
        cols: u16,
        rows: u16,
    ) -> CoreResult<u64>;
    /// Additional variables are scoped to the new PTY process.
    fn open_session_with_env(
        &self,
        cwd: &Path,
        shell: Option<&Path>,
        cols: u16,
        rows: u16,
        env: &std::collections::BTreeMap<String, String>,
    ) -> CoreResult<u64> {
        if !env.is_empty() {
            return Err(crate::CoreError::NotImplemented("terminal environment"));
        }
        self.open_session(cwd, shell, cols, rows)
    }
    fn write_input(&self, session_id: u64, data: &[u8]) -> CoreResult<()>;
    fn resize_session(&self, session_id: u64, cols: u16, rows: u16) -> CoreResult<()>;
    /// Some(empty) means idle. None signals EOF only after all buffered bytes were read.
    fn drain_output(&self, session_id: u64) -> CoreResult<Option<Vec<u8>>>;
    fn close_session(&self, session_id: u64) -> CoreResult<()>;
}

/// 文件日志记录抽象接口（由 `crates/log` 实现）。
pub trait LogService: Send + Sync {
    fn name(&self) -> &'static str;
    fn level(&self) -> LogRecordLevel;
    fn set_level(&self, level: LogRecordLevel);
    fn log_dir(&self) -> PathBuf;
    fn current_log_file(&self) -> PathBuf;
    fn write(&self, level: LogRecordLevel, module: &str, message: &str) -> CoreResult<bool>;
    fn recent_lines(&self, limit: usize) -> CoreResult<Vec<String>>;
    /// 宿主是否提供最近错误读取能力；未接入可读文件日志时返回 `false`。
    fn supports_recent_errors(&self) -> bool {
        false
    }
    /// 读取最近错误记录（最新在前），由 `crates/log` 统一脱敏并屏蔽敏感内容。
    fn recent_errors(&self, _limit: usize) -> CoreResult<Vec<String>> {
        Err(crate::CoreError::NotImplemented("recent errors"))
    }
}

/// 独立语言扩展工具链抽象接口（分别由 `crates/cj`、`crates/rs`、`crates/cpp` 实现）。
pub trait LanguageToolchainService: Send + Sync {
    fn cpp_assistant(&self) -> Option<&dyn crate::cpp::CppAssistant> {
        None
    }
    fn name(&self) -> &'static str;
    fn language(&self) -> LanguageId;
    fn detect_toolchain(
        &self,
        workspace_root: Option<&Path>,
        toolchain: &ToolchainSettings,
    ) -> LanguageToolchainReport;
    fn build_command_preview(
        &self,
        workspace_root: &Path,
        toolchain: &ToolchainSettings,
    ) -> CoreResult<Vec<String>>;

    /// Called on a worker. Nonzero exits still return the compiler's diagnostics.
    fn run(
        &self,
        _action: LanguageBuildAction,
        _job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        Err(crate::CoreError::NotImplemented("native build"))
    }
    fn run_build(&self, job: &mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport> {
        self.run(LanguageBuildAction::Build, job)
    }
    fn run_clean(&self, job: &mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport> {
        self.run(LanguageBuildAction::Clean, job)
    }
    fn detect_bindings(&self, _root: &Path) -> CoreResult<Vec<PathBuf>> {
        Ok(Vec::new())
    }
    /// Return the missing counterpart under the caret without writing a file.
    fn binding_edit(
        &self,
        _file: &Path,
        _text: &str,
        _cursor: TextPosition,
        _buffers: &std::collections::BTreeMap<PathBuf, String>,
    ) -> CoreResult<Option<crate::BindingEdit>> {
        Ok(None)
    }
    fn generate_bindings(
        &self,
        _job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        Err(crate::CoreError::NotImplemented("binding generation"))
    }
    /// Format the unsaved buffer. Never rewrite the source file.
    /// Return `CoreError::MissingFormatter` if the executable is unavailable
    /// so the caller can try a language server before prompting for setup.
    fn format_file_with_style(
        &self,
        path: &Path,
        content: &str,
        settings: &ToolchainSettings,
        _style: crate::model::LanguageStyle,
    ) -> CoreResult<String> {
        self.format_file(path, content, settings)
    }

    fn format_file(
        &self,
        _path: &Path,
        _content: &str,
        _settings: &ToolchainSettings,
    ) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("native formatter"))
    }

    /// Discover the nearest `.clang-tidy` for a C/C++ source file. Returning
    /// `None` means Clang-Tidy checks are not configured for that file.
    fn clang_tidy_config(
        &self,
        _root: &Path,
        _file: &Path,
    ) -> CoreResult<Option<crate::cpp::ClangTidyConfig>> {
        Ok(None)
    }

    /// Run Clang-Tidy through the language toolchain. Missing executables or
    /// configuration yield an empty list so inspection remains available.
    fn clang_tidy(
        &self,
        _root: &Path,
        _file: &Path,
        _settings: &ToolchainSettings,
    ) -> CoreResult<Vec<crate::Diagnostic>> {
        Ok(Vec::new())
    }
}

/// SDK Manager 抽象接口（由 `crates/project` 的 `sdk_manager` 实现）。
pub trait SdkService: Send + Sync {
    fn name(&self) -> &'static str;

    /// 扫描本地 `sdk_path` 下已安装的 API 版本与组件状态。
    fn scan_installed_versions(&self, sdk_root: &Path) -> CoreResult<Vec<SdkInstalledVersion>>;

    /// Describe a user-selected local archive before installation.
    fn offline_sdk_package(
        &self,
        _archive: &Path,
        _api_version: &str,
        _component: crate::SdkComponentKind,
    ) -> CoreResult<SdkPackageInfo> {
        Err(crate::CoreError::NotImplemented("offline SDK import"))
    }

    /// 拉取 OpenHarmony SDK 在线组件清单（支持自定义镜像源与 HTTP 代理）。
    fn list_sdk_packages(
        &self,
        sdk_root: &Path,
        mirror_url: Option<&str>,
        proxy_url: Option<&str>,
    ) -> CoreResult<Vec<SdkPackageInfo>>;

    /// 下载、SHA-256 校验并安全解压指定组件包（支持断点续传与进度回调）。
    fn install_sdk_packages(
        &self,
        sdk_root: &Path,
        packages: &[SdkPackageInfo],
        mirror_url: Option<&str>,
        proxy_url: Option<&str>,
        progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
        cancelled: &(dyn Fn() -> bool + Send + Sync),
    ) -> CoreResult<Vec<SdkInstalledVersion>>;

    /// 卸载指定 API 版本下的某个组件（或整个 API 版本目录）。
    fn uninstall_sdk_package(
        &self,
        sdk_root: &Path,
        api_version: &str,
        component: Option<&str>,
    ) -> CoreResult<()>;

    /// 读取/保存 SDK Manager 配置（安装目录、镜像源、代理）。
    fn load_sdk_manager_config(&self) -> CoreResult<SdkManagerConfig> {
        Ok(SdkManagerConfig::default())
    }
    fn save_sdk_manager_config(&self, _config: &SdkManagerConfig) -> CoreResult<()> {
        Ok(())
    }

    /// 取消当前正在进行的 SDK 任务（默认无操作）。
    fn cancel_sdk_task(&self) -> CoreResult<()> {
        Ok(())
    }
}

/// Blocking service. The host runs it on a worker and owns cancellation.
pub trait TestService: Send + Sync {
    fn create_ui_test(
        &self,
        _project: &ProjectInfo,
        _source: &Path,
        _line: u32,
    ) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("create UI test"))
    }
    fn export_coverage(
        &self,
        _project: &ProjectInfo,
        _files: &[crate::FileCoverage],
        _format: crate::CoverageReportFormat,
    ) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("export test coverage"))
    }
    /// Read an existing coverage report from disk without running tests,
    /// building, or deploying. The service maps source paths to files in
    /// `project`.
    fn import_coverage(
        &self,
        _project: &ProjectInfo,
        _report: &Path,
    ) -> Result<crate::plugin::CoverageImport, crate::plugin::CoverageImportError> {
        Err(crate::plugin::CoverageImportError::Unavailable)
    }

    fn create_test(
        &self,
        _project: &ProjectInfo,
        _source: &Path,
        _line: u32,
        _kind: crate::TestKind,
        _mock: bool,
    ) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("create test"))
    }
    fn export_report(
        &self,
        _project: &ProjectInfo,
        _results: &[crate::TestResult],
        _format: crate::TestReportFormat,
    ) -> CoreResult<PathBuf> {
        Err(crate::CoreError::NotImplemented("export test report"))
    }
    /// Read-only Cloud Testing scope and connection preflight. Hosts without
    /// a cloud test provider report the scope as unconfigured.
    fn cloud_test_preflight(
        &self,
        project: &ProjectInfo,
        request: &crate::CloudTestRequest,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::CloudTestPreflight> {
        crate::CloudTestPreflight::evaluate(project, request, None)
    }
    fn cloud_test_sign_in(&self, _cancel: &std::sync::atomic::AtomicBool) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("cloud testing"))
    }
    /// Build the APP package and submit the confirmed scope for cloud testing.
    fn cloud_test_start(
        &self,
        _project: &ProjectInfo,
        _request: &crate::CloudTestRequest,
        _confirmation: &crate::CloudTestConfirmation,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::CloudTestTask> {
        Err(crate::CoreError::NotImplemented("cloud testing"))
    }
    fn cloud_test_status(
        &self,
        _project: &ProjectInfo,
        _task: &crate::CloudTestTask,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::CloudTestTask> {
        Err(crate::CoreError::NotImplemented("cloud testing"))
    }
    /// Read-only connection and authorization state for AppAnalyzer's remote
    /// real-device selector. The provider owns authentication and the returned
    /// devices are the only selectable remote targets. Hosts without a remote
    /// real-device provider report it as unconfigured and must not invent one.
    fn remote_real_device_state(
        &self,
        _bundle: &str,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<crate::CloudTestState> {
        Ok(crate::CloudTestState::Unavailable(
            crate::CloudTestUnavailableReason::NotConfigured,
        ))
    }
    /// Complete the provider's interactive sign-in for remote real devices.
    fn remote_real_device_sign_in(
        &self,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<String> {
        self.cloud_test_sign_in(cancel)
    }
    fn name(&self) -> &'static str;
    fn discover(&self, project: &ProjectInfo) -> CoreResult<Vec<crate::TestSuite>>;
    fn run(
        &self,
        request: &crate::TestRunRequest,
        cancel: &std::sync::atomic::AtomicBool,
        emit: &mut dyn FnMut(crate::TestEvent),
    ) -> CoreResult<crate::TestRunReport>;
}

/// 注入到 UI 层的服务聚合容器，保证 `crates/ui` 不直接依赖任何后端具体实现 crate。
#[derive(Clone)]
pub struct AppServices {
    pub ai: Option<Arc<dyn crate::ai::AiService>>,
    pub tests: Arc<dyn TestService>,
    pub plugins: Arc<dyn crate::plugin::PluginService>,
    pub plugin_tools: Arc<dyn crate::plugin::ToolService>,
    pub lsp: Arc<dyn LspService>,
    pub syntax: Arc<dyn crate::SyntaxService>,
    pub project: Arc<dyn ProjectService>,
    pub sdk: Arc<dyn SdkService>,
    pub build: Arc<dyn BuildService>,
    pub device: Arc<dyn DeviceService>,
    pub dap: Arc<dyn DapService>,
    pub preview: Arc<dyn PreviewService>,
    pub profiler: Arc<dyn ProfilerService>,
    pub terminal: Arc<dyn TerminalService>,
    pub log: Arc<dyn LogService>,
    pub cj: Arc<dyn LanguageToolchainService>,
    pub rs: Arc<dyn LanguageToolchainService>,
    pub cpp: Arc<dyn LanguageToolchainService>,
}
