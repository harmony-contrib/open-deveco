use super::*;
use open_deveco_core::TaskContext;
use std::path::PathBuf;

fn initialized(label: &str) -> Repo {
    let repo = Repo::new(label);
    repo.git(&["commit", "--allow-empty", "-m", "base"]);
    repo
}

fn roots(repos: &[&Repo]) -> Vec<PathBuf> {
    repos.iter().map(|r| r.0.canonicalize().unwrap()).collect()
}

fn stage(repo: &Repo, text: &str) {
    std::fs::write(repo.0.join("change.txt"), text).unwrap();
    repo.git(&["add", "--", "change.txt"]);
}

#[test]
fn create_switch_and_merge_use_each_roots_reviewed_head() {
    let a = initialized("sync-a");
    let b = initialized("sync-b");
    let targets = roots(&[&a, &b]);
    let task = TaskContext::default();
    let name = "topic/new".to_string();
    let plan = sync::plan(
        &targets,
        &Operation::CreateBranch { name: name.clone() },
        3,
        &task,
    )
    .unwrap();
    assert_eq!(sync::apply(&plan, &task).unwrap().completed, targets);
    for repo in [&a, &b] {
        assert_eq!(Repository(&repo.0).branch().unwrap(), name);
    }
    b.git(&["commit", "--allow-empty", "-m", "topic"]);
    a.git(&["checkout", "main"]);
    let switch = sync::plan(
        &targets,
        &Operation::SwitchBranch {
            name: "main".into(),
        },
        3,
        &task,
    )
    .unwrap();
    assert!(switch.steps[0].preview.is_none());
    assert_eq!(sync::apply(&switch, &task).unwrap().completed, targets[1..]);
    let merge = sync::plan(&targets, &Operation::MergeBranch { name }, 3, &task).unwrap();
    assert!(merge.steps[0].preview.is_none());
    assert_eq!(sync::apply(&merge, &task).unwrap().completed, targets[1..]);
    for repo in [&a, &b] {
        assert_eq!(Repository(&repo.0).branch().unwrap(), "main");
        repo.git(&["diff", "--exit-code", "HEAD", "topic/new"]);
        repo.git(&["merge-base", "--is-ancestor", "topic/new", "HEAD"]);
    }
}

#[test]
fn stale_root_or_cancellation_prevents_the_first_write() {
    let a = initialized("sync-pre-a");
    let b = initialized("sync-pre-b");
    let targets = roots(&[&a, &b]);
    let task = TaskContext::default();
    let action = Operation::CreateBranch {
        name: "feature".into(),
    };
    assert!(sync::plan(&roots(&[&a, &a]), &action, 1, &task).is_err());
    assert!(sync::plan(&targets, &Operation::AbortMerge, 1, &task).is_err());
    assert!(
        sync::plan(
            &targets,
            &Operation::CreateBranch {
                name: "--force".into()
            },
            1,
            &task
        )
        .is_err()
    );
    let plan = sync::plan(&targets, &action, 1, &task).unwrap();
    let cancelled = TaskContext::default();
    cancelled.cancel();
    assert!(sync::apply(&plan, &cancelled).is_err());
    b.git(&["commit", "--allow-empty", "-m", "elsewhere"]);
    assert!(sync::apply(&plan, &task).is_err());
    b.git(&["branch", "feature"]);
    assert!(sync::plan(&targets, &action, 1, &task).is_err());
    assert_eq!(Repository(&a.0).branches().unwrap(), ["main"]);
}

#[test]
fn commit_uses_only_reviewed_indexes_and_skips_clean_roots() {
    let a = initialized("sync-commit-a");
    let b = initialized("sync-commit-b");
    let c = initialized("sync-commit-c");
    let targets = roots(&[&a, &b, &c]);
    let task = TaskContext::default();
    let action = Operation::Commit {
        message: "shared message".into(),
    };
    stage(&a, "first");
    stage(&b, "old");
    let stale = sync::plan(&targets, &action, 7, &task).unwrap();
    stage(&b, "second");
    assert!(sync::apply(&stale, &task).is_err());
    assert_eq!(Repository(&a.0).head().unwrap(), stale.steps[0].head);
    std::fs::write(a.0.join("change.txt"), "unstaged").unwrap();
    let plan = sync::plan(&targets, &action, 7, &task).unwrap();
    assert!(plan.steps[2].preview.is_none());
    assert_eq!(sync::apply(&plan, &task).unwrap().completed, targets[..2]);
    assert_eq!(
        Repository(&a.0).git(&["show", "HEAD:change.txt"]).unwrap(),
        "first"
    );
    assert_eq!(
        Repository(&b.0).git(&["show", "HEAD:change.txt"]).unwrap(),
        "second"
    );
    assert_eq!(
        std::fs::read_to_string(a.0.join("change.txt")).unwrap(),
        "unstaged"
    );
    assert_eq!(Repository(&c.0).head().unwrap(), plan.steps[2].head);
}

