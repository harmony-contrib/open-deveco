use open_deveco_core::plugin::point::ExtensionPoint;
use open_deveco_core::plugin::point::code_insight::{
    InspectionInput, InspectionProvider, TextSpan,
};
use open_deveco_core::{
    CoreError, CoreResult, Diagnostic, DiagnosticSeverity, LanguageId, LintRuleInfo, TextEdit,
    TextPosition, TextRange,
};
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};
use walkdir::WalkDir;

use crate::{
    LspManager,
    oxc_engine::{lint::inspect_with_rtl, policy::Policy},
};

fn parse_severity(raw: &str) -> DiagnosticSeverity {
    match raw.to_ascii_lowercase().as_str() {
        "error" => DiagnosticSeverity::Error,
        "info" | "information" => DiagnosticSeverity::Information,
        "hint" | "suggestion" => DiagnosticSeverity::Hint,
        _ => DiagnosticSeverity::Warning,
    }
}

fn severity_tag(level: DiagnosticSeverity) -> &'static str {
    match level {
        DiagnosticSeverity::Error => "error",
        DiagnosticSeverity::Warning => "warn",
        DiagnosticSeverity::Information => "info",
        DiagnosticSeverity::Hint => "hint",
    }
}

fn lang_aliases(path: &Path, catalog: &open_deveco_core::plugin::Catalog) -> (String, String) {
    if let Some(lang) = catalog.language_for_path(path) {
        return (format!("plugin:{}", lang.id), lang.id.clone());
    }
    let kind = LanguageId::from_path(path, catalog);
    let base = match kind {
        LanguageId::ArkTs => "arkts",
        LanguageId::TypeScript => "typescript",
        LanguageId::Cpp => "cpp",
        LanguageId::Rust => "rust",
        LanguageId::Cangjie => "cangjie",
        LanguageId::Json5 => "json5",
        LanguageId::Css => "css",
        LanguageId::Hml => "hml",
        LanguageId::Idl => "idl",
        LanguageId::Taihe => "taihe",
        LanguageId::CMake => "cmake",
        LanguageId::PlainText => "plaintext",
        LanguageId::Plugin => "plugin",
    };
    (base.to_owned(), base.to_owned())
}

fn inspection_lang_matches(configured: &[String], prefixed: &str, short: &str) -> bool {
    configured.is_empty()
        || configured
            .iter()
            .any(|l| l == "*" || l.eq_ignore_ascii_case(prefixed) || l.eq_ignore_ascii_case(short))
}

fn extract_directive_codes(line: &str) -> Option<(bool, Vec<String>)> {
    let markers = [
        ("codelinter-disable-next-line", false),
        ("codelinter-disable-line", true),
        ("noinspection", false),
        ("eslint-disable-next-line", false),
    ];
    for &(marker, same_line_only) in &markers {
        if let Some(idx) = line.find(marker) {
            let prefix = line[..idx].trim_end();
            let comment_started = prefix.contains("//")
                || prefix.contains("/*")
                || prefix.trim_start().starts_with('#');
            if !comment_started {
                continue;
            }
            let same_line = same_line_only || !line.trim_start().starts_with(['/', '#']);
            let rest = &line[idx + marker.len()..];
            let body = rest
                .split("*/")
                .next()
                .unwrap_or(rest)
                .split("--")
                .next()
                .unwrap_or(rest);
            let codes: Vec<String> = body
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            return Some((same_line, codes));
        }
    }
    None
}

