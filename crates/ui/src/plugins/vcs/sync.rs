//! All-roots reviews are native-only. The summary never authorizes a write:
//! only the original typed plan may be confirmed, once, for the same roots.
use super::*;
use open_deveco_core::git_sync::{Outcome, Plan, Step};
use std::fmt::Write;

pub(super) fn scope(
    intent: &Intent,
    review: Option<&Plan>,
    roots: &[PathBuf],
    enabled: bool,
) -> Result<Option<Vec<PathBuf>>, ()> {
    let selected = match intent {
        Intent::Review if enabled => roots.to_vec(),
        Intent::Confirm => {
            let Some(plan) = review else {
                // A single-root preview must stay single-root even if the user
                // has turned on synchronization in another menu since.
                return Ok(None);
            };
            plan.steps.iter().map(|s| s.root.clone()).collect()
        }
        Intent::JointPush(committed) => committed.clone(),
        _ => return Ok(None),
    };
    if !enabled || selected.is_empty() || selected.iter().any(|p| !roots.contains(p)) {
        return Err(());
    }
    Ok(Some(selected))
}

fn origin(row: &Step) -> String {
    format!("{} · {} · {:.12}", row.root.display(), row.branch, row.head)
}

fn aggregate(plan: &Plan) -> vcs::Preview {
    let mut detail = nsh_core::t!("sync_repos.review");
    if matches!(plan.operation, Operation::CreateBranch { .. }) {
        detail.push('\n');
        detail.push_str(&nsh_core::t!("sync_repos.create"));
    }
    let mut patch = String::new();
    let skipped = nsh_core::t!("sync_repos.skipped");
    for step in &plan.steps {
        let _ = write!(
            detail,
            "\n\n{}\n{}",
            origin(step),
            step.preview
                .as_ref()
                .map_or(skipped.as_str(), |p| p.detail.as_str())
        );
        if let Some(diff) = step.preview.as_ref().and_then(|p| p.patch.as_ref()) {
            let _ = writeln!(patch, "{}\n{diff}", origin(step));
        }
    }
    vcs::Preview {
        provider: String::new(),
        generation: plan.generation,
        operation: plan.operation.clone(),
        detail,
        patch: (!patch.is_empty()).then_some(patch),
        revision: String::new(),
        target_revision: None,
    }
}

fn failure(plan: &Plan, outcome: &Outcome, failed: &(PathBuf, String)) -> String {
    let mut report = format!(
        "{} · {}\n{}",
        nsh_core::t!("sync_repos.failed"),
        failed.0.display(),
        failed.1
    );
    for step in &plan.steps {
        let status = if step.root == failed.0 {
            "sync_repos.failed"
        } else if outcome.completed.contains(&step.root) {
            "sync_repos.done"
        } else if step.preview.is_none() {
            "sync_repos.skipped"
        } else {
            "sync_repos.pending"
        };
        let _ = write!(report, "\n\n{} · {}", nsh_core::t!(status), origin(step));
    }
    let _ = write!(report, "\n\n{}", nsh_core::t!("sync_repos.recover"));
    report
}

enum Ready {
    Review(Arc<Plan>, Vec<String>),
    Applied(Arc<Plan>, Outcome),
}