#[test]
fn a_failed_checkout_preserves_completed_changes_and_stops_later_roots() {
    let a = initialized("sync-error-a");
    let b = initialized("sync-error-b");
    let c = initialized("sync-error-c");
    let targets = roots(&[&a, &b, &c]);
    let task = TaskContext::default();
    let action = Operation::CreateBranch {
        name: "feature".into(),
    };
    let plan = sync::plan(&targets, &action, 2, &task).unwrap();
    // A competing Git writer holds a lock on the second destination.
    std::fs::write(b.0.join(".git/refs/heads/feature.lock"), b"").unwrap();
    let outcome = sync::apply(&plan, &task).unwrap();
    assert_eq!(outcome.completed, targets[..1]);
    assert_eq!(outcome.failed.unwrap().0, targets[1]);
    assert_eq!(Repository(&a.0).branch().unwrap(), "feature");
    assert_eq!(Repository(&b.0).branch().unwrap(), "main");
    assert_eq!(Repository(&c.0).branches().unwrap(), ["main"]);
}

#[test]
fn pushes_and_updates_each_roots_own_upstream() {
    use open_deveco_core::{PullStrategy, plugin::vcs::Workflow};

    let a = initialized("sync-client-a");
    let b = initialized("sync-client-b");
    let first = Repo::new("sync-bare-a");
    let second = Repo::new("sync-bare-b");
    let pairs = [(&a, &first, "first"), (&b, &second, "second")];
    for (repo, remote, id) in pairs {
        remote.git(&["config", "core.bare", "true"]);
        repo.git(&[
            "remote",
            "add",
            "origin",
            remote.0.join(".git").to_str().unwrap(),
        ]);
        stage(repo, id);
        repo.git(&["commit", "-m", id]);
    }
    let task = TaskContext::default();
    let targets = roots(&[&a, &b]);
    for action in [Operation::Push, Operation::Fetch] {
        let plan = sync::plan(&targets, &action, 1, &task).unwrap();
        assert_eq!(sync::apply(&plan, &task).unwrap().completed, targets);
    }
    for (repo, remote, id) in pairs {
        let peer = Repo::new("sync-peer");
        peer.git(&[
            "remote",
            "add",
            "origin",
            remote.0.join(".git").to_str().unwrap(),
        ]);
        peer.git(&["pull", "origin", "main"]);
        assert_eq!(
            std::fs::read_to_string(peer.0.join("change.txt")).unwrap(),
            id
        );
        stage(&peer, &format!("from {id}"));
        peer.git(&["commit", "-m", "upstream"]);
        peer.git(&["push", "origin", "main"]);
        repo.git(&["branch", "--set-upstream-to=origin/main", "main"]);
    }
    let update = Operation::Workflow(Workflow::Update {
        strategy: PullStrategy::Merge,
    });
    let plan = sync::plan(&targets, &update, 1, &task).unwrap();
    assert_eq!(sync::apply(&plan, &task).unwrap().completed, targets);
    for (repo, _, id) in pairs {
        assert_eq!(
            std::fs::read_to_string(repo.0.join("change.txt")).unwrap(),
            format!("from {id}")
        );
    }
}

#[test]
fn a_merge_conflict_stops_the_next_repository() {
    let a = initialized("sync-conflict-a");
    let b = initialized("sync-conflict-b");
    for repo in [&a, &b] {
        repo.git(&["checkout", "-b", "topic"]);
        stage(repo, "topic");
        repo.git(&["commit", "-m", "incoming"]);
        repo.git(&["checkout", "main"]);
    }
    stage(&a, "local");
    a.git(&["commit", "-m", "local"]);
    let task = TaskContext::default();
    let targets = roots(&[&a, &b]);
    let merge = sync::plan(
        &targets,
        &Operation::Merge {
            name: "topic".into(),
        },
        1,
        &task,
    )
    .unwrap();
    let result = sync::apply(&merge, &task).unwrap();
    assert!(result.completed.is_empty());
    assert_eq!(result.failed.unwrap().0, targets[0]);
    assert!(Repository(&a.0).merge_head().unwrap().is_some());
    assert_eq!(Repository(&b.0).head().unwrap(), merge.steps[1].head);
}
