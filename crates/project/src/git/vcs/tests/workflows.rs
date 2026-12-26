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

#[test]
fn annotate_revision_metadata_and_options_track_lines() {
    let repo = Repo::new("annotate");
    commit(&repo, "file", "one\ntwo\n");
    let base = Repository(&repo.0).head().unwrap();
    std::fs::write(repo.0.join("file"), "one \ntwo\n").unwrap();
    repo.git(&["commit", "-am", "space"]);
    let tip = Repository(&repo.0).head().unwrap();
    let current = editor_info(&repo.0, "file", "one \ntwo\n", true).unwrap();
    assert_eq!(current.annotations.len(), 2);
    assert!(current.annotations[0].timestamp > 0);
    assert!(current.annotations[0].commit_timestamp > 0);
    assert_eq!(current.annotations[0].filename, "file");
    assert_eq!(current.annotations[0].commit, tip);
    assert_eq!(
        current.annotations[0].previous.as_deref(),
        Some(base.as_str())
    );
    assert_eq!(
        current.annotations[0].previous_path.as_deref(),
        Some("file")
    );
    let options = AnnotateOptions {
        ignore_whitespace: true,
        movement: AnnotateMovement::None,
    };
    let ignored = editor_info_with(&repo.0, "file", "one \ntwo\n", Some(&options)).unwrap();
    assert_eq!(ignored.annotations[0].commit, base);
    let old = annotate_revision(&repo.0, "file", &base, &AnnotateOptions::default()).unwrap();
    assert_eq!(old.content, "one\ntwo\n");
    assert_eq!(old.lines.len(), 2);
    assert_eq!(old.lines[0].commit, base);
    assert!(annotate_revision(&repo.0, "file", "not-a-hash", &AnnotateOptions::default()).is_err());
}