pub(crate) fn is_inline_suppressed(content: &str, line_1_based: u32, code: Option<&str>) -> bool {
    let lines: Vec<&str> = content.lines().collect();
    let idx = line_1_based.saturating_sub(1) as usize;
    let matches_code = |codes: &[String]| -> bool {
        codes.is_empty()
            || codes.iter().any(|c| {
                c == "all"
                    || c == "*"
                    || code.is_some_and(|rule| {
                        c == rule
                            || crate::oxc_engine::policy::canonical_code(c)
                                == crate::oxc_engine::policy::canonical_code(rule)
                    })
            })
    };
    if let Some(cur) = lines.get(idx)
        && let Some((same_line, codes)) = extract_directive_codes(cur)
        && same_line
        && matches_code(&codes)
    {
        return true;
    }
    if idx > 0
        && let Some(prev) = lines.get(idx - 1)
        && let Some((same_line, codes)) = extract_directive_codes(prev)
        && !same_line
        && matches_code(&codes)
    {
        return true;
    }
    false
}

fn inspection_kind(path: &Path) -> Option<LanguageId> {
    match LanguageId::builtin(path)? {
        kind @ (LanguageId::ArkTs
        | LanguageId::TypeScript
        | LanguageId::Cpp
        | LanguageId::Hml
        | LanguageId::Css) => Some(kind),
        LanguageId::Json5 if path.file_name()? == "module.json5" => Some(LanguageId::Json5),
        _ => None,
    }
}

pub(crate) fn generate(root: &Path) -> CoreResult<std::path::PathBuf> {
    use std::io::Write;
    let path = root.join("code-linter.json5");
    let mut file = fs::File::create_new(&path)
        .map_err(|e| CoreError::InvalidInput(format!("{}: {e}", path.display())))?;
    file.write_all(crate::oxc_engine::policy::DEFAULT_CONFIG.as_bytes())
        .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
    Ok(path)
}

impl LspManager {
    pub(super) fn policy_for(&self, path: &Path) -> CoreResult<Arc<Policy>> {
        if let Some(root) = self.workspace_root_snapshot()
            && (path.starts_with(&root) || path.is_relative())
        {
            return self.lint_policy.load(&root);
        }
        if path.is_absolute()
            && let Some(root) = path
                .ancestors()
                .skip(1)
                .find(|p| p.join("code-linter.json5").is_file() || p.join("AppScope").is_dir())
        {
            return self.lint_policy.load(root);
        }
        Ok(Arc::new(Policy::default()))
    }

