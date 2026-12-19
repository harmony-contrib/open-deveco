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
    apply(Workflow::Export {
        paths,
        file: "local.patch".into(),
    });
    let text = std::fs::read_to_string(repo.0.join("local.patch")).unwrap();
    assert!(!text.contains("independent edit"));
    for source in [
        PatchSource::Clipboard(text),
        PatchSource::File("local.patch".into()),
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
    let sibling = repo
        .0
        .canonicalize()
        .unwrap()
        .with_extension("linked")
        .to_str()
        .unwrap()
        .to_owned();
    apply(Workflow::AddWorktree {
        path: sibling.clone(),
        from: "main".into(),
        branch: Some("test".into()),
    });
    apply(Workflow::RemoveWorktree { path: sibling });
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
