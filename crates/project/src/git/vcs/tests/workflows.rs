use super::*;
use open_deveco_core::{PullStrategy, plugin::vcs::*};

fn commit(repo: &Repo, path: &str, text: &str) {
    std::fs::write(repo.0.join(path), text).unwrap();
    repo.git(&["add", "--", path]);
    repo.git(&["commit", "-m", text]);
}

fn snapshot(repo: &Repo, query: Query) -> Snapshot {
    let Response::Snapshot(s) = repo.read(Operation::Query(query)) else {
        panic!("expected native Git snapshot")
    };
    s
}

#[test]
fn update_divergent_branches_preserves_dirty_worktree() {
    for strategy in [PullStrategy::Merge, PullStrategy::Rebase] {
        let repo = Repo::new("local");
        let peer = Repo::new("peer");
        commit(&peer, "first", "initial");
        repo.git(&["remote", "add", "origin", peer.0.to_str().unwrap()]);
        repo.git(&["pull", "origin", "main"]);
        commit(&peer, "remote", "incoming");
        commit(&repo, "local", "mine");
        std::fs::write(repo.0.join("first"), "work in progress").unwrap();
        repo.apply(Operation::Workflow(Workflow::Update { strategy }));
        for (path, expected) in [
            ("first", "work in progress"),
            ("local", "mine"),
            ("remote", "incoming"),
        ] {
            assert_eq!(
                std::fs::read_to_string(repo.0.join(path)).unwrap(),
                expected
            );
        }
        assert_eq!(snapshot(&repo, Query::Stashes), Snapshot::Changes(vec![]));
    }
}

#[test]
fn abort_skip_and_continue_conflicted_replay() {
    for state in [Progress::CherryPicking, Progress::Rebasing] {
        let repo = Repo::new("conflicts");
        commit(&repo, "note", "common");
        repo.git(&["checkout", "-b", "incoming"]);
        commit(&repo, "note", "theirs");
        repo.git(&["checkout", "main"]);
        commit(&repo, "note", "ours");
        let old = Repository(&repo.0).head().unwrap();
        let op = if state == Progress::Rebasing {
            Workflow::Rebase {
                base: "incoming".into(),
                steps: None,
            }
        } else {
            Workflow::CherryPick {
                id: "incoming".into(),
            }
        };
        let resume = |action| {
            Operation::Workflow(Workflow::Resume {
                progress: state,
                action,
            })
        };
        repo.apply(Operation::Workflow(op.clone()));
        assert_eq!(
            snapshot(&repo, Query::Progress),
            Snapshot::Progress(Some(state))
        );
        assert!(execute(&repo.0, &request(resume(Resume::Continue))).is_err());
        repo.apply(resume(Resume::Abort));
        assert_eq!(Repository(&repo.0).head().unwrap(), old);
        repo.apply(Operation::Workflow(op.clone()));
        std::fs::write(repo.0.join("note"), "resolved").unwrap();
        repo.apply(Operation::Resolve {
            path: "note".into(),
        });
        repo.apply(resume(Resume::Continue));
        assert_eq!(snapshot(&repo, Query::Progress), Snapshot::Progress(None));
        assert_eq!(
            std::fs::read_to_string(repo.0.join("note")).unwrap(),
            "resolved"
        );
        if state == Progress::CherryPicking {
            repo.apply(Operation::Workflow(op));
            repo.apply(resume(Resume::Skip));
            assert_eq!(snapshot(&repo, Query::Progress), Snapshot::Progress(None));
        }
    }
}