#[test]
fn saved_selection_views_restore_branch_clear_and_worktree_actions() {
    let repo = Repo::new("saved-selection");
    commit(&repo, "a", "base a");
    commit(&repo, "b", "base b");
    std::fs::write(repo.0.join("a"), "edit a").unwrap();
    std::fs::write(repo.0.join("b"), "edit b").unwrap();
    repo.apply(Operation::Workflow(Workflow::Shelve {
        message: "shelf".into(),
        paths: vec!["a".into(), "b".into()],
    }));
    let Snapshot::Changes(entries) = snapshot(&repo, Query::Shelves) else {
        panic!()
    };
    let shelf_id = entries[0].id.clone();
    let Response::CommitFiles { files } = repo.read(Operation::Query(Query::SavedFiles {
        shelf: true,
        id: shelf_id.clone(),
    })) else {
        panic!()
    };
    assert_eq!(
        files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    let Response::Diff { patch } = repo.read(Operation::Query(Query::SavedFileDiff {
        shelf: true,
        id: shelf_id.clone(),
        path: "a".into(),
    })) else {
        panic!()
    };
    assert!(patch.contains("+edit a") && !patch.contains("edit b"));
    repo.apply(Operation::Workflow(Workflow::RestoreSelected {
        shelf: true,
        id: shelf_id.clone(),
        paths: vec!["a".into()],
        action: Restore::Pop,
    }));
    assert_eq!(std::fs::read_to_string(repo.0.join("a")).unwrap(), "edit a");
    assert_eq!(std::fs::read_to_string(repo.0.join("b")).unwrap(), "base b");
    let Response::CommitFiles { files } = repo.read(Operation::Query(Query::SavedFiles {
        shelf: true,
        id: shelf_id.clone(),
    })) else {
        panic!()
    };
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "b");
    repo.apply(Operation::Workflow(Workflow::RestoreSelected {
        shelf: true,
        id: shelf_id,
        paths: vec!["b".into()],
        action: Restore::Drop,
    }));
    assert_eq!(snapshot(&repo, Query::Shelves), Snapshot::Changes(vec![]));
    assert_eq!(std::fs::read_to_string(repo.0.join("b")).unwrap(), "base b");
    repo.git(&["checkout", "--", "a"]);

    std::fs::write(repo.0.join("b"), "edit b2").unwrap();
    std::fs::write(repo.0.join("c"), "new c").unwrap();
    repo.apply(Operation::Workflow(Workflow::StashFiles {
        paths: vec!["b".into(), "c".into()],
        message: "selected".into(),
        keep_index: false,
    }));
    assert_eq!(std::fs::read_to_string(repo.0.join("b")).unwrap(), "base b");
    assert!(!repo.0.join("c").exists());
    let Snapshot::Changes(stashes) = snapshot(&repo, Query::Stashes) else {
        panic!()
    };
    let stash_id = stashes[0].id.clone();
    let Response::CommitFiles { files } = repo.read(Operation::Query(Query::SavedFiles {
        shelf: false,
        id: stash_id.clone(),
    })) else {
        panic!()
    };
    assert_eq!(
        files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["b", "c"]
    );
    let Response::Diff { patch } = repo.read(Operation::Query(Query::SavedFileDiff {
        shelf: false,
        id: stash_id.clone(),
        path: "c".into(),
    })) else {
        panic!()
    };
    assert!(patch.contains("+new c"));
    repo.apply(Operation::Workflow(Workflow::RestoreSelected {
        shelf: false,
        id: stash_id,
        paths: vec!["b".into()],
        action: Restore::Apply,
    }));
    assert_eq!(
        std::fs::read_to_string(repo.0.join("b")).unwrap(),
        "edit b2"
    );
    assert!(!repo.0.join("c").exists());
    repo.apply(Operation::Workflow(Workflow::ClearStashes));
    assert_eq!(snapshot(&repo, Query::Stashes), Snapshot::Changes(vec![]));

    repo.git(&["checkout", "--", "b"]);
    std::fs::write(repo.0.join("a"), "branch edit").unwrap();
    repo.apply(Operation::Workflow(Workflow::Stash {
        message: "branch".into(),
        keep_index: false,
    }));
    let Snapshot::Changes(stashes) = snapshot(&repo, Query::Stashes) else {
        panic!()
    };
    repo.apply(Operation::Workflow(Workflow::UnstashBranch {
        shelf: false,
        id: stashes[0].id.clone(),
        branch: "stash-branch".into(),
    }));
    assert_eq!(
        Repository(&repo.0)
            .git(&["branch", "--show-current"])
            .unwrap()
            .trim(),
        "stash-branch"
    );
    assert_eq!(
        std::fs::read_to_string(repo.0.join("a")).unwrap(),
        "branch edit"
    );
    assert_eq!(snapshot(&repo, Query::Stashes), Snapshot::Changes(vec![]));
    repo.git(&["reset", "--hard", "HEAD"]);
    repo.git(&["checkout", "main"]);

    std::fs::write(repo.0.join("b"), "shelf branch").unwrap();
    repo.apply(Operation::Workflow(Workflow::Shelve {
        message: "branch".into(),
        paths: vec!["b".into()],
    }));
    let Snapshot::Changes(entries) = snapshot(&repo, Query::Shelves) else {
        panic!()
    };
    repo.apply(Operation::Workflow(Workflow::UnstashBranch {
        shelf: true,
        id: entries[0].id.clone(),
        branch: "shelf-branch".into(),
    }));
    assert_eq!(
        Repository(&repo.0)
            .git(&["branch", "--show-current"])
            .unwrap()
            .trim(),
        "shelf-branch"
    );
    assert_eq!(
        std::fs::read_to_string(repo.0.join("b")).unwrap(),
        "shelf branch"
    );
    assert_eq!(snapshot(&repo, Query::Shelves), Snapshot::Changes(vec![]));
    repo.git(&["reset", "--hard", "HEAD"]);
    repo.git(&["checkout", "main"]);

    std::fs::write(repo.0.join("a"), "discard a").unwrap();
    std::fs::write(repo.0.join("b"), "keep b").unwrap();
    repo.apply(Operation::Workflow(Workflow::Discard {
        paths: vec!["a".into()],
    }));
    assert_eq!(std::fs::read_to_string(repo.0.join("a")).unwrap(), "base a");
    assert_eq!(std::fs::read_to_string(repo.0.join("b")).unwrap(), "keep b");
    std::fs::write(repo.0.join("log.txt"), "ignored").unwrap();
    repo.apply(Operation::Workflow(Workflow::Ignore {
        paths: vec!["log.txt".into()],
    }));
    let ignore = std::fs::read_to_string(repo.0.join(".gitignore")).unwrap();
    assert!(ignore.lines().any(|line| line == "/log.txt"));
    assert!(
        !Repository(&repo.0)
            .status()
            .unwrap()
            .iter()
            .any(|change| change.path == "log.txt")
    );
    std::fs::write(repo.0.join("temp.txt"), "temporary").unwrap();
    repo.apply(Operation::Workflow(Workflow::DeleteUntracked {
        paths: vec!["temp.txt".into()],
    }));
    assert!(!repo.0.join("temp.txt").exists());
}

