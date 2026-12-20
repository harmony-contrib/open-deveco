mod change_lists;
mod conflicts;

use super::*;
use std::process::Command;

struct Repo(std::path::PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "ode-vcs-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let repo = Self(root);
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo.git(&["config", "user.name", "Open DevEco Test"]);
        repo.git(&["config", "user.email", "test@example.invalid"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.hooksPath", "disabled-hooks"]);
        repo
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn read(&self, operation: Operation) -> Response {
        execute(&self.0, &request(operation)).unwrap()
    }

    fn apply(&self, operation: Operation) {
        let Response::Preview(preview) = self.read(operation.clone()) else {
            panic!("Missing preview");
        };
        let mut action = request(operation);
        action.confirmation = Some(preview);
        assert!(matches!(
            execute(&self.0, &action).unwrap(),
            Response::Applied { .. }
        ));
    }
}

fn request(operation: Operation) -> Request {
    Request {
        provider: String::new(),
        generation: 1,
        operation,
        git: None,
        confirmation: None,
    }
}

#[test]
fn reviews_exact_paths_and_rejects_stale_worktree_and_index() {
    let repo = Repo::new("changes");
    let path = "--literal [sample].txt".to_string();
    let file = repo.0.join(&path);
    std::fs::write(&file, "one\n").unwrap();
    let stage = Operation::Stage { path: path.clone() };
    let unstage = Operation::Unstage { path: path.clone() };
    let commit = Operation::Commit {
        message: "initial".into(),
    };
    let Response::Preview(plan) = repo.read(stage.clone()) else {
        panic!()
    };
    assert!(plan.patch.as_deref().unwrap().contains("+one"));
    assert!(
        matches!(repo.read(Operation::Status),Response::Status{changes,..} if changes[0].status==ChangeKind::Untracked)
    );
    std::fs::write(&file, "two\n").unwrap();
    let mut stale = request(stage.clone());
    stale.confirmation = Some(plan);
    assert!(execute(&repo.0, &stale).is_err());
    repo.apply(stage.clone());
    repo.apply(unstage.clone());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "two\n");
    repo.apply(stage.clone());
    let Response::Preview(preview) = repo.read(commit.clone()) else {
        panic!()
    };
    assert!(preview.patch.as_deref().unwrap().contains("+two"));
    std::fs::write(&file, "three\n").unwrap();
    assert!(
        matches!(repo.read(Operation::Status),Response::Status{changes,..} if changes.len()==2)
    );
    repo.apply(stage.clone());
    let mut stale = request(commit.clone());
    stale.confirmation = Some(preview);
    assert!(execute(&repo.0, &stale).is_err());
    repo.apply(commit);
    assert!(
        matches!(repo.read(Operation::History{path:Some(path.clone())}),Response::History{commits} if commits.len()==1 && commits[0].message=="initial")
    );
    std::fs::write(&file, "four\n").unwrap();
    repo.apply(stage);
    assert!(
        matches!(repo.read(Operation::Diff{path:path.clone(),staged:true}),Response::Diff{patch} if patch.contains("+four"))
    );
    repo.apply(unstage);
    assert!(
        matches!(repo.read(Operation::Diff{path,staged:false}),Response::Diff{patch} if patch.contains("-three"))
    );
    for path in [
        "../outside",
        "/etc/passwd",
        ".git/config",
        ":(glob)*",
        "a/.git/config",
    ] {
        assert!(execute(&repo.0, &request(Operation::Stage { path: path.into() })).is_err());
    }
    std::fs::create_dir(repo.0.join("nested")).unwrap();
    assert!(execute(&repo.0.join("nested"), &request(Operation::Status)).is_err());
}

#[test]
fn branches_and_conflicts_preserve_manual_resolutions() {
    let repo = Repo::new("conflict");
    let file = repo.0.join("conflict.txt");
    let path = "conflict.txt".to_string();
    std::fs::write(&file, "base\n").unwrap();
    repo.git(&["add", "--", &path]);
    repo.git(&["commit", "-m", "base"]);
    repo.apply(Operation::CreateBranch {
        name: "topic".into(),
    });
    assert!(
        matches!(repo.read(Operation::Branches),Response::Branches{current,names} if current=="main" && names.contains(&"topic".to_string()))
    );
    let switch = Operation::SwitchBranch {
        name: "topic".into(),
    };
    std::fs::write(&file, "ours\n").unwrap();
    assert!(execute(&repo.0, &request(switch.clone())).is_err());
    repo.git(&["commit", "-am", "ours"]);
    repo.apply(switch);
    std::fs::write(&file, "theirs\n").unwrap();
    repo.git(&["commit", "-am", "theirs"]);
    repo.apply(Operation::SwitchBranch {
        name: "main".into(),
    });
    let output = Command::new("git")
        .args(["merge", "--no-edit", "topic"])
        .current_dir(&repo.0)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let Response::Conflict { base, ours, theirs } =
        repo.read(Operation::Conflict { path: path.clone() })
    else {
        panic!()
    };
    assert_eq!(base.as_deref(), Some("base\n"));
    assert_eq!(ours.as_deref(), Some("ours\n"));
    assert_eq!(theirs.as_deref(), Some("theirs\n"));
    let resolve = Operation::Resolve { path: path.clone() };
    assert!(execute(&repo.0, &request(resolve.clone())).is_err());
    assert!(execute(&repo.0, &request(Operation::Stage { path })).is_err());
    std::fs::write(&file, "merged\n").unwrap();
    repo.apply(resolve);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "merged\n");
    assert!(
        matches!(repo.read(Operation::Status),Response::Status{changes,..} if changes.len()==1 && changes[0].staged)
    );
}