#[test]
fn shelf_stash_and_patch_roundtrip_preserve_unselected_paths() {
    let repo = Repo::new("local");
    let file = repo.0.join("one");
    commit(&repo, "one", "initial");
    commit(&repo, "two", "initial");
    std::fs::write(&file, "shelved edit").unwrap();
    std::fs::write(repo.0.join("two"), "independent edit").unwrap();
    let paths = vec!["one".to_owned()];
    let apply = |flow| repo.apply(Operation::Workflow(flow));
    apply(Workflow::Shelve {
        message: "test".into(),
        paths: paths.clone(),
    });
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "initial");
    assert_eq!(
        std::fs::read_to_string(repo.0.join("two")).unwrap(),
        "independent edit"
    );
    assert_eq!(snapshot(&repo, Query::Stashes), Snapshot::Changes(vec![]));
    for shelf in [true, false] {
        if !shelf {
            apply(Workflow::Stash {
                message: "dev".into(),
                keep_index: false,
            });
        }
        let query = if shelf {
            Query::Shelves
        } else {
            Query::Stashes
        };
        let Snapshot::Changes(list) = snapshot(&repo, query.clone()) else {
            panic!()
        };
        let id = list[0].id.clone();
        let Response::Diff { patch } = repo.read(Operation::Query(Query::SavedDiff {
            shelf,
            id: id.clone(),
        })) else {
            panic!()
        };
        assert!(patch.contains("+shelved edit"));
        apply(Workflow::Restore {
            shelf,
            id,
            action: Restore::Pop,
        });
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "shelved edit");
        assert_eq!(snapshot(&repo, query), Snapshot::Changes(vec![]));
    }
    let absolute = open_deveco_core::path::canonicalize_clean(&repo.0)
        .unwrap()
        .join("local.patch")
        .to_str()
        .unwrap()
        .to_owned();
    apply(Workflow::Export {
        paths,
        file: absolute.clone(),
    });
    let text = std::fs::read_to_string(repo.0.join("local.patch")).unwrap();
    assert!(!text.contains("independent edit"));
    for source in [
        PatchSource::Clipboard(text),
        PatchSource::File("local.patch".into()),
        PatchSource::File(absolute),
    ] {
        repo.git(&["restore", "one"]);
        apply(Workflow::Apply(source));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "shelved edit");
    }
    assert!(
        execute(
            &repo.0,
            &request(Operation::Workflow(Workflow::Apply(PatchSource::File(
                "../local.patch".into()
            ))))
        )
        .is_err()
    );
}

#[test]
fn shelf_metadata_does_not_reduce_the_patch_review_limit() {
    let repo = Repo::new("large-shelf");
    commit(&repo, "one", "base");
    let file = repo.0.join("one");
    let edit = "x".repeat(MAX_BYTES - 512);
    std::fs::write(&file, &edit).unwrap();
    repo.apply(Operation::Workflow(Workflow::Shelve {
        message: "m".repeat(1024),
        paths: vec!["one".into()],
    }));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "base");
    let Snapshot::Changes(entries) = snapshot(&repo, Query::Shelves) else {
        panic!()
    };
    let id = entries[0].id.clone();
    let shelf = repo
        .0
        .join(".git/open-deveco-shelf")
        .join(format!("{id}.patch"));
    assert!(shelf.metadata().unwrap().len() > MAX_BYTES as u64);
    repo.apply(Operation::Workflow(Workflow::Restore {
        shelf: true,
        id: id.clone(),
        action: Restore::Pop,
    }));
    assert_eq!(std::fs::read_to_string(file).unwrap(), edit);
    let query = request(Operation::Query(Query::SavedDiff { shelf: true, id }));
    for (title, patch) in [(1025, 1), (1, MAX_BYTES + 1)] {
        std::fs::write(
            &shelf,
            format!("{}\n{}", "m".repeat(title), "x".repeat(patch)),
        )
        .unwrap();
        assert!(execute(&repo.0, &query).is_err());
    }
}

#[test]
fn log_search_and_hash_jump_are_not_limited_to_loaded_page() {
    let repo = Repo::new("history");
    commit(&repo, "one", "Needle");
    let id = Repository(&repo.0).head().unwrap();
    let mut script = String::new();
    for i in 1..=151 {
        script.push_str(&format!("commit refs/heads/main\ncommitter Test <test@example.invalid> {} +0000\ndata 5\nempty\n",1000000000+i));
        if i == 1 {
            script.push_str(&format!("from {id}\n"));
        }
        script.push('\n');
    }
    Repository(&repo.0)
        .with_input(&["fast-import", "--quiet"], &script)
        .unwrap();
    let log = |search: LogSearch| {
        let Response::Graph { rows, .. } = repo.read(Operation::GraphPage {
            skip: 0,
            path: None,
            branch: None,
            filter: LogFilter {
                search,
                ..Default::default()
            },
        }) else {
            panic!()
        };
        rows
    };
    assert_eq!(log(LogSearch::default()).len(), 150);
    for search in [
        LogSearch {
            text: "needle".into(),
            ..Default::default()
        },
        LogSearch {
            text: "^Nee.*".into(),
            regex: true,
            ..Default::default()
        },
        LogSearch {
            text: "Needle".into(),
            changes: true,
            ..Default::default()
        },
        LogSearch {
            text: id[..12].into(),
            ..Default::default()
        },
        LogSearch {
            text: id.clone(),
            jump: true,
            ..Default::default()
        },
    ] {
        let rows = log(search);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].commit.id, id);
    }
}

