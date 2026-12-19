use open_deveco_core::{CoreError, CoreResult, Diagnostic, LanguageId, TextEdit};
use std::{fs, path::Path, sync::Arc};
use walkdir::WalkDir;

use crate::{
    LspManager,
    oxc_engine::{lint::inspect, policy::Policy},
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

    pub(super) fn inspect_workspace(&self, root: &Path) -> CoreResult<Vec<Diagnostic>> {
        if !root.is_dir() {
            return Err(CoreError::InvalidInput(format!(
                "Not a directory: {}",
                root.display()
            )));
        }
        let policy = self.lint_policy.load(root)?;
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
                    && matches!(
                        doc.language,
                        LanguageId::ArkTs | LanguageId::TypeScript | LanguageId::Json5
                    )
            })
            .map(|(path, doc)| (path.clone(), doc.content.clone()))
            .collect::<std::collections::BTreeMap<_, _>>();
        let walk = WalkDir::new(root)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0
                    || !entry.file_type().is_dir()
                    || !policy.ignores_dir(entry.path())
            });
        for entry in walk {
            let entry = entry.map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
            let path = entry.path();
            if !entry.file_type().is_file() {
                continue;
            }
            let kind = match LanguageId::builtin(path) {
                Some(LanguageId::Json5) if crate::json5_validator::workspace_config(path) => {
                    LanguageId::Json5
                }
                Some(k @ (LanguageId::ArkTs | LanguageId::TypeScript)) if policy.accepts(path) => k,
                _ => continue,
            };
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
                continue;
            }
            diagnostics.extend(self.compatibility(path, &text, None).0);
            if self.dispatch(path, &text).script() {
                diagnostics.extend(inspect(path, kind, &text, &policy, true).diagnostics);
            }
        }
        Ok(diagnostics)
    }

    pub(super) fn script_fixes(&self, path: &Path, content: &str) -> CoreResult<Vec<TextEdit>> {
        let route = self.dispatch(path, content);
        if !route.script() {
            return Ok(Vec::new());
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