#[test]
fn fast_forward_is_bound_to_both_heads_and_never_creates_a_commit() {
    let repo = Repo::new("merge");
    let path = "file.txt".to_string();
    let file = repo.0.join(&path);
    std::fs::write(&file, "first\nsecond\n").unwrap();
    repo.git(&["add", "--", &path]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["checkout", "-b", "topic"]);
    std::fs::write(&file, "first\nchanged\n").unwrap();
    repo.git(&["commit", "-am", "change line 2"]);
    repo.git(&["checkout", "main"]);
    let merge = Operation::MergeBranch {
        name: "topic".into(),
    };
    let Response::Preview(review) = repo.read(merge.clone()) else {
        panic!()
    };
    assert!(
        review.detail.contains("change line 2")
            && review.patch.as_deref().unwrap().contains("+changed")
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "first\nsecond\n");
    let mut stale = request(merge.clone());
    stale.confirmation = Some(review);
    std::fs::write(repo.0.join("untracked"), "pending").unwrap();
    assert!(execute(&repo.0, &stale).is_err());
    std::fs::remove_file(repo.0.join("untracked")).unwrap();
    repo.git(&["checkout", "topic"]);
    std::fs::write(&file, "first\nchanged again\n").unwrap();
    repo.git(&["commit", "-am", "advanced topic"]);
    repo.git(&["checkout", "main"]);
    assert!(execute(&repo.0, &stale).is_err());
    let Response::Preview(review) = repo.read(merge.clone()) else {
        panic!()
    };
    let target = review.target_revision.unwrap();
    // A local preference for squashing cannot change fast-forward semantics.
    repo.git(&["config", "branch.main.mergeOptions", "--squash"]);
    repo.apply(merge.clone());
    let Response::History { commits } = repo.read(Operation::History { path: None }) else {
        panic!()
    };
    assert_eq!(commits.len(), 3);
    assert_eq!(commits[0].id, target);
    assert!(execute(&repo.0, &request(merge.clone())).is_err());
    let Response::Blame { lines } = repo.read(Operation::Blame { path: path.clone() }) else {
        panic!()
    };
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].summary, "base");
    assert_eq!(lines[1].line, 2);
    assert_eq!(lines[1].commit, target);
    assert_eq!(lines[1].text, "changed again");
    // Divergence must not produce a merge commit, stash or conflict.
    std::fs::write(&file, "local\n").unwrap();
    repo.git(&["commit", "-am", "local"]);
    repo.git(&["checkout", "topic"]);
    std::fs::write(&file, "topic\n").unwrap();
    repo.git(&["commit", "-am", "remote"]);
    repo.git(&["checkout", "main"]);
    assert!(execute(&repo.0, &request(merge)).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "local\n");
    assert!(
        matches!(repo.read(Operation::Status),Response::Status{changes,..} if changes.is_empty())
    );
}

#[test]
fn hunks_round_trip_independently_and_bind_to_the_rendered_diff() {
    let repo = Repo::new("hunks");
    let path = "two changes.txt".to_owned();
    let file = repo.0.join(&path);
    let original = "a\n1\n2\n3\n4\n5\n6\n7\n8\n9\nz\n";
    std::fs::write(&file, original).unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);
    let modified = original.replace('a', "first").replace('z', "last");
    std::fs::write(&file, &modified).unwrap();
    let hunk = |action, index| {
        let Response::Patch { patch, hunks } = repo.read(Operation::Inspect {
            path: path.clone(),
            staged: action == HunkAction::Unstage,
        }) else {
            panic!()
        };
        assert!(hunks.len() > index);
        Operation::Hunk {
            path: path.clone(),
            action,
            index,
            snapshot: patch,
        }
    };
    let stage = hunk(HunkAction::Stage, 1);
    let stale = hunk(HunkAction::Discard, 0);
    repo.apply(stage);
    assert!(execute(&repo.0, &request(stale)).is_err());
    let staged = Repository(&repo.0)
        .git(&["show", ":two changes.txt"])
        .unwrap();
    assert_eq!(staged, original.replace('z', "last"));
    repo.apply(hunk(HunkAction::Discard, 0));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), staged);
    repo.apply(hunk(HunkAction::Unstage, 0));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), staged);
    repo.apply(Operation::Discard { path: path.clone() });
    assert!(Repository(&repo.0).status().unwrap().is_empty());
    std::fs::write(repo.0.join("scratch"), "keep").unwrap();
    assert!(
        execute(
            &repo.0,
            &request(Operation::Discard {
                path: "scratch".into()
            })
        )
        .is_err()
    );
}

