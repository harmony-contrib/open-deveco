use open_deveco_core::{CoreError, CoreResult, Diagnostic, LanguageId, TextEdit};
use std::{fs, path::Path, sync::Arc};
use walkdir::WalkDir;

use crate::{
    LspManager,
    oxc_engine::{lint::inspect_with_rtl, policy::Policy},
};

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
            base
        } else {
            Arc::new(base.limited(groups))
        };
        let mut rows = if let Some(changes) = changes {
            self.incremental(root, changes, task, under, &policy)?
        } else {
            self.inspect_workspace(root, task, under, &policy)?
        };
        rows.retain(|row| {
            under.is_none_or(|p| row.file.starts_with(p))
                && (groups.is_empty() || row.code.as_deref().is_some_and(|id| policy.enabled(id)))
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
                    && matches!(
                        doc.language,
                        LanguageId::ArkTs
                            | LanguageId::TypeScript
                            | LanguageId::Cpp
                            | LanguageId::Json5
                            | LanguageId::Hml
                            | LanguageId::Css
                    )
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
            if inspection_kind(path).is_some() && policy.accepts(path) {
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
