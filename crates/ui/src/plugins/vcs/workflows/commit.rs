//! Run language tools on the exact content being committed. Changes to the
//! index during the check invalidate its preview instead of bypassing checks.
use super::*;
use open_deveco_core::{AppServices, DiagnosticSeverity};
use std::path::Path;

#[derive(Default, Clone)]
pub(in crate::plugins::vcs) struct CommitIntent {
    pub push: bool,
    pub after_format: Option<Operation>,
}

pub(in crate::plugins::vcs) fn committing(op: &Operation) -> bool {
    matches!(
        op,
        Operation::Workflow(Workflow::Commit { .. })
            | Operation::Commit { .. }
            | Operation::CommitFile { .. }
            | Operation::Amend { .. }
    )
}

pub(in crate::plugins::vcs) fn review(
    services: &AppServices,
    root: &Path,
    request: &Request,
    draft: &Draft,
    task: Option<&open_deveco_core::TaskContext>,
    source_error: String,
    expired: String,
) -> Result<(Response, Vec<String>), String> {
    let call = |req: &Request| {
        match task {
            Some(context) => services.project.git_vcs_with_progress(root, req, context),
            None => services.project.git_vcs(root, req),
        }
        .map_err(|e| e.to_string())
    };
    let plan = call(request)?;
    if !committing(&request.operation) || request.confirmation.is_some() || !draft.has_checks() {
        return Ok((plan, vec![]));
    }
    let only = request.operation.path().map(str::to_owned);
    let Response::Snapshot(Snapshot::Sources(before)) = call(&Request {
        operation: Operation::Query(Query::Sources { only: only.clone() }),
        ..request.clone()
    })?
    else {
        return Err(source_error);
    };
    let mut after = before.clone();
    let warnings = check_sources(services, root, draft, &mut after)?;
    if plan != call(request)? {
        return Err(expired);
    }
    if before != after {
        let updated = call(&Request {
            operation: Operation::Workflow(Workflow::Reformat {
                only,
                before,
                after,
            }),
            ..request.clone()
        })?;
        return Ok((updated, vec![]));
    }
    Ok((plan, warnings))
}

impl Draft {
    pub(in crate::plugins::vcs) fn has_checks(&self) -> bool {
        self.analyze || self.reformat || self.optimize || self.linter || self.todo
    }
}

pub(in crate::plugins::vcs) fn check_sources(
    services: &AppServices,
    root: &Path,
    draft: &Draft,
    sources: &mut [vcs::CommitSource],
) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    let mut files = Vec::new();
    let patterns = if draft.todo {
        services
            .project
            .load_todo_patterns(root)
            .map_err(|e| e.to_string())?
    } else {
        Vec::new()
    };
    for source in sources {
        let path = root.join(&source.path);
        if draft.optimize
            && matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("ets" | "ts" | "js")
            )
        {
            source.text = services
                .lsp
                .organize_imports(&path, &source.text)
                .map_err(|e| e.to_string())?;
        }
        if draft.reformat {
            source.text = services
                .lsp
                .format_document(&path, &source.text)
                .map_err(|e| e.to_string())?;
        }
        if draft.analyze {
            for d in services
                .lsp
                .lint_document(&path, &source.text)
                .map_err(|e| e.to_string())?
            {
                if matches!(
                    d.severity,
                    DiagnosticSeverity::Error | DiagnosticSeverity::Warning
                ) {
                    warnings.push(format!(
                        "{}:{}:{} · {}",
                        source.path, d.line, d.column, d.message
                    ));
                }
            }
        }
        if !patterns.is_empty() {
            for item in services
                .project
                .scan_todo_buffer(&path, &source.text, &patterns, false)
                .map_err(|e| e.to_string())?
            {
                warnings.push(format!(
                    "{}:{}:{} · {}",
                    source.path, item.line, item.column, item.text
                ));
            }
        }
        if draft.linter {
            files.push(open_deveco_core::LintChange {
                relative_path: source.path.clone().into(),
                source: source.text.clone(),
                lines: std::iter::once(0..source.text.lines().count() as u32).collect(),
            });
        }
    }
    if !files.is_empty() {
        for d in services
            .lsp
            .lint_changes(root, &files)
            .map_err(|e| e.to_string())?
        {
            let path = d.file.strip_prefix(root).unwrap_or(&d.file);
            let line = format!("{}:{}:{} · {}", path.display(), d.line, d.column, d.message);
            if !warnings.contains(&line) {
                warnings.push(line);
            }
        }
    }
    Ok(warnings)
}

pub(in crate::plugins::vcs) fn submit_commit(push: bool, amend: bool) {
    let draft = crate::projects::local::<Draft>().get_untracked();
    let only = crate::projects::local::<Window>().with_untracked(|w| w.only.clone());
    let message = draft.message;
    let op = if draft.options != vcs::CommitOptions::default() {
        let mut options = draft.options;
        options.amend = amend && draft.amend;
        Operation::Workflow(Workflow::Commit {
            message,
            only,
            options,
        })
    } else if let Some(path) = only {
        Operation::CommitFile { path, message }
    } else if amend && draft.amend {
        Operation::Amend { message }
    } else {
        Operation::Commit { message }
    };
    crate::projects::local::<Window>().update(|w| {
        w.commit = CommitIntent {
            push,
            after_format: None,
        }
    });
    run(op);
}