#[test]
fn editor_tracks_unsaved_add_modify_delete_and_blame() {
    let repo = Repo::new("editor");
    let path = "original.rs";
    let original = "abc\nb\nc\nd\ne\nf\ng\n";
    std::fs::write(repo.0.join(path), original).unwrap();
    let initial = editor_info(&repo.0, path, original, true).unwrap();
    assert_eq!(initial.changes[0].added, 7);
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "initial"]);
    let info = editor_info(&repo.0, path, "abc\nB\nc\nd\nf\ng\nextra\n", true).unwrap();
    assert_eq!(
        info.changes
            .iter()
            .map(|c| (c.start, c.removed, c.added))
            .collect::<Vec<_>>(),
        [(1, 1, 1), (4, 1, 0), (6, 0, 1)]
    );
    assert_eq!(info.annotations[0].summary, "initial");
    assert!(info.annotations[1].commit.chars().all(|c| c == '0'));
    assert_eq!(
        std::fs::read_to_string(repo.0.join(path)).unwrap(),
        original
    );
    assert!(editor_info(&repo.0, "../escape", original, false).is_err());
}

#[test]
fn rename_amend_graph_and_safe_delete() {
    let repo = Repo::new("log");
    std::fs::write(repo.0.join("from"), "base\n").unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "initial"]);
    repo.apply(Operation::Amend {
        message: "amended".into(),
    });
    let Response::Graph { rows, .. } = repo.read(Operation::Graph) else {
        panic!()
    };
    let first = &rows[0].commit;
    assert_eq!(first.message, "amended");
    assert!(
        matches!(repo.read(Operation::CommitDiff{id:first.id.clone(),path:Some("from".into())}),Response::Diff{patch} if patch.contains("+base"))
    );
    repo.apply(Operation::CreateBranch {
        name: "archive".into(),
    });
    repo.apply(Operation::DeleteBranch {
        name: "archive".into(),
    });
    assert!(
        execute(
            &repo.0,
            &request(Operation::DeleteBranch {
                name: "main".into()
            })
        )
        .is_err()
    );
    repo.git(&["mv", "from", "to"]);
    let changes = Repository(&repo.0).status().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].status, ChangeKind::Renamed);
    assert_eq!(changes[0].previous.as_deref(), Some("from"));
    repo.apply(Operation::Unstage { path: "to".into() });
    assert!(
        Repository(&repo.0)
            .status()
            .unwrap()
            .iter()
            .all(|c| !c.staged)
    );
}

#[test]
fn local_remote_sync_rechecks_tip_and_uses_upstream_branch() {
    let remote = Repo::new("remote");
    remote.git(&["config", "core.bare", "true"]);
    let repo = Repo::new("client");
    assert!(execute(&repo.0, &request(Operation::Fetch)).is_err());
    let url = remote.0.join(".git");
    repo.git(&["remote", "add", "origin", url.to_str().unwrap()]);
    std::fs::write(repo.0.join("note"), "1").unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "first"]);
    repo.apply(Operation::Push);
    repo.apply(Operation::Fetch);
    repo.git(&["branch", "--set-upstream-to=origin/main", "main"]);
    let other = Repo::new("peer");
    other.git(&["remote", "add", "origin", url.to_str().unwrap()]);
    other.git(&["pull", "origin", "main"]);
    let Response::Preview(preview) = repo.read(Operation::Pull) else {
        panic!()
    };
    let mut changed = request(Operation::Pull);
    changed.confirmation = Some(preview.clone());
    let options = crate::git::Options {
        pull: open_deveco_core::PullStrategy::Merge,
        ..Default::default()
    };
    assert!(crate::git::scoped(options, || execute(&repo.0, &changed)).is_err());
    std::fs::write(other.0.join("note"), "2").unwrap();
    other.git(&["commit", "-am", "second"]);
    other.git(&["push", "origin", "main"]);
    let mut stale = request(Operation::Pull);
    stale.confirmation = Some(preview);
    assert!(execute(&repo.0, &stale).is_err());
    assert_eq!(std::fs::read_to_string(repo.0.join("note")).unwrap(), "1");
    repo.apply(Operation::Pull);
    assert_eq!(std::fs::read_to_string(repo.0.join("note")).unwrap(), "2");
    for mode in [
        open_deveco_core::PullStrategy::Rebase,
        open_deveco_core::PullStrategy::Merge,
    ] {
        let message = format!("{mode:?}");
        std::fs::write(repo.0.join("local"), &message).unwrap();
        repo.git(&["add", "local"]);
        repo.git(&["commit", "-m", &message]);
        std::fs::write(other.0.join("note"), &message).unwrap();
        other.git(&["commit", "-am", &message]);
        other.git(&["push", "origin", "main"]);
        crate::git::scoped(
            crate::git::Options {
                pull: mode,
                ..Default::default()
            },
            || repo.apply(Operation::Pull),
        );
        assert_eq!(
            std::fs::read_to_string(repo.0.join("note")).unwrap(),
            message
        );
        assert_eq!(
            std::fs::read_to_string(repo.0.join("local")).unwrap(),
            message
        );
    }
}

