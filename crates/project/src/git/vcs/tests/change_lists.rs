use super::Repo;
use crate::git::vcs::{Repository, change_lists::execute};
use open_deveco_core::change_lists::{Action, Item, Request, Request::*, Snapshot};
use std::fs;

fn call(repo: &Repo, req: Request) -> Snapshot {
    execute(&repo.0, &req).unwrap()
}
fn add(repo: &Repo) -> u64 {
    call(
        repo,
        Create {
            name: "Hotfix".into(),
            comment: "patch only".into(),
            activate: true,
            item: None,
        },
    )
    .active
}
fn apply(repo: &Repo, list: u64, action: Action) -> Snapshot {
    let review = call(repo, Preview { list, action }).review.unwrap();
    call(repo, Apply(review))
}
fn commit() -> Action {
    Action::Commit {
        message: "Only this list".into(),
    }
}

#[test]
fn create_activate_assign_rename_and_delete_survive_reopen() {
    let r = Repo::new("lists");
    fs::write(r.0.join("old"), "old\n").unwrap();
    let id = add(&r);
    fs::write(r.0.join("--new"), "new\n").unwrap();
    let snapshot = call(&r, Refresh);
    assert_eq!(snapshot.active, id);
    assert_eq!(snapshot.files["old"].list, 0);
    assert_eq!(snapshot.files["--new"].list, id);
    assert_eq!(snapshot.lists[1].comment, "patch only");
    call(
        &r,
        Edit {
            list: id,
            name: "Save for later".into(),
            comment: "notes".into(),
            activate: false,
        },
    );
    assert_eq!(call(&r, Refresh).lists[1].name, "Save for later");
    call(&r, Activate(0));
    call(
        &r,
        Move {
            activate: false,
            item: Item {
                path: "old".into(),
                block: None,
            },
            list: id,
        },
    );
    assert_eq!(call(&r, Refresh).files["old"].list, id);
    assert!(
        execute(
            &r.0,
            &Move {
                activate: false,
                item: Item {
                    path: "../outside".into(),
                    block: None
                },
                list: id
            }
        )
        .is_err()
    );
    assert!(
        execute(
            &r.0,
            &Create {
                name: "save for later".into(),
                comment: String::new(),
                activate: false,
                item: None
            }
        )
        .is_err()
    );
    call(&r, Delete(id));
    assert!(call(&r, Refresh).files.values().all(|a| a.list == 0));
    assert!(execute(&r.0, &Delete(0)).is_err());
    assert_eq!(fs::read_to_string(r.0.join("old")).unwrap(), "old\n");
}

#[test]
fn list_commit_keeps_another_lists_index_and_requires_a_fresh_review() {
    let r = Repo::new("list-commit");
    let repo = Repository(&r.0);
    fs::write(r.0.join("outside"), "original\n").unwrap();
    r.git(&["add", "outside"]);
    r.git(&["commit", "-m", "initial"]);
    fs::write(r.0.join("outside"), "other\n").unwrap();
    r.git(&["add", "outside"]);
    let id = add(&r);
    let path = r.0.join("--literal [new]");
    fs::write(&path, "new\n").unwrap();
    let plan = call(
        &r,
        Preview {
            list: id,
            action: commit(),
        },
    )
    .review
    .unwrap();
    assert!(!plan.patch.contains("outside"));
    fs::write(&path, "changed\n").unwrap();
    assert!(execute(&r.0, &Apply(plan)).is_err());
    let result = apply(&r, id, commit());
    assert_eq!(result.files.len(), 1);
    assert_eq!(repo.git(&["show", "HEAD:outside"]).unwrap(), "original\n");
    assert_eq!(repo.git(&["show", ":outside"]).unwrap(), "other\n");
    assert_eq!(
        repo.git(&["show", "HEAD:--literal [new]"]).unwrap(),
        "changed\n"
    );
    assert_eq!(
        repo.git(&["diff", "--name-only", "--cached"]).unwrap(),
        "outside\n"
    );
}