    pub(super) fn incremental(
        &self,
        root: &Path,
        changes: &[open_deveco_core::LintChange],
        task: &open_deveco_core::TaskContext,
        under: Option<&Path>,
        policy: &Arc<Policy>,
    ) -> CoreResult<Vec<Diagnostic>> {
        let mut diagnostics = Vec::new();
        for (index, change) in changes.iter().enumerate() {
            task.report(index, changes.len())?;
            if !change
                .relative_path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return Err(CoreError::InvalidInput(
                    "Expected a project-relative inspection path".into(),
                ));
            }
            let path = root.join(&change.relative_path);
            if !policy.accepts(&path) || under.is_some_and(|limit| !path.starts_with(limit)) {
                continue;
            }
            let rows = if let Some((resources, _)) = crate::i18n::resource(&path) {
                self.resource_report(
                    resources,
                    policy,
                    Some((&path, &change.source)),
                    crate::i18n::Request::Diagnostics,
                )?
                .diagnostics
            } else if let Some(kind) = inspection_kind(&path) {
                self.inspect_source(&path, kind, &change.source, policy, self.rtl_project(&path))
            } else if self.supports_plugin_inspection(&path) {
                self.inspect_source(&path, LanguageId::Plugin, &change.source, policy, false)
            } else {
                continue;
            };
            diagnostics.extend(rows.into_iter().filter(|d| {
                change
                    .lines
                    .iter()
                    .any(|r| r.contains(&d.line.saturating_sub(1)))
            }));
        }
        task.report(changes.len(), changes.len())?;
        Ok(diagnostics)
    }
    pub(crate) fn has_plugin_inspection_providers(&self) -> bool {
        let Some(service) = self.plugins.service.as_ref() else {
            return false;
        };
        !InspectionProvider::bind(service.as_ref())
            .providers()
            .is_empty()
    }

    pub(crate) fn plugin_lint_rules(&self) -> Vec<LintRuleInfo> {
        let Some(service) = self.plugins.service.as_ref() else {
            return Vec::new();
        };
        let binding = InspectionProvider::bind(service.as_ref());
        let mut out = Vec::new();
        for provider in binding.providers() {
            let Ok(cfg) = &provider.config else {
                continue;
            };
            for rule in &cfg.rules {
                let default_severity = parse_severity(&rule.severity);
                out.push(LintRuleInfo {
                    code: rule.id.clone(),
                    group: if rule.group.is_empty() {
                        format!("Plugin ({})", provider.plugin_id)
                    } else {
                        rule.group.clone()
                    },
                    enabled: rule.enabled,
                    severity: default_severity,
                    default_enabled: rule.enabled,
                    default_severity,
                    scopes: Vec::new(),
                });
            }
        }
        out
    }

    pub(crate) fn supports_plugin_inspection(&self, path: &Path) -> bool {
        let Some(service) = self.plugins.service.as_ref() else {
            return false;
        };
        let catalog = service.catalog();
        if catalog.language_for_path(path).is_some() {
            return true;
        }
        let (prefixed, short) = lang_aliases(path, &catalog);
        InspectionProvider::bind(service.as_ref())
            .providers()
            .iter()
            .any(|p| {
                p.executable
                    && p.config
                        .as_ref()
                        .is_ok_and(|c| inspection_lang_matches(&c.languages, &prefixed, &short))
            })
    }

    pub(crate) fn collect_plugin_inspections(
        &self,
        path: &Path,
        content: &str,
        policy: &Policy,
        selected_range: Option<TextSpan>,
        fix_codes: &[String],
    ) -> CoreResult<Vec<(Diagnostic, Vec<TextEdit>)>> {
        let Some(service) = self.plugins.service.as_ref() else {
            return Ok(Vec::new());
        };
        if !policy.accepts(path) {
            return Ok(Vec::new());
        }
        let catalog = service.catalog();
        let (prefixed, short) = lang_aliases(path, &catalog);
        let binding = InspectionProvider::bind(service.as_ref());
        let uri = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        let mut results = Vec::new();
        for provider in binding.providers() {
            let Ok(cfg) = &provider.config else {
                continue;
            };
            if !provider.executable || !inspection_lang_matches(&cfg.languages, &prefixed, &short) {
                continue;
            }
            let mut enabled_rules = BTreeMap::new();
            let mut any_enabled = false;
            for rule in &cfg.rules {
                let default_level = parse_severity(&rule.severity);
                if let Some(level) =
                    policy.plugin_rule_level_for(path, &rule.id, rule.enabled, default_level)
                {
                    any_enabled = true;
                    enabled_rules.insert(rule.id.clone(), severity_tag(level).to_owned());
                } else {
                    enabled_rules.insert(rule.id.clone(), "off".into());
                }
            }
            if !cfg.rules.is_empty() && !any_enabled {
                continue;
            }
            let input = InspectionInput {
                uri: uri.clone(),
                language: prefixed.clone(),
                text: content.to_owned(),
                enabled_rules,
                selected_range,
                fix_codes: fix_codes.to_vec(),
            };
            let output = match binding.invoke_with_text(&provider.id, content.to_owned(), &input) {
                Ok(output) => output,
                Err(err) => {
                    log::debug!("Inspection provider {} failed: {err}", provider.id);
                    continue;
                }
            };
            for finding in output.findings {
                let line = finding.range.start_line.saturating_add(1);
                let col = finding.range.start_col.saturating_add(1);
                if is_inline_suppressed(content, line, Some(&finding.code)) {
                    continue;
                }
                let default_cfg = cfg.rules.iter().find(|r| r.id == finding.code);
                let default_enabled = default_cfg.is_none_or(|r| r.enabled);
                let default_level = default_cfg.map_or_else(
                    || parse_severity(&finding.severity),
                    |r| parse_severity(&r.severity),
                );
                let Some(severity) = policy.plugin_rule_level_for(
                    path,
                    &finding.code,
                    default_enabled,
                    default_level,
                ) else {
                    continue;
                };
                let range = TextRange {
                    start: TextPosition {
                        line: finding.range.start_line,
                        column: finding.range.start_col,
                    },
                    end: TextPosition {
                        line: finding.range.end_line,
                        column: finding.range.end_col,
                    },
                };
                let diag = Diagnostic {
                    file: path.to_path_buf(),
                    line,
                    column: col,
                    range: Some(range),
                    severity,
                    message: finding.message,
                    code: Some(finding.code),
                };
                let edits = finding
                    .fix_edits
                    .into_iter()
                    .map(|e| TextEdit {
                        range: TextRange {
                            start: TextPosition {
                                line: e.range.start_line,
                                column: e.range.start_col,
                            },
                            end: TextPosition {
                                line: e.range.end_line,
                                column: e.range.end_col,
                            },
                        },
                        new_text: e.new_text,
                    })
                    .collect();
                results.push((diag, edits));
            }
        }
        Ok(results)
    }

    pub(crate) fn plugin_inspection_fixes(
        &self,
        path: &Path,
        content: &str,
        rows: &[Diagnostic],
    ) -> CoreResult<Vec<TextEdit>> {
        let policy = self.policy_for(path)?;
        let fix_codes: Vec<String> = rows.iter().filter_map(|r| r.code.clone()).collect();
        let findings = self.collect_plugin_inspections(path, content, &policy, None, &fix_codes)?;
        let mut edits = Vec::new();
        for (diag, mut fix_edits) in findings {
            if !fix_edits.is_empty()
                && rows.iter().any(|r| {
                    r.file == diag.file
                        && r.code == diag.code
                        && r.line == diag.line
                        && r.column == diag.column
                })
            {
                let mut candidate = edits.clone();
                candidate.extend(fix_edits.iter().cloned());
                if TextEdit::apply_all(content, &candidate).is_ok() {
                    edits.append(&mut fix_edits);
                } else {
                    log::debug!(
                        "Skipping conflicting or invalid plugin fix edits for {:?}",
                        diag.code
                    );
                }
            }
        }
        Ok(edits)
    }

    fn inspect_source(
        &self,
        path: &Path,
        kind: LanguageId,
        source: &str,
        policy: &Policy,
        rtl: bool,
    ) -> Vec<Diagnostic> {
        if matches!(kind, LanguageId::Hml | LanguageId::Css) {
            return crate::lite::diagnostics(path, kind, source);
        }
        let mut rows = self.compatibility(path, source, None).0;
        if kind == LanguageId::Cpp {
            rows.extend(crate::cpp::cached_tidy(self, path, source));
        }
        if matches!(kind, LanguageId::Cpp | LanguageId::Json5)
            || self.dispatch(path, source).script()
        {
            let report = inspect_with_rtl(path, kind, source, policy, true, rtl);
            rows.extend(report.diagnostics);
            if matches!(kind, LanguageId::ArkTs | LanguageId::TypeScript) {
                use crate::oxc_engine::policy::canonical_code;
                let mut external = self.cached_linter_report(path, source);
                crate::oxc_engine::lint::suppress::filter_external(
                    &mut external,
                    policy,
                    &report.directives,
                );
                external.retain(|extra| {
                    !rows.iter().any(|d| {
                        d.line == extra.line
                            && d.column == extra.column
                            && d.code.as_deref().map(canonical_code)
                                == extra.code.as_deref().map(canonical_code)
                    })
                });
                rows.extend(external);
            }
        } else if kind == LanguageId::Plugin
            && let Ok(plugin_rows) = self.dispatch(path, source).first(
                crate::registry::Method::Diagnostics,
                |c| Ok(Some(c.document_diagnostics(path).unwrap_or_default())),
                |d| d.diagnostics().map(Some),
            )
            && let Some(plugin_rows) = plugin_rows
        {
            rows.extend(
                plugin_rows
                    .into_iter()
                    .filter(|d| !is_inline_suppressed(source, d.line, d.code.as_deref())),
            );
        }
        if let Ok(extra) = self.collect_plugin_inspections(path, source, policy, None, &[]) {
            rows.extend(extra.into_iter().map(|(diag, _)| diag));
        }
        rows
    }

    pub(super) fn inspect_selection(
        &self,
        root: &Path,
        under: Option<&Path>,
        groups: &[String],
        changes: Option<&[open_deveco_core::LintChange]>,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<Vec<Diagnostic>> {
        task.check()?;
        if let Some(path) = under
            && path.strip_prefix(root).map_or(true, |p| {
                p.components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            })
        {
            return Err(CoreError::InvalidInput(
                "Expected inspection scope inside the project".into(),
            ));
        }
        let base = self.lint_policy.load(root)?;
        let policy = if groups.is_empty() {
            base.clone()
        } else {
            Arc::new(base.limited(groups))
        };
        let mut rows = if let Some(changes) = changes {
            self.incremental(root, changes, task, under, &policy)?
        } else {
            self.inspect_workspace(root, task, under, &policy)?
        };
        let plugin_group_codes: std::collections::HashSet<String> = if groups.is_empty() {
            Default::default()
        } else {
            base.rules_info_with_plugins(&self.plugin_lint_rules())
                .into_iter()
                .filter(|rule| rule.enabled && groups.contains(&rule.group))
                .map(|rule| rule.code)
                .collect()
        };
        rows.retain(|row| {
            under.is_none_or(|p| row.file.starts_with(p))
                && (groups.is_empty()
                    || row.code.as_deref().is_some_and(|id| {
                        policy.enabled(id)
                            || plugin_group_codes.contains(id)
                            || plugin_group_codes
                                .contains(crate::oxc_engine::policy::canonical_code(id))
                    }))
        });
        Ok(rows)
    }

    fn inspect_workspace(
        &self,
        root: &Path,
        task: &open_deveco_core::TaskContext,
        under: Option<&Path>,
        policy: &Arc<Policy>,
    ) -> CoreResult<Vec<Diagnostic>> {
        task.report(0, 0)?;
        if !root.is_dir() {
            return Err(CoreError::InvalidInput(format!(
                "Not a directory: {}",
                root.display()
            )));
        }
        let mut diagnostics = Vec::new();
        let sdk = self.sdk_root_snapshot();
        let resources = self.resources_snapshot();
        let mut open = self
            .docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(path, doc)| {
                path.starts_with(root)
                    && under.is_none_or(|p| path.starts_with(p))
                    && (matches!(
                        doc.language,
                        LanguageId::ArkTs
                            | LanguageId::TypeScript
                            | LanguageId::Cpp
                            | LanguageId::Json5
                            | LanguageId::Hml
                            | LanguageId::Css
                            | LanguageId::Plugin
                    ) || self.supports_plugin_inspection(path))
            })
            .map(|(path, doc)| (path.clone(), doc.content.clone()))
            .collect::<std::collections::BTreeMap<_, _>>();
        let walk = WalkDir::new(root)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0
                    || (under.is_none_or(|scope| {
                        entry.path().starts_with(scope) || scope.starts_with(entry.path())
                    }) && (!entry.file_type().is_dir() || !policy.ignores_dir(entry.path())))
            });
        let mut roots = std::collections::BTreeSet::new();
        let mut rtl = false;
        let mut files = Vec::new();
        for entry in walk {
            task.check()?;
            let entry = entry.map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
            if entry.file_type().is_dir() {
                rtl |= crate::i18n::rtl_directory(entry.path());
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if let Some((resources, _)) = crate::i18n::resource(path) {
                roots.insert(resources.to_owned());
            }
            let kind = match LanguageId::builtin(path) {
                Some(LanguageId::Json5) if crate::json5_validator::workspace_config(path) => {
                    LanguageId::Json5
                }
                Some(
                    k @ (LanguageId::ArkTs
                    | LanguageId::TypeScript
                    | LanguageId::Cpp
                    | LanguageId::Hml
                    | LanguageId::Css),
                ) if policy.accepts(path) => k,
                _ if policy.accepts(path) && self.supports_plugin_inspection(path) => {
                    LanguageId::Plugin
                }
                _ => continue,
            };
            files.push((entry, kind));
        }
        let directories = roots.len();
        let total = directories + files.len();
        for (index, directory) in roots.into_iter().enumerate() {
            task.report(index, total)?;
            diagnostics.extend(
                self.resource_report(&directory, policy, None, crate::i18n::Request::Diagnostics)?
                    .diagnostics,
            );
        }
        for (index, (entry, kind)) in files.into_iter().enumerate() {
            task.report(directories + index, total)?;
            let path = entry.path();
            let opened = open.contains_key(path);
            let text = match open.remove(path) {
                Some(text) => text,
                None => fs::read_to_string(path)
                    .map_err(|e| CoreError::ProcessFailed(format!("{}: {e}", path.display())))?,
            };
            if kind == LanguageId::Json5 {
                diagnostics.extend(crate::json5_validator::lint_json5_with(
                    path,
                    &text,
                    &resources,
                    Some(root),
                    sdk.as_deref(),
                ));
            }
            if (inspection_kind(path).is_some() || kind == LanguageId::Plugin)
                && policy.accepts(path)
            {
                // A narrowed walk may never enter the sibling resources directory.
                let rtl = rtl || (under.is_some() && self.rtl_project(path));
                diagnostics.extend(self.inspect_source(path, kind, &text, policy, rtl));
                if kind == LanguageId::Cpp && !opened {
                    task.check()?;
                    diagnostics.extend(crate::cpp::workspace_tidy(self, root, path));
                }
            }
        }
        task.report(total, total)?;
        Ok(diagnostics)
    }

    pub(super) fn script_fixes(
        &self,
        path: &Path,
        content: &str,
        selected: Option<&[Diagnostic]>,
    ) -> CoreResult<Vec<TextEdit>> {
        let route = self.dispatch(path, content);
        if !route.script() {
            return Ok(self
                .resource_document(path, content, crate::i18n::Request::Batch)?
                .fixes);
        }
        let policy = self.policy_for(path)?;
        let report = inspect_with_rtl(
            path,
            route.kind,
            content,
            &policy,
            false,
            self.rtl_project(path),
        );
        let fixes = report
            .fixes
            .into_iter()
            .filter(|fix| {
                fix.automatic
                    && selected.is_none_or(|rows| {
                        rows.iter().any(|d| {
                            d.file == path
                                && d.code.as_deref() == Some(fix.code.as_str())
                                && d.range == Some(fix.edit.range)
                                && report.diagnostics.contains(d)
                        })
                    })
            })
            .map(|fix| fix.edit)
            .collect::<Vec<_>>();
        if !fixes.is_empty() {
            let applied = TextEdit::apply_all(content, &fixes)?;
            let allocator = oxc_allocator::Allocator::default();
            let parsed = oxc_parser::Parser::new(
                &allocator,
                &applied,
                crate::oxc_engine::source_type(path, route.kind),
            )
            .parse();
            if !parsed.diagnostics.is_empty() {
                return Err(CoreError::InvalidInput(
                    "Fix would produce invalid syntax".into(),
                ));
            }
        }
        Ok(fixes)
    }
}