#[test]
fn file_commit_preserves_unrelated_staged_changes_and_compares_revisions() {
    let repo = Repo::new("only");
    for path in ["a.txt", "b.txt"] {
        std::fs::write(repo.0.join(path), "one\n").unwrap();
    }
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);
    let git = Repository(&repo.0);
    let from = git.head().unwrap();
    for path in ["a.txt", "b.txt"] {
        std::fs::write(repo.0.join(path), "two\n").unwrap();
    }
    repo.git(&["add", "b.txt"]);
    repo.apply(Operation::CommitFile {
        path: "a.txt".into(),
        message: "only a".into(),
    });
    let to = git.head().unwrap();
    let changes = git.status().unwrap();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].staged && changes[0].path == "b.txt");
    for base in [None, Some(from.clone())] {
        let Response::CommitFiles { files } = repo.read(Operation::CommitFiles {
            id: to.clone(),
            from: base,
        }) else {
            panic!()
        };
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "a.txt");
    }
    assert!(
        matches!(repo.read(Operation::CompareCommits{from,to,path:None}),Response::Diff{patch} if patch.contains("+two") && !patch.contains("b.txt"))
    );
}

#[test]
fn divergent_merge_abort_resolve_and_graph_parents() {
    let repo = Repo::new("editor-merge");
    let path = "note.txt".to_owned();
    let file = repo.0.join(&path);
    std::fs::write(&file, "base\n").unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["branch", "other"]);
    std::fs::write(&file, "mine\n").unwrap();
    repo.git(&["commit", "-am", "ours"]);
    repo.git(&["checkout", "other"]);
    std::fs::write(&file, "theirs\n").unwrap();
    repo.git(&["commit", "-am", "theirs"]);
    repo.git(&["checkout", "main"]);
    let merge = Operation::Merge {
        name: "other".into(),
    };
    repo.apply(merge.clone());
    assert!(matches!(
        repo.read(Operation::MergeState),
        Response::MergeState { active: true }
    ));
    repo.apply(Operation::AbortMerge);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
    repo.apply(merge);
    let Response::MergeEditor(original) = repo.read(Operation::MergeEditor { path: path.clone() })
    else {
        panic!()
    };
    assert_eq!(original.regions.len(), 1);
    assert_eq!(original.regions[0].ours, "mine\n");
    assert_eq!(original.regions[0].base.as_deref(), Some("base\n"));
    assert_eq!(original.current, "main");
    assert_eq!(original.incoming, "other");
    let resolve = |result| Operation::SaveResolution {
        path: path.clone(),
        original: original.clone(),
        result: open_deveco_core::plugin::vcs::MergeResult::Text(result),
    };
    assert!(
        execute(
            &repo.0,
            &request(resolve(original.working.clone().unwrap()))
        )
        .is_err()
    );
    let action = resolve("mine\ntheirs\n".into());
    let Response::Preview(preview) = repo.read(action.clone()) else {
        panic!()
    };
    std::fs::write(&file, "external edit\n").unwrap();
    let mut stale = request(action.clone());
    stale.confirmation = Some(preview);
    assert!(execute(&repo.0, &stale).is_err());
    std::fs::write(&file, original.working.as_ref().unwrap()).unwrap();
    repo.apply(action);
    repo.apply(Operation::Commit {
        message: "merge both".into(),
    });
    let Response::Graph { rows, .. } = repo.read(Operation::Graph) else {
        panic!()
    };
    assert_eq!(rows[0].parents.len(), 2);
    assert_eq!(rows.len(), 4);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\ntheirs\n");
    assert!(matches!(
        repo.read(Operation::MergeState),
        Response::MergeState { active: false }
    ));
}

