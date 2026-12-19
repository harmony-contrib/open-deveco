use open_deveco_core::{CoreError, CoreResult, Diagnostic, LanguageId, TextEdit};
use std::{fs, path::Path, sync::Arc};
use walkdir::WalkDir;

use crate::{
    LspManager,
    oxc_engine::{
        lint::{inspect, inspect_with_rtl},
        policy::Policy,
    },
};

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

    pub(super) fn inspect_scripts(&self, root: &Path) -> CoreResult<Vec<Diagnostic>> {
        if !root.is_dir() {
            return Err(CoreError::InvalidInput(format!(
                "Not a directory: {}",
                root.display()
            )));
        }
        let policy = self.lint_policy.load(root)?;
        let mut diagnostics = Vec::new();
        let mut open = self
            .open_docs_snapshot()
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>();
        let walk = WalkDir::new(root)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0
                    || !entry.file_type().is_dir()
                    || !policy.ignores_dir(entry.path())
            });
        let mut roots = std::collections::BTreeSet::new();
        let mut rtl = false;
        let mut scripts = Vec::new();
        for entry in walk {
            let entry = entry.map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
            if entry.file_type().is_dir() {
                rtl |= crate::i18n::rtl_directory(entry.path());
            } else if entry.file_type().is_file() {
                if let Some((resources, _)) = crate::i18n::resource(entry.path()) {
                    roots.insert(resources.to_owned());
                } else if matches!(
                    LanguageId::builtin(entry.path()),
                    Some(LanguageId::ArkTs | LanguageId::TypeScript)
                ) {
                    scripts.push(entry);
                }
            }
        }
        for resources in roots {
            diagnostics.extend(
                self.resource_report(&resources, &policy, None, crate::i18n::Request::Diagnostics)?
                    .diagnostics,
            );
        }
        for entry in scripts {
            let path = entry.path();
            if !policy.accepts(path) {
                continue;
            }
            let Some(kind @ (LanguageId::ArkTs | LanguageId::TypeScript)) =
                LanguageId::builtin(path)
            else {
                continue;
            };
            let text = match open.remove(path) {
                Some(text) => text,
                None => fs::read_to_string(path)
                    .map_err(|e| CoreError::ProcessFailed(format!("{}: {e}", path.display())))?,
            };
            if self.dispatch(path, &text).script() {
                diagnostics
                    .extend(inspect_with_rtl(path, kind, &text, &policy, true, rtl).diagnostics);
            }
        }
        Ok(diagnostics)
    }

    pub(super) fn script_fixes(&self, path: &Path, content: &str) -> CoreResult<Vec<TextEdit>> {
        let route = self.dispatch(path, content);
        if !route.script() {
            return Ok(self
                .resource_document(path, content, crate::i18n::Request::Batch)?
                .fixes);
        }
        let policy = self.policy_for(path)?;
        let fixes = inspect(path, route.kind, content, &policy, false)
            .fixes
            .into_iter()
            .filter(|fix| fix.automatic)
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