#[cfg(test)]
mod progress_tests {
    use super::*;
    use open_deveco_core::{LspService, TaskContext};

    #[test]
    fn reports_full_inspection_units_and_honors_worker_cancellation() {
        let root = tempfile::tempdir().unwrap();
        for name in ["a.ets", "b.ets"] {
            fs::write(root.path().join(name), "let count = 0;").unwrap();
        }
        let server = LspManager::new();
        let task = TaskContext::default();
        server
            .lint_workspace_with_progress(root.path(), &task)
            .unwrap();
        assert_eq!(task.progress(), Some((2, 2)));
        task.cancel();
        assert!(
            server
                .lint_workspace_with_progress(root.path(), &task)
                .is_err()
        );
        assert!(server.index_workspace_with_progress(&task).is_err());
        assert!(server.lint_workspace(root.path()).is_ok());
    }

    struct TidyTool;
    impl open_deveco_core::LanguageToolchainService for TidyTool {
        fn name(&self) -> &'static str {
            "tidy-mock"
        }
        fn language(&self) -> LanguageId {
            LanguageId::Cpp
        }
        fn detect_toolchain(
            &self,
            _root: Option<&Path>,
            _toolchain: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::LanguageToolchainReport {
            open_deveco_core::LanguageToolchainReport {
                language: LanguageId::Cpp,
                backend_name: "tidy-mock".into(),
                available: true,
                sdk_or_root: None,
                compiler_path: None,
                package_manager_path: None,
                lsp_server_path: None,
                project_files: Vec::new(),
                notes: String::new(),
            }
        }
        fn build_command_preview(
            &self,
            _root: &Path,
            _toolchain: &open_deveco_core::ToolchainSettings,
        ) -> CoreResult<Vec<String>> {
            Ok(Vec::new())
        }
        fn clang_tidy_config(
            &self,
            root: &Path,
            _file: &Path,
        ) -> CoreResult<Option<open_deveco_core::cpp::ClangTidyConfig>> {
            Ok(Some(open_deveco_core::cpp::ClangTidyConfig {
                file: root.join(".clang-tidy"),
                checks: vec!["modernize-*".into()],
                ..Default::default()
            }))
        }
        fn clang_tidy(
            &self,
            _root: &Path,
            file: &Path,
            _settings: &open_deveco_core::ToolchainSettings,
        ) -> CoreResult<Vec<Diagnostic>> {
            Ok(vec![Diagnostic {
                file: file.to_path_buf(),
                line: 1,
                column: 1,
                severity: open_deveco_core::DiagnosticSeverity::Warning,
                code: Some("clang-tidy/modernize-use-nullptr".into()),
                message: "use nullptr".into(),
                range: None,
            }])
        }
    }