#[test]
fn file_graph_connects_visible_revisions_across_unrelated_commits() {
    let repo = Repo::new("path-graph");
    for (path, content) in [("a", "base"), ("b", "other"), ("a", "tip")] {
        std::fs::write(repo.0.join(path), content).unwrap();
        repo.git(&["add", path]);
        repo.git(&["commit", "-m", content]);
    }
    let Response::Graph { rows, .. } = repo.read(Operation::GraphPage {
        filter: Default::default(),
        skip: 0,
        path: Some("a".into()),
        branch: None,
    }) else {
        panic!()
    };
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].parents, [rows[1].commit.id.clone()]);
    assert!(rows[1].parents.is_empty());
}

#[test]
fn nested_refs_filter_the_log_and_checkout_a_tracking_branch() {
    use open_deveco_core::plugin::vcs::{GitRef, RefKind};
    let repo = Repo::new("refs");
    repo.git(&["commit", "--allow-empty", "-m", "base"]);
    repo.git(&["branch", "feature/ui/tabs"]);
    repo.git(&["tag", "release/one"]);
    repo.git(&["remote", "add", "origin", "."]);
    repo.git(&[
        "update-ref",
        "refs/remotes/origin/feature/ui/sidebar",
        "HEAD",
    ]);
    repo.git(&["commit", "--allow-empty", "-m", "tip"]);
    let Response::References { items } = repo.read(Operation::References) else {
        panic!()
    };
    assert_eq!(items.len(), 4);
    for reference in items.iter().filter(|r| r.name != "main") {
        let Response::Graph { rows, .. } = repo.read(Operation::GraphPage {
            filter: Default::default(),
            skip: 0,
            path: None,
            branch: Some(reference.clone()),
        }) else {
            panic!()
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].commit.message, "base");
    }
    assert!(
        execute(
            &repo.0,
            &request(Operation::GraphPage {
                filter: Default::default(),
                skip: 0,
                path: None,
                branch: Some(GitRef {
                    kind: RefKind::Local,
                    name: "../../HEAD".into()
                })
            })
        )
        .is_err()
    );
    repo.apply(Operation::Track {
        name: "origin/feature/ui/sidebar".into(),
    });
    assert_eq!(Repository(&repo.0).branch().unwrap(), "feature/ui/sidebar");
    assert_eq!(
        Repository(&repo.0)
            .git(&["config", "branch.feature/ui/sidebar.remote"])
            .unwrap()
            .trim(),
        "origin"
    );
}

#[test]
fn log_combines_author_directory_date_and_merge_filters_before_pagination() {
    use open_deveco_core::plugin::vcs::{AuthorFilter, LogFilter};
    let repo = Repo::new("log-filters");
    std::fs::create_dir(repo.0.join("src")).unwrap();
    repo.git(&["commit", "--allow-empty", "-m", "base"]);
    repo.git(&["switch", "-c", "topic"]);
    for (path, author, message) in [
        ("src/a", "Ada [dev]", "first"),
        ("b", "Ada [dev]", "outside"),
        ("src/a", "Bob", "other"),
        ("src/a", "Ada [dev]", "second"),
    ] {
        std::fs::write(repo.0.join(path), message).unwrap();
        repo.git(&["add", path]);
        repo.git(&[
            "commit",
            "--author",
            &format!("{author} <a@example.invalid>"),
            "-m",
            message,
        ]);
    }
    repo.git(&["switch", "main"]);
    repo.git(&["merge", "--no-ff", "topic", "-m", "merged"]);
    let log = |skip, path: Option<&str>, author: &str, merges| {
        let Response::Graph { rows, .. } = repo.read(Operation::GraphPage {
            filter: LogFilter {
                author: if author.is_empty() {
                    AuthorFilter::All
                } else {
                    AuthorFilter::Text(author.into())
                },
                days: Some(7),
                merges,
                ..Default::default()
            },
            skip,
            path: path.map(str::to_owned),
            branch: None,
        }) else {
            panic!("Expected graph rows")
        };
        rows.into_iter()
            .map(|r| r.commit.message)
            .collect::<Vec<_>>()
    };
    assert_eq!(log(0, None, "", Some(true)), ["merged"]);
    assert_eq!(
        log(0, Some("src"), "ADA [dev]", Some(false)),
        ["second", "first"]
    );
    assert_eq!(log(1, Some("src"), "ADA [dev]", Some(false)), ["first"]);
    assert!(log(0, None, ".*", None).is_empty());
    let me = || {
        let Response::Graph { rows, .. } = repo.read(Operation::GraphPage {
            branch: None,
            path: None,
            skip: 0,
            filter: LogFilter {
                author: AuthorFilter::Me,
                ..Default::default()
            },
        }) else {
            panic!("Expected my commits")
        };
        rows.into_iter()
            .map(|r| r.commit.message)
            .collect::<Vec<_>>()
    };
    assert_eq!(me(), ["merged", "base"]);
    repo.git(&["config", "user.email", "a@example.invalid"]);
    assert_eq!(me(), ["second", "other", "outside", "first"]);
}