#[test]
fn non_conflicting_resolution_only_stages_fully_mergeable_files() {
    let repo = Repo::new("auto-merge");
    std::fs::write(repo.0.join("simple.js"), "const a = f(1,2);\n").unwrap();
    std::fs::write(repo.0.join("hard.js"), "base\n").unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["branch", "incoming"]);
    std::fs::write(repo.0.join("simple.js"), "const a = f(3,2);\n").unwrap();
    std::fs::write(repo.0.join("hard.js"), "ours\n").unwrap();
    repo.git(&["commit", "-am", "ours"]);
    repo.git(&["checkout", "incoming"]);
    std::fs::write(repo.0.join("simple.js"), "const a = f(1,4);\n").unwrap();
    std::fs::write(repo.0.join("hard.js"), "theirs\n").unwrap();
    repo.git(&["commit", "-am", "theirs"]);
    repo.git(&["checkout", "main"]);
    repo.apply(Operation::Merge {
        name: "incoming".into(),
    });
    repo.apply(Operation::Workflow(Workflow::ResolveNonConflicting));
    assert_eq!(
        std::fs::read_to_string(repo.0.join("simple.js")).unwrap(),
        "const a = f(3,4);\n"
    );
    let changes = Repository(&repo.0).status().unwrap();
    assert!(
        changes
            .iter()
            .any(|change| change.path == "hard.js" && change.status == ChangeKind::Conflicted)
    );
    assert!(
        changes
            .iter()
            .any(|change| change.path == "simple.js" && change.staged)
    );
    assert!(
        !changes
            .iter()
            .any(|change| change.path == "simple.js" && change.status == ChangeKind::Conflicted)
    );
    assert_eq!(
        snapshot(&repo, Query::Progress),
        Snapshot::Progress(Some(Progress::Merging))
    );
}