#[test]
fn adjacent_hunks_can_be_committed_or_shelved_without_taking_the_other_list() {
    for shelf in [false, true] {
        let r = Repo::new("list-block");
        let repo = Repository(&r.0);
        let f = r.0.join("source");
        fs::write(&f, "one\ntwo\nthree\n").unwrap();
        r.git(&["add", "source"]);
        r.git(&["commit", "-m", "initial"]);
        fs::write(&f, "new\none\ntwo\nlast\n").unwrap();
        let id = add(&r);
        let blocks = call(&r, Blocks("source".into())).blocks;
        assert_eq!(blocks.len(), 2);
        call(
            &r,
            Move {
                activate: true,
                item: Item {
                    path: "source".into(),
                    block: Some(blocks[1].id.clone()),
                },
                list: id,
            },
        );
        assert_eq!(call(&r, Blocks("source".into())).blocks[1].list, id);
        assert_eq!(call(&r, Refresh).active, id);
        let left = apply(&r, id, if shelf { Action::Shelve } else { commit() });
        assert_eq!(left.files["source"].list, 0);
        assert!(left.files["source"].blocks.is_empty());
        if shelf {
            assert_eq!(fs::read_to_string(&f).unwrap(), "new\none\ntwo\nthree\n");
            let open_deveco_core::plugin::vcs::Response::Snapshot(
                open_deveco_core::plugin::vcs::Snapshot::Changes(entries),
            ) = r.read(open_deveco_core::plugin::vcs::Operation::Query(
                open_deveco_core::plugin::vcs::Query::Shelves,
            ))
            else {
                panic!("no shelf")
            };
            assert_eq!(entries[0].title, "Hotfix");
            r.apply(open_deveco_core::plugin::vcs::Operation::Workflow(
                open_deveco_core::plugin::vcs::Workflow::Restore {
                    shelf: true,
                    id: entries[0].id.clone(),
                    action: open_deveco_core::plugin::vcs::Restore::Pop,
                },
            ));
        } else {
            assert_eq!(
                repo.git(&["show", "HEAD:source"]).unwrap(),
                "one\ntwo\nlast\n"
            );
            assert!(repo.git(&["diff", "--cached"]).unwrap().is_empty());
        }
        assert_eq!(fs::read_to_string(f).unwrap(), "new\none\ntwo\nlast\n");
    }
}

#[test]
fn amend_and_format_only_reviewed_list_sources() {
    use open_deveco_core::plugin::vcs::CommitOptions;
    let r = Repo::new("list-options");
    let repo = Repository(&r.0);
    fs::write(r.0.join("outside.ets"), "original\n").unwrap();
    r.git(&["add", "outside.ets"]);
    r.git(&["commit", "-m", "initial"]);
    fs::write(r.0.join("outside.ets"), "other\n").unwrap();
    r.git(&["add", "outside.ets"]);
    let id = add(&r);
    fs::write(r.0.join("new.ets"), "const a=1;\n").unwrap();
    let action = |prepared| Action::CommitWithOptions {
        message: "reviewed".into(),
        options: CommitOptions {
            amend: true,
            sign_off: true,
            no_verify: true,
            author: "R <r@example.org>".into(),
        },
        prepared,
    };
    let mut selected = call(
        &r,
        Check {
            list: id,
            action: action(None),
        },
    )
    .sources
    .unwrap();
    assert_eq!(selected.files.len(), 1);
    assert_eq!(selected.files[0].path, "new.ets");
    selected.files[0].text = "const a = 1;\n".into();
    apply(&r, id, action(Some(selected)));
    assert_eq!(
        repo.git(&["rev-list", "--count", "HEAD"]).unwrap().trim(),
        "1"
    );
    assert_eq!(
        repo.git(&["log", "-1", "--format=%ae"]).unwrap().trim(),
        "r@example.org"
    );
    assert_eq!(
        repo.git(&["show", "HEAD:new.ets"]).unwrap(),
        "const a = 1;\n"
    );
    assert_eq!(
        fs::read_to_string(r.0.join("new.ets")).unwrap(),
        "const a = 1;\n"
    );
    assert_eq!(repo.git(&["show", ":outside.ets"]).unwrap(), "other\n");
    assert_eq!(
        repo.git(&["diff", "--name-only", "--cached"]).unwrap(),
        "outside.ets\n"
    );
}