#[test]
fn lint_scope_uses_net_worktree_lines_and_preserves_index() {
    let repo = Repo::new("lint-lines");
    let write = |name: &str, text: &str| std::fs::write(repo.0.join(name), text).unwrap();
    write("a b.ets", "one\ntwo\nthree\nfour\n");
    write("deleted.ts", "gone\n");
    write("trim.ts", "keep\ngone\n");
    write("moved.cpp", "one\ntwo\nthree\n");
    assert_eq!(lint_changes(&repo.0).unwrap().len(), 4);
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "Initial files"]);
    repo.git(&["mv", "moved.cpp", "new.cpp"]);
    write("new.cpp", "one\nTWO\nthree\n");
    write("a b.ets", "ONE\ntwo\nthree\nfour\n");
    repo.git(&["add", "a b.ets"]);
    write("a b.ets", "ONE\ntwo\nTHREE\nfour\n");
    write("trim.ts", "keep\n");
    std::fs::remove_file(repo.0.join("deleted.ts")).unwrap();
    write("new.ts", "a\nb\n");
    write("ignored.txt", "plain");
    let index = std::fs::read(repo.0.join(".git/index")).unwrap();
    let changes = lint_changes(&repo.0).unwrap();
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[0].relative_path, Path::new("a b.ets"));
    assert_eq!(changes[0].lines, vec![0..1, 2..3]);
    assert_eq!(changes[1].relative_path, Path::new("new.cpp"));
    assert_eq!(changes[1].lines.as_slice(), std::slice::from_ref(&(1..2)));
    assert_eq!(changes[2].source, "a\nb\n");
    assert_eq!(changes[2].lines.as_slice(), std::slice::from_ref(&(0..2)));
    assert_eq!(std::fs::read(repo.0.join(".git/index")).unwrap(), index);
}

#[test]
fn lint_scope_includes_resource_elements_without_unrelated_json() {
    let repo = Repo::new("lint-elements");
    let element = repo.0.join("entry/src/main/resources/zh_CN/element");
    std::fs::create_dir_all(&element).unwrap();
    std::fs::write(element.join("string.json"), "{\"string\":[]}").unwrap();
    std::fs::write(element.join("phrases.json5"), "{string:[]}").unwrap();
    std::fs::write(repo.0.join("string.json"), "{}").unwrap();
    let changes = lint_changes(&repo.0).unwrap();
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| {
        c.relative_path
            .starts_with("entry/src/main/resources/zh_CN/element")
    }));
}

mod sync_roots;
mod workflows;

#[test]
fn cancelled_transfer_does_not_leak_into_the_next_git_call() {
    let repo = Repo::new("cancelled-transfer");
    let task = open_deveco_core::TaskContext::default();
    task.cancel();
    let options = crate::git::Options {
        task: Some(task),
        ..Default::default()
    };
    let git = Repository(&repo.0);
    let result = crate::git::scoped(options, || git.transfer(&["--version"]));
    assert!(matches!(result,Err(CoreError::ProcessFailed(reason)) if reason.contains("cancelled")));
    assert!(git.transfer(&["--version"]).is_ok());
}

#[test]
#[cfg(unix)]
fn stopping_a_transfer_interrupts_the_running_git_process() {
    use std::{
        os::unix::fs::PermissionsExt,
        sync::mpsc,
        time::{Duration, Instant},
    };
    let root = tempfile::tempdir().unwrap();
    let binary = root.path().join("test-git");
    std::fs::write(&binary, "#!/bin/sh\n: > started\nexec sleep 8\n").unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let task = open_deveco_core::TaskContext::default();
    let options = crate::git::Options {
        binary: binary.display().to_string(),
        task: Some(task.clone()),
        ..Default::default()
    };
    let path = root.path().to_path_buf();
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let result = crate::git::scoped(options, || Repository(&path).transfer(&["fetch"]));
        tx.send(result).unwrap();
    });
    let start = Instant::now();
    while !root.path().join("started").exists() {
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "Git transfer did not start"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    task.cancel();
    let result = rx
        .recv_timeout(Duration::from_secs(3))
        .expect("running Git was not interrupted");
    worker.join().unwrap();
    assert!(matches!(result,Err(CoreError::ProcessFailed(reason)) if reason.contains("cancelled")));
}