#[test]
fn branch_tree_actions_create_rebase_compare_and_browse() {
    let repo = Repo::new("branch-actions");
    commit(&repo, "file", "base");
    let base = Repository(&repo.0).head().unwrap();
    repo.apply(Operation::Workflow(Workflow::CreateBranchFrom {
        id: base.clone(),
        name: "feature".into(),
        checkout: false,
    }));
    assert!(
        execute(
            &repo.0,
            &request(Operation::Workflow(Workflow::CreateBranchFrom {
                id: base.clone(),
                name: "feature".into(),
                checkout: false,
            }))
        )
        .is_err()
    );
    assert_eq!(Repository(&repo.0).branch().unwrap(), "main");
    repo.git(&["checkout", "feature"]);
    commit(&repo, "feature", "feature change");
    repo.git(&["checkout", "main"]);
    commit(&repo, "main", "main change");
    repo.apply(Operation::Workflow(Workflow::CheckoutRebase {
        branch: "feature".into(),
        onto: "main".into(),
    }));
    assert_eq!(Repository(&repo.0).branch().unwrap(), "feature");
    let log = Repository(&repo.0).git(&["log", "--format=%s"]).unwrap();
    assert!(log.contains("main change") && log.contains("feature change"));
    assert!(
        execute(
            &repo.0,
            &request(Operation::Workflow(Workflow::CheckoutRebase {
                branch: "main".into(),
                onto: "main".into(),
            }))
        )
        .is_err()
    );
    let from = GitRef {
        kind: RefKind::Local,
        name: "feature".into(),
    };
    let to = GitRef {
        kind: RefKind::Local,
        name: "main".into(),
    };
    let Snapshot::CompareBranches { commits, files, .. } = snapshot(
        &repo,
        Query::CompareBranches {
            from: from.clone(),
            to: to.clone(),
        },
    ) else {
        panic!()
    };
    assert!(commits.iter().any(|c| c.message == "feature change"));
    assert!(files.iter().any(|f| f.path == "feature"));
    let Response::Diff { patch } = repo.read(Operation::CompareBranches {
        from: from.clone(),
        to: to.clone(),
        path: None,
    }) else {
        panic!()
    };
    assert!(patch.contains("+feature change"));
    let Response::Diff { patch } = repo.read(Operation::CompareBranches {
        from,
        to,
        path: Some("feature".into()),
    }) else {
        panic!()
    };
    assert!(patch.contains("+feature change"));
    std::fs::write(repo.0.join("feature"), "local edit").unwrap();
    let Response::Diff { patch } = repo.read(Operation::CompareWorkingTree {
        reference: "refs/heads/feature".into(),
    }) else {
        panic!()
    };
    assert!(patch.contains("+local edit"));
    repo.git(&["checkout", "--", "feature"]);
    let head = Repository(&repo.0).head().unwrap();
    repo.apply(Operation::Workflow(Workflow::CreateBranchFrom {
        id: head,
        name: "topic".into(),
        checkout: true,
    }));
    assert_eq!(Repository(&repo.0).branch().unwrap(), "topic");
    let Snapshot::BrowseRevision { files, .. } =
        snapshot(&repo, Query::BrowseRevision { id: "HEAD".into() })
    else {
        panic!()
    };
    assert!(files.contains(&"file".to_owned()));
}

#[test]
fn remote_branch_update_compare_and_push_up_to_commit() {
    let repo = Repo::new("remote-branch");
    let remote = Repo::new("remote-bare");
    remote.git(&["config", "core.bare", "true"]);
    commit(&repo, "file", "base");
    repo.git(&[
        "remote",
        "add",
        "origin",
        remote.0.to_str().expect("temporary remote path is UTF-8"),
    ]);
    let base = Repository(&repo.0).head().unwrap();
    repo.apply(Operation::Workflow(Workflow::PushUpTo {
        id: base.clone(),
        remote: "origin".into(),
        branch: "main".into(),
    }));
    let remote_repo = Repository(&remote.0);
    assert_eq!(remote_repo.resolve("refs/heads/main").unwrap(), base);
    repo.apply(Operation::Workflow(Workflow::FetchRemote {
        remote: "origin".into(),
    }));
    assert!(
        Repository(&repo.0)
            .references()
            .unwrap()
            .iter()
            .any(|r| r.kind == RefKind::Remote && r.name == "origin/main")
    );
    repo.git(&["branch", "--track", "tracked", "origin/main"]);
    let peer = Repo::new("remote-peer");
    peer.git(&[
        "remote",
        "add",
        "origin",
        remote.0.to_str().expect("temporary remote path is UTF-8"),
    ]);
    peer.git(&["fetch", "origin"]);
    peer.git(&["checkout", "-b", "main", "origin/main"]);
    commit(&peer, "remote", "remote change");
    let remote_tip = Repository(&peer.0).head().unwrap();
    peer.git(&["push", "origin", "main"]);
    repo.apply(Operation::Workflow(Workflow::FetchRemote {
        remote: "origin".into(),
    }));
    repo.apply(Operation::Workflow(Workflow::UpdateBranch {
        branch: "tracked".into(),
    }));
    assert_eq!(
        Repository(&repo.0).resolve("refs/heads/tracked").unwrap(),
        remote_tip
    );
    let Snapshot::PushTarget { target, .. } = snapshot(
        &repo,
        Query::PushUpTo {
            id: remote_tip.clone(),
        },
    ) else {
        panic!()
    };
    assert_eq!(target.source, remote_tip);
    assert_eq!(target.remote, "origin");
    assert_eq!(target.branch, "main");
    assert!(
        execute(
            &repo.0,
            &request(Operation::Workflow(Workflow::UpdateBranch {
                branch: "main".into(),
            }))
        )
        .is_err()
    );
}