#[test]
fn format_exact_index_and_reject_stale_or_partially_staged_files() {
    let repo = Repo::new("review");
    commit(&repo, "file.ets", "let n = 0");
    let file = repo.0.join("file.ets");
    std::fs::write(&file, "let n=1").unwrap();
    repo.git(&["add", "file.ets"]);
    let Snapshot::Sources(before) = snapshot(&repo, Query::Sources { only: None }) else {
        panic!()
    };
    let mut after = before.clone();
    after[0].text = "let n = 1\n".into();
    let op = Operation::Workflow(Workflow::Reformat {
        only: None,
        before,
        after,
    });
    let Response::Preview(preview) = repo.read(op.clone()) else {
        panic!()
    };
    std::fs::write(&file, "unsaved edit").unwrap();
    let mut stale = request(op.clone());
    stale.confirmation = Some(preview);
    assert!(execute(&repo.0, &stale).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "unsaved edit");
    repo.git(&["restore", "file.ets"]);
    repo.apply(op);
    assert_eq!(std::fs::read_to_string(file).unwrap(), "let n = 1\n");
    assert_eq!(
        Repository(&repo.0).git(&["show", ":file.ets"]).unwrap(),
        "let n = 1\n"
    );
}

#[test]
fn manage_remotes_tags_reset_and_linked_worktrees() {
    let repo = Repo::new("management");
    let remote = Repo::new("bare");
    remote.git(&["config", "core.bare", "true"]);
    commit(&repo, "file", "base");
    let apply = |flow| repo.apply(Operation::Workflow(flow));
    for (previous, name) in [(None, "upstream"), (Some("upstream".to_owned()), "origin")] {
        apply(Workflow::SetRemote {
            previous,
            name: name.into(),
            url: remote.0.join(".git").to_str().unwrap().into(),
            fetch: false,
        });
    }
    apply(Workflow::Tag {
        name: "v1".into(),
        id: "HEAD".into(),
    });
    apply(Workflow::PushTag {
        name: "v1".into(),
        remote: "origin".into(),
    });
    remote.git(&["show-ref", "--verify", "refs/tags/v1"]);
    apply(Workflow::RemoveRemote {
        name: "origin".into(),
    });
    assert_eq!(snapshot(&repo, Query::Remotes), Snapshot::Remotes(vec![]));
    let path = add_linked_worktree(&repo);
    apply(Workflow::RemoveWorktree { path });
    commit(&repo, "file", "second");
    for mode in [ResetMode::Soft, ResetMode::Mixed] {
        apply(Workflow::Reset {
            id: "v1".into(),
            mode,
        });
        assert_eq!(
            std::fs::read_to_string(repo.0.join("file")).unwrap(),
            "second"
        );
    }
    assert!(
        execute(
            &repo.0,
            &request(Operation::Workflow(Workflow::Reset {
                id: "v1".into(),
                mode: ResetMode::Hard
            }))
        )
        .is_err()
    );
    repo.git(&["restore", "file"]);
    apply(Workflow::Checkout { id: "v1".into() });
    apply(Workflow::DeleteTag { name: "v1".into() });
}

#[test]
fn remote_urls_do_not_leak_credentials_and_replay_rejects_stale_steps() {
    let repo = Repo::new("redacted");
    commit(&repo, "first", "alpha");
    commit(&repo, "second", "beta");
    repo.git(&[
        "remote",
        "add",
        "demo",
        "https://tester:private@example.invalid/repo",
    ]);
    let Snapshot::Remotes(remotes) = snapshot(&repo, Query::Remotes) else {
        panic!()
    };
    assert_eq!(remotes[0].url, None);
    let Snapshot::Replay(commits) = snapshot(
        &repo,
        Query::Replay {
            base: "HEAD~".into(),
        },
    ) else {
        panic!()
    };
    let op = Operation::Workflow(Workflow::Rebase {
        base: "HEAD~".into(),
        steps: Some(vec![ReplayStep {
            id: commits[0].id.clone(),
            action: ReplayAction::Edit,
        }]),
    });
    let Response::Preview(_) = repo.read(op.clone()) else {
        panic!()
    };
    commit(&repo, "third", "gamma");
    assert!(execute(&repo.0, &request(op)).is_err());
}