    #[test]
    fn workspace_inspection_includes_clang_tidy_and_respects_group_selection() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("main.cpp"),
            "int main() { int x = 0; return x; }\n",
        )
        .unwrap();
        let tool: Arc<dyn open_deveco_core::LanguageToolchainService> = Arc::new(TidyTool);
        let server = LspManager::new().with_toolchains([tool]);
        let rows = server.lint_workspace(root.path()).unwrap();
        assert!(rows.iter().any(|row| {
            row.code.as_deref() == Some("clang-tidy/modernize-use-nullptr")
                && row.message == "use nullptr"
        }));
        let native_only = server
            .lint_selection(
                root.path(),
                None,
                &["C/C++ Native".into()],
                None,
                &TaskContext::default(),
            )
            .unwrap();
        assert!(!native_only.iter().any(|row| {
            row.code
                .as_deref()
                .is_some_and(|c| c.starts_with("clang-tidy"))
        }));
        let tidy_only = server
            .lint_selection(
                root.path(),
                None,
                &["C/C++ Clang-Tidy".into()],
                None,
                &TaskContext::default(),
            )
            .unwrap();
        assert!(
            tidy_only
                .iter()
                .any(|row| row.code.as_deref() == Some("clang-tidy/modernize-use-nullptr"))
        );
    }
}