#[test]
fn commit_history_reword_undo_fixup_drop_and_export() {
    let repo = Repo::new("commit-history");
    commit(&repo, "file", "one");
    let first = Repository(&repo.0).head().unwrap();
    commit(&repo, "file", "two");
    commit(&repo, "other", "three");
    let third = Repository(&repo.0).head().unwrap();
    repo.apply(Operation::Workflow(Workflow::RewordCommit {
        id: third.clone(),
        message: "three edited".into(),
    }));
    let edited = Repository(&repo.0).head().unwrap();
    assert_ne!(edited, third);
    assert_eq!(
        Repository(&repo.0)
            .git(&["show", "-s", "--format=%s", "HEAD"])
            .unwrap()
            .trim(),
        "three edited"
    );
    let second = Repository(&repo.0).resolve("HEAD~1").unwrap();
    repo.apply(Operation::Workflow(Workflow::RewordCommit {
        id: second,
        message: "two edited".into(),
    }));
    let log = Repository(&repo.0).git(&["log", "--format=%s"]).unwrap();
    assert!(log.contains("three edited") && log.contains("two edited") && log.contains("one"));
    assert_eq!(std::fs::read_to_string(repo.0.join("file")).unwrap(), "two");
    let head = Repository(&repo.0).head().unwrap();
    repo.apply(Operation::Workflow(Workflow::ExportCommit {
        id: head,
        file: "head.patch".into(),
    }));
    let patch = std::fs::read_to_string(repo.0.join("head.patch")).unwrap();
    assert!(patch.contains("three edited") && patch.contains("other"));
    std::fs::write(repo.0.join("file"), "fixed").unwrap();
    repo.git(&["add", "file"]);
    let previous = Repository(&repo.0).resolve("HEAD~1").unwrap();
    repo.apply(Operation::Workflow(Workflow::FixupCommit {
        id: previous,
        squash: false,
    }));
    let subjects = Repository(&repo.0).git(&["log", "--format=%s"]).unwrap();
    assert!(!subjects.contains("fixup!"));
    assert_eq!(
        Repository(&repo.0)
            .git(&["show", "-s", "--format=%s", "HEAD~1"])
            .unwrap()
            .trim(),
        "two edited"
    );
    assert_eq!(
        Repository(&repo.0).git(&["show", "HEAD~1:file"]).unwrap(),
        "fixed"
    );
    let head = Repository(&repo.0).head().unwrap();
    let parent = Repository(&repo.0).resolve("HEAD~1").unwrap();
    repo.apply(Operation::Workflow(Workflow::UndoCommit {
        id: head.clone(),
    }));
    assert_eq!(Repository(&repo.0).head().unwrap(), parent);
    let Response::Status { changes, .. } = repo.read(Operation::Status) else {
        panic!()
    };
    assert!(changes.iter().any(|c| c.staged && c.path == "other"));
    repo.git(&["reset", "--hard", &parent]);
    commit(&repo, "extra", "extra");
    let drop_target = Repository(&repo.0).resolve("HEAD~1").unwrap();
    repo.apply(Operation::Workflow(Workflow::DropCommit {
        id: drop_target,
    }));
    let log = Repository(&repo.0).git(&["log", "--format=%s"]).unwrap();
    assert!(!log.contains("two edited") && log.contains("extra") && log.contains("one"));
    let head = Repository(&repo.0).head().unwrap();
    repo.apply(Operation::Workflow(Workflow::DropCommit { id: head }));
    assert_eq!(Repository(&repo.0).head().unwrap(), first);
    for flow in [
        Workflow::UndoCommit { id: first.clone() },
        Workflow::RewordCommit {
            id: first.clone(),
            message: "  ".into(),
        },
        Workflow::FixupCommit {
            id: first.clone(),
            squash: false,
        },
        Workflow::DropCommit { id: first.clone() },
        Workflow::ExportCommit {
            id: first.clone(),
            file: "head.patch".into(),
        },
    ] {
        assert!(
            execute(&repo.0, &request(Operation::Workflow(flow))).is_err(),
            "expected validation error"
        );
    }
}