fn add_linked_worktree(repo: &Repo) -> String {
    let sibling = open_deveco_core::path::canonicalize_clean(&repo.0)
        .unwrap()
        .with_extension("linked");
    repo.apply(Operation::Workflow(Workflow::AddWorktree {
        path: sibling.to_str().unwrap().into(),
        from: "main".into(),
        branch: Some("test".into()),
    }));
    let Snapshot::Worktrees(trees) = snapshot(repo, Query::Worktrees) else {
        panic!()
    };
    let path = trees.into_iter().find(|t| t.removable).unwrap().path;
    assert_eq!(std::path::Path::new(&path), sibling);
    path
}

#[test]
fn linked_worktree_removal_rechecks_private_shelves_at_confirmation() {
    let repo = Repo::new("shelves");
    commit(&repo, "file", "base");
    let path = add_linked_worktree(&repo);
    let linked = Repo((&path).into());
    let Snapshot::Worktrees(trees) = snapshot(&linked, Query::Worktrees) else {
        panic!()
    };
    assert!(trees.iter().all(|t| !t.removable));
    let remove = Operation::Workflow(Workflow::RemoveWorktree { path });
    let Response::Preview(preview) = repo.read(remove.clone()) else {
        panic!()
    };
    let mut stale = request(remove.clone());
    stale.confirmation = Some(preview);
    let file = linked.0.join("file");
    std::fs::write(&file, "only copy").unwrap();
    linked.apply(Operation::Workflow(Workflow::Shelve {
        paths: vec!["file".into()],
        message: "keep".into(),
    }));
    assert!(execute(&repo.0, &request(remove.clone())).is_err());
    assert!(execute(&repo.0, &stale).is_err());
    let Snapshot::Changes(entries) = snapshot(&linked, Query::Shelves) else {
        panic!()
    };
    linked.apply(Operation::Workflow(Workflow::Restore {
        shelf: true,
        id: entries[0].id.clone(),
        action: Restore::Pop,
    }));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "only copy");
    commit(&linked, "file", "only copy");
    repo.apply(remove);
    assert!(!linked.0.exists());
}

#[test]
fn push_tracks_a_non_head_branch_and_rejects_a_stale_force_lease() {
    let repo = Repo::new("push-selected");
    let peer = Repo::new("push-destination");
    commit(&repo, "index.ets", "base");
    repo.git(&["checkout", "-b", "feature"]);
    commit(&repo, "index.ets", "published");
    repo.git(&["checkout", "main"]);
    repo.git(&["remote", "add", "review", peer.0.to_str().unwrap()]);
    let Snapshot::PushTarget { mut target, .. } = snapshot(
        &repo,
        Query::PushTarget {
            source: Some("feature".into()),
        },
    ) else {
        panic!()
    };
    assert!(target.set_upstream);
    assert_eq!(target.remote, "review");
    target.branch = "for-review".into();
    repo.apply(Operation::Workflow(Workflow::Push(target.clone())));
    let local = Repository(&repo.0);
    let remote = Repository(&peer.0);
    assert_eq!(
        local
            .git(&["rev-parse", "feature@{upstream}"])
            .unwrap()
            .trim(),
        remote.resolve("refs/heads/for-review").unwrap()
    );
    assert_eq!(local.branch().unwrap(), "main");
    repo.git(&["checkout", "feature"]);
    repo.git(&["commit", "--amend", "-m", "rewritten"]);
    target.force_with_lease = true;
    target.set_upstream = false;
    let op = Operation::Workflow(Workflow::Push(target.clone()));
    repo.apply(op.clone());
    assert_eq!(
        local.head().unwrap(),
        remote.resolve("refs/heads/for-review").unwrap()
    );
    let Response::Preview(plan) = repo.read(op.clone()) else {
        panic!()
    };
    assert!(
        plan.detail
            .contains("--force-with-lease=refs/heads/for-review:")
    );
    commit(&peer, "outside", "incoming");
    peer.git(&["branch", "-f", "for-review", "main"]);
    let mut stale = request(op);
    stale.confirmation = Some(plan);
    assert!(execute(&repo.0, &stale).is_err());
    assert_eq!(
        remote.head().unwrap(),
        remote.resolve("refs/heads/for-review").unwrap()
    );
    repo.apply(Operation::Workflow(Workflow::FetchAll));
    repo.apply(Operation::Workflow(Workflow::DeleteRemoteBranch {
        remote: target.remote,
        branch: target.branch,
    }));
    assert!(remote.resolve("refs/heads/for-review").is_err());
}