#[test]
fn editor_hunks_do_not_stage_adjacent_changes_or_apply_stale_selections() {
    let repo = Repo::new("editor-nearby");
    let path = "Index.ets";
    let file = repo.0.join(path);
    let original = "first\nsecond\nthird\nfourth\nfifth\n";
    std::fs::write(&file, original).unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);
    let edited = "first\ninserted\nsecond\nTHIRD\nfourth\nlast\nfifth\n";
    std::fs::write(&file, edited).unwrap();
    let info = editor_info(&repo.0, path, edited, false).unwrap();
    assert_eq!(info.changes.len(), 3);
    assert_eq!(&*info.changes[1].original, "third\n");
    let operation = |i: usize| {
        editor_hunk(&repo.0, path, edited, &info.changes[i])
            .unwrap()
            .unwrap()
    };
    let index = || Repository(&repo.0).git(&["show", ":Index.ets"]).unwrap();
    let stale = operation(1);
    // The first insertion shifts the last one by one line in the worktree.
    repo.apply(operation(2));
    assert_eq!(index(), "first\nsecond\nthird\nfourth\nlast\nfifth\n");
    assert!(execute(&repo.0, &request(stale)).is_err());
    let unstage = operation(2);
    assert!(matches!(
        unstage,
        Operation::Hunk {
            action: HunkAction::Unstage,
            ..
        }
    ));
    repo.apply(unstage);
    assert_eq!(index(), original);
    repo.apply(operation(1));
    assert_eq!(index(), original.replace("third", "THIRD"));
    let mut discard = operation(0);
    let Operation::Hunk { action, .. } = &mut discard else {
        panic!()
    };
    *action = HunkAction::Discard;
    repo.apply(discard);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        edited.replace("inserted\n", "")
    );
    assert!(editor_hunk(&repo.0, path, edited, &info.changes[0]).is_err());
}

#[test]
fn editor_hunks_bind_deletions_to_the_gap_and_reject_overlapping_index_edits() {
    let repo = Repo::new("editor-gap");
    let path = "sample.txt";
    let file = repo.0.join(path);
    std::fs::write(&file, "a\nb\nc\nd\ne\n").unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);
    std::fs::write(&file, "a\nb\nc\nd\nstaged\n").unwrap();
    repo.git(&["add", "."]);
    let edited = "a\nc\nd\nother\n";
    std::fs::write(&file, edited).unwrap();
    let info = editor_info(&repo.0, path, edited, false).unwrap();
    assert_eq!(&*info.changes[0].original, "b\n");
    assert_eq!(info.changes[0].added, 0);
    let edit = |i: usize| editor_hunk(&repo.0, path, edited, &info.changes[i]).unwrap();
    assert!(edit(1).is_none());
    repo.apply(edit(0).unwrap());
    assert_eq!(
        Repository(&repo.0).git(&["show", ":sample.txt"]).unwrap(),
        "a\nc\nd\nstaged\n"
    );
}

#[test]
fn group_checkboxes_review_one_exact_atomic_set_in_an_unborn_repository() {
    let repo = Repo::new("group-initial");
    for file in ["a[1].txt", "a1.txt", "--option.txt"] {
        std::fs::write(repo.0.join(file), file).unwrap();
    }
    let changes = || Repository(&repo.0).status().unwrap();
    let selection = changes()
        .into_iter()
        .filter(|c| c.path != "a1.txt")
        .collect::<Vec<_>>();
    let group = Operation::StageGroup {
        changes: selection.clone(),
    };
    assert!(group.writes());
    assert!(serde_json::to_string(&group).is_err());
    let mut guest = request(group.clone());
    guest.provider = "extension".into();
    assert!(execute(&repo.0, &guest).is_err());
    let Response::Preview(plan) = repo.read(group.clone()) else {
        panic!()
    };
    std::fs::write(repo.0.join("a[1].txt"), "changed after review").unwrap();
    let mut stale = request(group.clone());
    stale.confirmation = Some(plan);
    assert!(execute(&repo.0, &stale).is_err());
    assert!(changes().iter().all(|c| !c.staged));

    for bad in [
        vec![],
        vec![selection[0].clone(), selection[0].clone()],
        vec![
            selection[0].clone(),
            VcsChange {
                path: "../escape".into(),
                ..selection[1].clone()
            },
        ],
        vec![
            selection[0].clone(),
            VcsChange {
                staged: true,
                ..selection[1].clone()
            },
        ],
    ] {
        assert!(execute(&repo.0, &request(Operation::StageGroup { changes: bad })).is_err());
    }
    repo.apply(group);
    let current = changes();
    assert_eq!(current.len(), 3);
    assert!(current.iter().all(|c| c.staged == (c.path != "a1.txt")));
    repo.apply(Operation::StageGroup {
        changes: current.into_iter().filter(|c| c.staged).collect(),
    });
    assert!(changes().iter().all(|c| c.status == ChangeKind::Untracked));
}