#[test]
fn tag_and_same_named_branch_disambiguate_and_checkout_detached() {
    let repo = Repo::new("same-name-tag");
    commit(&repo, "file", "tag-commit");
    let first = Repository(&repo.0).head().unwrap();
    repo.apply(Operation::Workflow(Workflow::Tag {
        name: "v1.0".into(),
        id: first.clone(),
    }));
    commit(&repo, "file", "branch-commit");
    let second = Repository(&repo.0).head().unwrap();
    repo.apply(Operation::Workflow(Workflow::CreateBranchFrom {
        id: second.clone(),
        name: "v1.0".into(),
        checkout: false,
    }));

    let Response::References { items } = repo.read(Operation::References) else {
        panic!("expected references");
    };
    assert!(items.contains(&GitRef {
        kind: RefKind::Local,
        name: "v1.0".into(),
    }));
    assert!(items.contains(&GitRef {
        kind: RefKind::Tag,
        name: "v1.0".into(),
    }));

    // Checking out refs/tags/v1.0 lands on the tag commit in detached HEAD without checking out branch v1.0.
    repo.apply(Operation::Workflow(Workflow::Checkout {
        id: "refs/tags/v1.0".into(),
    }));
    assert_eq!(Repository(&repo.0).head().unwrap(), first);
    assert!(Repository(&repo.0).branch().unwrap().starts_with("HEAD ("));

    // Switching by local branch name v1.0 lands on the branch commit.
    repo.apply(Operation::SwitchBranch {
        name: "v1.0".into(),
    });
    assert_eq!(Repository(&repo.0).head().unwrap(), second);
    assert_eq!(Repository(&repo.0).branch().unwrap(), "v1.0");
}

#[test]
fn checkout_revision_rejects_invalid_and_dirty_and_detaches_on_commit_sha_and_tag() {
    let repo = Repo::new("checkout-rev");
    commit(&repo, "file", "first-commit");
    let first = Repository(&repo.0).head().unwrap();
    let short_first = &first[..7];
    repo.git(&["tag", "-a", "v1.0", "-m", "release v1.0"]);
    commit(&repo, "file", "second-commit");
    let second = Repository(&repo.0).head().unwrap();

    // Invalid / unresolvable revision fails cleanly on review without altering HEAD or working tree.
    assert!(
        execute(
            &repo.0,
            &request(Operation::Workflow(Workflow::Checkout {
                id: "missing-rev".into(),
            }))
        )
        .is_err()
    );
    assert_eq!(Repository(&repo.0).head().unwrap(), second);
    assert_eq!(
        std::fs::read_to_string(repo.0.join("file")).unwrap(),
        "second-commit"
    );

    // Dirty worktree blocks checkout before overwriting tracked changes.
    std::fs::write(repo.0.join("file"), "dirty-edit").unwrap();
    assert!(
        execute(
            &repo.0,
            &request(Operation::Workflow(Workflow::Checkout {
                id: short_first.into(),
            }))
        )
        .is_err()
    );
    assert_eq!(Repository(&repo.0).head().unwrap(), second);
    repo.git(&["restore", "file"]);

    // Short commit SHA detaches HEAD cleanly.
    repo.apply(Operation::Workflow(Workflow::Checkout {
        id: short_first.into(),
    }));
    assert_eq!(Repository(&repo.0).head().unwrap(), first);
    assert!(Repository(&repo.0).branch().unwrap().starts_with("HEAD ("));
    assert_eq!(
        std::fs::read_to_string(repo.0.join("file")).unwrap(),
        "first-commit"
    );

    // Return to branch then checkout annotated tag name directly into detached HEAD.
    repo.apply(Operation::SwitchBranch {
        name: "main".into(),
    });
    assert_eq!(Repository(&repo.0).branch().unwrap(), "main");
    repo.apply(Operation::Workflow(Workflow::Checkout {
        id: "v1.0".into(),
    }));
    assert_eq!(Repository(&repo.0).head().unwrap(), first);
    assert!(Repository(&repo.0).branch().unwrap().starts_with("HEAD ("));
}
