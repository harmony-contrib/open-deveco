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
        Operation::Commit { .. } | Operation::CommitFile { .. } | Operation::Amend { .. }
    )
}

pub(in crate::plugins::vcs) fn review(
    services: &AppServices,
    root: &Path,
    request: &Request,
    draft: &Draft,
    task: Option<&open_deveco_core::TaskContext>,
) -> Result<(Response, Vec<String>), String> {
    let call = |req: &Request| {
        match task {
            Some(context) => services.project.git_vcs_with_progress(root, req, context),
            None => services.project.git_vcs(root, req),
        }
        .map_err(|e| e.to_string())
    };
    let plan = call(request)?;
    if !committing(&request.operation)
        || request.confirmation.is_some()
        || !(draft.analyze || draft.reformat)
    {
        return Ok((plan, vec![]));
    }
    let only = request.operation.path().map(str::to_owned);
    let Response::Snapshot(Snapshot::Sources(before)) = call(&Request {
        operation: Operation::Query(Query::Sources { only: only.clone() }),
        ..request.clone()
    })?
    else {
        return Err("Unexpected Git sources".into());
    };
    let mut warnings = Vec::new();
    let mut after = before.clone();
    for source in &mut after {
        let path = root.join(&source.path);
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
                if d.severity == DiagnosticSeverity::Error {
                    warnings.push(format!(
                        "{}:{}:{} · {}",
                        source.path, d.line, d.column, d.message
                    ));
                }
            }
        }
    }
    if plan != call(request)? {
        return Err("Git commit preview expired".into());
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

pub(in crate::plugins::vcs) fn submit_commit(push: bool, amend: bool) {
    let draft = crate::projects::local::<Draft>().get_untracked();
    let only = crate::projects::local::<Window>().with_untracked(|w| w.only.clone());
    let message = draft.message;
    let op = if let Some(path) = only {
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