#[test]
fn full_details_console_and_reviewed_branch_history() {
    let repo = Repo::new("git-tools");
    let local = Repository(&repo.0);
    commit(&repo, "source", "base");
    let parent = local.head().unwrap();
    repo.git(&["checkout", "-b", "pending"]);
    commit(&repo, "source", "candidate");
    repo.apply(Operation::Workflow(Workflow::RenameBranch {
        name: "pending".into(),
        new_name: "feature".into(),
    }));
    repo.git(&["checkout", "main"]);
    assert!(
        execute(
            &repo.0,
            &request(Operation::DeleteBranch {
                name: "feature".into()
            })
        )
        .is_err()
    );
    repo.apply(Operation::Workflow(Workflow::ForceDeleteBranch {
        name: "feature".into(),
    }));
    assert!(!local.branches().unwrap().contains(&"feature".to_owned()));
    std::fs::write(repo.0.join("source"), "second").unwrap();
    repo.git(&["add", "source"]);
    let message = "Subject\n\nFirst line\nhttps://example.org/body";
    repo.apply(Operation::Workflow(Workflow::Commit {
        message: message.into(),
        only: None,
        options: CommitOptions {
            author: "Someone <user@example.org>".into(),
            no_verify: true,
            sign_off: true,
            amend: false,
        },
    }));
    repo.git(&["tag", "point"]);
    let id = local.head().unwrap();
    let Snapshot::Details {
        message: body,
        parents,
        references,
    } = snapshot(&repo, Query::Details { id: id.clone() })
    else {
        panic!()
    };
    assert!(body.contains(message));
    assert!(body.contains("Signed-off-by: Open DevEco Test"));
    assert_eq!(parents, [parent]);
    assert!(
        references
            .iter()
            .any(|r| r.kind == RefKind::Tag && r.name == "point")
    );
    assert!(
        references
            .iter()
            .any(|r| r.kind == RefKind::Local && r.name == "main")
    );
    repo.apply(Operation::Workflow(Workflow::Revert { id }));
    assert_eq!(local.git(&["show", "HEAD:source"]).unwrap(), "base");
    // Exercise an alternate spelling even when the temp directory itself
    // has no symlink components.
    let alias = repo.0.join(".git").join("..");
    assert!(
        Repository(&alias)
            .git(&["rev-parse", "--verify", "refs/heads/missing"])
            .is_err()
    );
    repo.git(&[
        "remote",
        "add",
        "hidden",
        "https://user:fake-secret@example.invalid/repo",
    ]);
    snapshot(&repo, Query::Remotes);
    let Snapshot::Console(events) = snapshot(&repo, Query::Console) else {
        panic!()
    };
    assert!(events.iter().any(|e| {
        e.command
            .contains("git commit --signoff --no-verify --author")
            && !e.stdout.is_empty()
    }));
    assert!(
        events
            .iter()
            .any(|e| e.command.contains("refs/heads/missing")
                && e.exit_code.is_some_and(|code| code != 0)
                && !e.stderr.is_empty())
    );
    assert!(!format!("{events:?}").contains("fake-secret"));
}

#[test]
fn submodules_show_recorded_revisions_and_update_after_review() {
    let repo = Repo::new("submodule");
    let module = Repo::new("module");
    commit(&module, "source", "version");
    repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        module.0.to_str().unwrap(),
        "module",
    ]);
    repo.git(&["commit", "-m", "add module"]);
    let Snapshot::Submodules(status) = snapshot(&repo, Query::Submodules) else {
        panic!()
    };
    assert!(status.contains(" module"));
    repo.apply(Operation::Workflow(Workflow::UpdateSubmodules));
    assert_eq!(Repository(&repo.0).progress().unwrap(), None);
}

#[test]
fn large_diffs_and_mass_changes_keep_the_last_entry() {
    let repo = Repo::new("large");
    commit(&repo, "file", "base");
    let text = format!("{}\nlast-line\n", "a".repeat(1024 * 1024));
    std::fs::write(repo.0.join("file"), text).unwrap();
    let Response::Diff { patch } = repo.read(Operation::Diff {
        path: "file".into(),
        staged: false,
    }) else {
        panic!()
    };
    assert!(patch.contains("+last-line"));
    for index in 0..4100 {
        std::fs::write(repo.0.join(format!("path-{index}")), b"").unwrap();
    }
    assert_eq!(Repository(&repo.0).status().unwrap().len(), 4101);
}
