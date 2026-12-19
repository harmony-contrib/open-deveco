use open_deveco_core::{CoreError, CoreResult, Diagnostic, LanguageId, TextEdit};
use std::{fs, path::Path, sync::Arc};
use walkdir::WalkDir;

use crate::{
    LspManager,
    oxc_engine::{lint::inspect, policy::Policy},
};

fn inspection_kind(path: &Path) -> Option<LanguageId> {
    match LanguageId::builtin(path)? {
        kind @ (LanguageId::ArkTs | LanguageId::TypeScript | LanguageId::Cpp) => Some(kind),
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
    ) -> CoreResult<Vec<Diagnostic>> {
        let policy = self.lint_policy.load(root)?;
        let mut diagnostics = Vec::new();
        for change in changes {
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
            if !policy.accepts(&path) {
                continue;
            }
            let Some(kind) = inspection_kind(&path) else {
                continue;
            };
            let rows = self.inspect_source(&path, kind, &change.source, &policy);
            diagnostics.extend(rows.into_iter().filter(|d| {
                change
                    .lines
                    .iter()
                    .any(|r| r.contains(&d.line.saturating_sub(1)))
            }));
        }
        Ok(diagnostics)
    }
    fn inspect_source(
        &self,
        path: &Path,
        kind: LanguageId,
        source: &str,
        policy: &Policy,
    ) -> Vec<Diagnostic> {
        if matches!(kind, LanguageId::Cpp | LanguageId::Json5)
            || self.dispatch(path, source).script()
        {
            inspect(path, kind, source, policy, true).diagnostics
        } else {
            Vec::new()
        }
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
        for entry in walk {
            let entry = entry.map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
            let path = entry.path();
            if !entry.file_type().is_file() || !policy.accepts(path) {
                continue;
            }
            let Some(kind) = inspection_kind(path) else {
                continue;
            };
            let text = match open.remove(path) {
                Some(text) => text,
                None => fs::read_to_string(path)
                    .map_err(|e| CoreError::ProcessFailed(format!("{}: {e}", path.display())))?,
            };
            diagnostics.extend(self.inspect_source(path, kind, &text, &policy));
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