#[test]
fn restoring_a_group_uses_the_reviewed_rename_source_and_preserves_unrelated_changes() {
    let repo = Repo::new("group-rename");
    for dir in ["src", "dst"] {
        std::fs::create_dir(repo.0.join(dir)).unwrap();
    }
    for name in ["src/old.txt", "keep.txt", "edit.txt"] {
        std::fs::write(repo.0.join(name), name).unwrap();
    }
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "initial"]);
    repo.git(&["mv", "src/old.txt", "dst/new.txt"]);
    for name in ["keep.txt", "edit.txt"] {
        std::fs::write(repo.0.join(name), "pending").unwrap();
    }
    repo.git(&["add", "keep.txt", "edit.txt"]);
    let changes = || Repository(&repo.0).status().unwrap();
    let selection = changes()
        .into_iter()
        .filter(|c| c.path != "keep.txt")
        .collect::<Vec<_>>();
    assert_eq!(selection.len(), 2);
    let mut forged = selection.clone();
    let rename = forged
        .iter_mut()
        .find(|c| c.status == ChangeKind::Renamed)
        .unwrap();
    assert_eq!(rename.previous.as_deref(), Some("src/old.txt"));
    rename.previous = Some("keep.txt".into());
    assert!(execute(&repo.0, &request(Operation::StageGroup { changes: forged })).is_err());
    let group = Operation::StageGroup { changes: selection };
    let Response::Preview(preview) = repo.read(group.clone()) else {
        panic!()
    };
    std::fs::write(repo.0.join("edit.txt"), "new index").unwrap();
    repo.git(&["add", "edit.txt"]);
    let mut stale = request(group.clone());
    stale.confirmation = Some(preview);
    assert!(execute(&repo.0, &stale).is_err());
    repo.apply(group);
    let current = changes();
    assert!(current.iter().any(|c| c.path == "keep.txt" && c.staged));
    assert!(current.iter().all(|c| !c.staged || c.path == "keep.txt"));
    assert_eq!(
        std::fs::read_to_string(repo.0.join("dst/new.txt")).unwrap(),
        "src/old.txt"
    );
    assert!(!repo.0.join("src/old.txt").exists());
}

#[test]
fn delegated_divergent_merge_pins_both_heads_and_stops_before_commit() {
    let repo = Repo::new("delegate-merge");
    let add = |name: &str| {
        std::fs::write(repo.0.join(name), name).unwrap();
        repo.git(&["add", "--", name]);
        repo.git(&["commit", "-m", name]);
    };
    add("base");
    repo.git(&["checkout", "-b", "topic"]);
    add("incoming");
    repo.git(&["checkout", "main"]);
    add("local");
    let mut r = request(Operation::MergeBranch {
        name: "topic".into(),
    });
    r.provider = "demo.review".into();
    assert!(execute(&repo.0, &r).is_err());
    r.operation = Operation::Merge {
        name: "topic".into(),
    };
    let Response::Preview(plan) = execute(&repo.0, &r).unwrap() else {
        panic!()
    };
    assert!(plan.patch.as_deref().unwrap().contains("incoming"));
    assert!(!repo.0.join("incoming").exists());
    r.confirmation = Some(plan.clone());
    let mut changed = r.clone();
    changed.generation += 1;
    assert!(execute(&repo.0, &changed).is_err());
    changed = r.clone();
    changed.provider = "other.review".into();
    assert!(execute(&repo.0, &changed).is_err());
    repo.git(&["checkout", "topic"]);
    add("later");
    repo.git(&["checkout", "main"]);
    assert!(execute(&repo.0, &r).is_err());
    assert!(!repo.0.join("incoming").exists());
    r.confirmation = None;
    let Response::Preview(plan) = execute(&repo.0, &r).unwrap() else {
        panic!()
    };
    let target = plan.target_revision.clone().unwrap();
    r.confirmation = Some(plan);
    assert!(matches!(
        execute(&repo.0, &r).unwrap(),
        Response::Applied { .. }
    ));
    assert_eq!(
        std::fs::read_to_string(repo.0.join(".git/MERGE_HEAD"))
            .unwrap()
            .trim(),
        target
    );
    assert!(repo.0.join("later").is_file());
    repo.git(&["diff", "--quiet", "ORIG_HEAD", "HEAD"]);
    assert!(execute(&repo.0, &r).is_err());
    r.operation = Operation::AbortMerge;
    r.confirmation = None;
    assert!(execute(&repo.0, &r).is_err());
    repo.apply(Operation::AbortMerge);
}