pub(super) fn submit(
    root: PathBuf,
    request: Request,
    roots: Vec<PathBuf>,
    approved: Option<Arc<Plan>>,
    serial: u64,
    push: bool,
) {
    let (id, task) = store::tasks::start_remote("sync_repos.title", &root);
    let services = app_services();
    let draft = crate::projects::local::<Draft>().get_untracked();
    let source_error = nsh_core::t!("failures.git_sources");
    let expired = nsh_core::t!("failures.git_expired");
    let reformat = nsh_core::t!("sync_repos.reformat");
    let monitor = task.clone();
    background_task(
        move |_| {
            if let Some(plan) = approved {
                if plan.operation != request.operation || plan.generation != request.generation {
                    return Err(expired);
                }
                let result = services
                    .project
                    .git_sync_apply(&plan, &task)
                    .map_err(|e| e.to_string())?;
                return Ok(Ready::Applied(plan, result));
            }
            let plan = services
                .project
                .git_sync_plan(&roots, &request.operation, request.generation, &task)
                .map_err(|e| e.to_string())?;
            if plan.operation != request.operation
                || plan.generation != request.generation
                || !plan.steps.iter().map(|s| &s.root).eq(roots.iter())
            {
                return Err(expired);
            }
            let mut warnings = Vec::new();
            if workflows::committing(&plan.operation) && draft.has_checks() {
                for step in &plan.steps {
                    let Some(original) = &step.preview else {
                        continue;
                    };
                    task.check().map_err(|e| e.to_string())?;
                    let (result, issues) = workflows::review(
                        &services,
                        &step.root,
                        &request,
                        &draft,
                        Some(&task),
                        source_error.clone(),
                        expired.clone(),
                    )?;
                    let Response::Preview(checked) = result else {
                        return Err(expired);
                    };
                    if matches!(
                        checked.operation,
                        Operation::Workflow(vcs::Workflow::Reformat { .. })
                    ) {
                        return Err(format!("{} · {reformat}", step.root.display()));
                    }
                    if checked != *original {
                        return Err(expired);
                    }
                    warnings.extend(
                        issues
                            .into_iter()
                            .map(|i| format!("{} · {i}", step.root.display())),
                    );
                }
            }
            Ok(Ready::Review(Arc::new(plan), warnings))
        },
        move |result| {
            store::tasks::finish(id);
            let state = crate::projects::local::<Window>();
            if !state.with_untracked(|w| w.serial == serial && current(w)) {
                return;
            }
            state.update(|w| w.busy = false);
            match result {
                Ok(Ready::Review(_, _)) | Err(_) if monitor.cancelled() => {
                    state.update(|w| w.error = Some(nsh_core::t!("tasks.cancelled")))
                }
                Ok(Ready::Review(plan, warnings)) => {
                    let summary = aggregate(&plan);
                    state.update(|w| {
                        w.joint = Some(plan);
                        w.result = Some(Arc::new(Response::Preview(summary)));
                        w.warnings = warnings;
                    });
                }
                Ok(Ready::Applied(plan, outcome)) => {
                    for root in &outcome.completed {
                        let previous = plan
                            .steps
                            .iter()
                            .find(|step| &step.root == root)
                            .map(|step| step.branch.as_str());
                        store::git::apply_branch_operation(root, &plan.operation, previous);
                    }
                    if changes_worktree(&plan.operation)
                        || matches!(plan.operation, Operation::CreateBranch { .. })
                    {
                        let roots = plan
                            .steps
                            .iter()
                            .map(|s| s.root.clone())
                            .collect::<Vec<_>>();
                        store::refresh_after_branch_switches(&roots);
                    } else {
                        store::git::refresh();
                    }
                    if let Some(failed) = &outcome.failed {
                        let message = failure(&plan, &outcome, failed);
                        store::notices::post(
                            store::notices::Level::Error,
                            message.clone(),
                            Some(store::notices::Action::Git),
                        );
                        state.update(|w| w.error = Some(message));
                        return;
                    }
                    let done = format!(
                        "{} · {}",
                        nsh_core::t!("sync_repos.done"),
                        outcome.completed.len()
                    );
                    store::notices::post(
                        store::notices::Level::Success,
                        done.clone(),
                        Some(store::notices::Action::Git),
                    );
                    crate::projects::local::<Draft>().update(|d| match &plan.operation {
                        Operation::Commit { message }
                        | Operation::Workflow(vcs::Workflow::Commit { message, .. })
                            if d.message == *message =>
                        {
                            d.message.clear();
                            d.amend = false;
                            d.options = Default::default();
                        }
                        Operation::CreateBranch { name } if d.branch == *name => d.branch.clear(),
                        _ => (),
                    });
                    if push && workflows::committing(&plan.operation) {
                        super::submit(Operation::Push, Intent::JointPush(outcome.completed));
                    } else {
                        run(Operation::Status);
                        state.update(|w| w.notice = Some(done));
                    }
                }
                Err(message) => state.update(|w| w.error = Some(message)),
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation_cannot_expand_the_reviewed_roots() {
        let roots = vec![PathBuf::from("one"), PathBuf::from("two")];
        let scope_after_commit = vec![roots[1].clone()];
        let plan = Plan {
            generation: 1,
            operation: Operation::Push,
            steps: vec![Step {
                root: roots[1].clone(),
                branch: "main".into(),
                head: "head".into(),
                preview: None,
            }],
        };
        assert_eq!(scope(&Intent::Review, None, &roots, false), Ok(None));
        assert_eq!(
            scope(&Intent::Review, None, &roots, true),
            Ok(Some(roots.clone()))
        );
        assert_eq!(scope(&Intent::SinglePush, None, &roots, true), Ok(None));
        assert_eq!(scope(&Intent::Confirm, None, &roots, true), Ok(None));
        assert_eq!(
            scope(
                &Intent::JointPush(scope_after_commit.clone()),
                None,
                &roots,
                true
            ),
            Ok(Some(scope_after_commit.clone()))
        );
        assert_eq!(
            scope(&Intent::Confirm, Some(&plan), &roots, true),
            Ok(Some(scope_after_commit))
        );
        assert!(scope(&Intent::Confirm, Some(&plan), &roots, false).is_err());
        assert!(scope(&Intent::Confirm, Some(&plan), &roots[..1], true).is_err());
    }
}
