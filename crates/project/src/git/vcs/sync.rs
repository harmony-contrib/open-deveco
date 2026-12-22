//! One native review spans every authorized checkout. Revalidate all roots
//! first, then guard each individual write against other Git clients. A
//! partial failure never discards work or force-pushes to simulate rollback.
use super::*;
use open_deveco_core::{
    TaskContext,
    git_sync::{Outcome, Plan, Step, supported},
};
use std::{collections::HashSet, path::PathBuf};

fn request(operation: &Operation, generation: u64) -> Request {
    Request {
        operation: operation.clone(),
        generation,
        provider: String::new(),
        git: None,
        confirmation: None,
    }
}

fn step(path: &Path, action: &Request, seen: &mut HashSet<PathBuf>) -> CoreResult<Step> {
    let root = repository_root(path)?;
    let repo = Repository(&root);
    // Two linked worktrees share refs and cannot independently create or
    // checkout the same branch. Catch aliases before any write.
    let common = repo.git(&["rev-parse", "--git-common-dir"])?;
    let common = root
        .join(common.trim_end_matches(['\r', '\n']))
        .canonicalize()
        .map_err(|e| invalid(&e.to_string()))?;
    if !seen.insert(common) {
        return Err(invalid("Duplicate repository or linked worktree"));
    }
    let head = repo.head()?;
    let branch = repo.branch()?;
    let skip = match &action.operation {
        Operation::SwitchBranch { name } if *name == branch => {
            repo.verify_branch(name)?;
            repo.idle_checkout()?;
            true
        }
        Operation::Merge { name } | Operation::MergeBranch { name } => {
            // A branch created in every root often receives commits in just
            // one. An already integrated root must not block the others.
            repo.verify_branch(name)?;
            repo.idle_checkout()?;
            let target = repo.git(&["rev-parse", "--verify", &format!("refs/heads/{name}")])?;
            let check = repo.run(&["merge-base", "--is-ancestor", target.trim(), &head])?;
            match check.exit_code {
                Some(0) => true,
                Some(1) => false,
                _ => return Err(CoreError::ProcessFailed(check.err_summary())),
            }
        }
        Operation::Commit { .. }
        | Operation::Workflow(open_deveco_core::plugin::vcs::Workflow::Commit { .. }) => {
            let changes = repo.status()?;
            if changes.iter().any(|c| c.status == ChangeKind::Conflicted) {
                return Err(invalid("Resolve conflicts before committing"));
            }
            !changes.iter().any(|c| c.staged) && repo.merge_head()?.is_none()
        }
        Operation::CreateBranch { .. } => {
            repo.idle_checkout()?;
            false
        }
        _ => false,
    };
    let preview = if skip {
        None
    } else {
        Some(repo.preview(action, &head)?)
    };
    Ok(Step {
        root,
        branch,
        head,
        preview,
    })
}

pub(crate) fn plan(
    roots: &[PathBuf],
    operation: &Operation,
    generation: u64,
    task: &TaskContext,
) -> CoreResult<Plan> {
    if roots.is_empty() || !supported(operation) {
        return Err(invalid("Select repositories and a supported Git operation"));
    }
    let action = request(operation, generation);
    let mut seen = HashSet::new();
    let mut steps = Vec::new();
    let mut bytes = 0;
    for root in roots {
        task.report(steps.len(), roots.len())?;
        let row = step(root, &action, &mut seen)
            .map_err(|e| invalid(&format!("{} · {e}", root.display())))?;
        if let Some(p) = &row.preview {
            bytes += p.patch.as_ref().map_or(0, String::len) + p.detail.len();
            if bytes > REVIEW_BYTES {
                return Err(invalid("Combined Git review exceeds the preview limit"));
            }
        }
        steps.push(row);
    }
    task.report(roots.len(), roots.len())?;
    if steps.iter().all(|s| s.preview.is_none()) {
        return Err(invalid(
            "No repositories have pending changes for this operation",
        ));
    }
    Ok(Plan {
        operation: operation.clone(),
        generation,
        steps,
    })
}

fn write(row: &Step, action: &Request, task: &TaskContext) -> CoreResult<()> {
    task.check()?;
    let repo = Repository(&row.root);
    let Some(preview) = &row.preview else {
        return Ok(());
    };
    if let Operation::CreateBranch { name } = &action.operation {
        // Create and check out with one Git command. A failed switch must not
        // leave a new branch behind in this repository.
        repo.idle_checkout()?;
        if repo.preview(action, &repo.head()?)? != *preview {
            return Err(invalid("Repository changed since the branch review"));
        }
        repo.git(&[
            "checkout",
            "--no-overwrite-ignore",
            "--no-recurse-submodules",
            "-b",
            name,
            &row.head,
            "--",
        ])?;
    } else {
        repo.write_checked(&Request {
            confirmation: Some(preview.clone()),
            ..action.clone()
        })?;
        if matches!(
            action.operation,
            Operation::Merge { .. } | Operation::Pull | Operation::Workflow(_)
        ) && repo
            .status()?
            .iter()
            .any(|c| c.status == ChangeKind::Conflicted)
        {
            return Err(invalid(
                "Operation paused. Resolve the conflicts in this repository.",
            ));
        }
    }
    Ok(())
}

pub(crate) fn apply(review: &Plan, task: &TaskContext) -> CoreResult<Outcome> {
    let _guard = review::WRITES
        .lock()
        .map_err(|_| invalid("Git transaction unavailable"))?;
    let roots = review
        .steps
        .iter()
        .map(|s| s.root.clone())
        .collect::<Vec<_>>();
    let fresh = plan(&roots, &review.operation, review.generation, task)?;
    if fresh != *review {
        return Err(invalid(
            "Repositories changed since review. Review all roots again.",
        ));
    }
    let mut completed = Vec::new();
    let action = request(&fresh.operation, fresh.generation);
    for (index, row) in fresh.steps.iter().enumerate() {
        let result = (|| {
            task.report(index, roots.len())?;
            // A parent checkout may have removed a nested repository.
            if repository_root(&row.root)? != row.root {
                return Err(invalid("Repository path changed"));
            }
            write(row, &action, task)
        })();
        if let Err(error) = result {
            return Ok(Outcome {
                completed,
                failed: Some((row.root.clone(), error.to_string())),
            });
        }
        if row.preview.is_some() {
            completed.push(row.root.clone());
        }
    }
    Ok(Outcome {
        completed,
        failed: None,
    })
}
