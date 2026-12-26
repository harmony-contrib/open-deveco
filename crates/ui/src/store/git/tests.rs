use super::*;
use nsh_testing::Headless;
use open_deveco_core::plugin::vcs::GitLineChange;
use std::time::Duration;

fn snapshot() -> GitEditorInfo {
    let line = |start, added, original: &str| GitLineChange {
        start,
        added,
        removed: u32::from(!original.is_empty()),
        original: original.into(),
    };
    GitEditorInfo {
        changes: vec![line(1, 1, "old\n"), line(3, 1, ""), line(5, 0, "removed\n")],
        annotations: vec![],
    }
}

#[component]
fn EditedFile() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor_arkts("one\nnew\nthree\ninserted\nfive\nsix");
    crate::projects::local::<Overlay>().update(|o| o.primary = Arc::new(snapshot()));
    assert!(editor_info(true).changes.is_empty());
    let marks = decorations(false);
    assert_eq!(marks.len(), 3);
    for (mark, color) in marks
        .iter()
        .zip(["bg-blue-500", "bg-green-500", "bg-red-500"])
    {
        assert!(
            mark.gutter.is_none(),
            "Git must not share the breakpoint strip"
        );
        let ruler = mark.overview_ruler.as_ref().unwrap();
        assert_eq!(ruler.lane, EditorOverviewRulerLane::Left);
        assert_eq!(ruler.class.as_deref(), Some(color));
    }
    view()
        .size_full()
        .flex_col()
        .child(text(|| format!("Breakpoints {}", pane_points(false).len())))
        .child(crate::editor::editor_pane())
}

#[test]
fn clicking_a_change_navigates_without_toggling_a_breakpoint() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EditedFile>());
    config.viewport = nsh_engine::Size::new(px(940.), px(530.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:git-change-2")?;
    app.press("id:git-change-2")?;
    app.wait_for("id:git-hunk-original")?;
    app.wait_for("Breakpoints 0")?;
    assert!(!app.screen().enabled("id:git-hunk-prev")?);
    assert!(app.screen().enabled("id:git-hunk-copy")?);
    assert!(!app.screen().enabled("id:git-hunk-stage")?);
    app.press_key("ctrl+alt+shift+down")?;
    app.wait_for("2 / 3")?;
    assert!(!app.screen().enabled("id:git-hunk-copy")?);
    app.press("id:git-hunk-next")?;
    app.wait_for("3 / 3")?;
    assert!(!app.screen().enabled("id:git-hunk-next")?);
    app.press("id:git-hunk-prev")?;
    app.wait_for("2 / 3")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:git-hunk-popup", Duration::from_secs(1))?;
    app.press_key("ctrl+alt+shift+up")?;
    app.wait_for("1 / 3")?;
    app.press("id:git-hunk-close")?;
    app.wait_for("Breakpoints 0")
}

#[component]
fn RecentBranchesMruProbe() -> impl IntoElement {
    crate::projects::test_scope();
    reset();
    let root = std::env::temp_dir().join("open-deveco-recent-git-single");
    crate::projects::local::<Roots>().set(Roots {
        repos: vec![root.clone()],
        plain: Vec::new(),
        selected: root.clone(),
        error: None,
        ready: true,
    });

    for (from, to) in [
        ("main", "b1"),
        ("b1", "b2"),
        ("b2", "b3"),
        ("b3", "b4"),
        ("b4", "b5"),
        ("b5", "b6"),
    ] {
        apply_branch_operation(
            &root,
            &Operation::SwitchBranch {
                name: to.to_owned(),
            },
            Some(from),
        );
    }
    publish_status(BTreeMap::from([(root.clone(), ("b6".to_owned(), 0))]));
    assert_eq!(
        recent_branches(),
        vec!["b5", "b4", "b3", "b2", "b1"],
        "MRU should cap at MAX_RECENT_BRANCHES in reverse visit order"
    );

    // Switching back to an earlier branch promotes the previously active branch and deduplicates.
    apply_branch_operation(
        &root,
        &Operation::SwitchBranch {
            name: "b4".to_owned(),
        },
        Some("b6"),
    );
    publish_status(BTreeMap::from([(root.clone(), ("b4".to_owned(), 0))]));
    assert_eq!(recent_branches(), vec!["b6", "b5", "b3", "b2", "b1"]);

    // Detached HEAD or empty branch names must never pollute Recent.
    apply_branch_operation(
        &root,
        &Operation::SwitchBranch {
            name: "HEAD".to_owned(),
        },
        Some("HEAD (deadbeef)"),
    );
    apply_branch_operation(
        &root,
        &Operation::SwitchBranch {
            name: String::new(),
        },
        Some(""),
    );
    assert_eq!(recent_branches(), vec!["b6", "b5", "b3", "b2", "b1"]);

    // Detached commit checkout preserves the previous branch without inserting a hash.
    apply_branch_operation(
        &root,
        &Operation::Workflow(open_deveco_core::plugin::vcs::Workflow::Checkout {
            id: "deadbeef".to_owned(),
        }),
        Some("b4"),
    );
    publish_status(BTreeMap::from([(
        root.clone(),
        ("HEAD (deadbeef)".to_owned(), 0),
    )]));
    assert_eq!(recent_branches(), vec!["b4", "b6", "b5", "b3", "b2"]);
    reset();
    text("recent-mru-ok")
}

#[test]
fn recent_branches_track_mru_order_cap_dedup_and_skip_detached() -> Result<(), String> {
    let config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentBranchesMruProbe>());
    let mut app = Headless::start(config).expect("recent mru probe");
    app.wait_for("recent-mru-ok")
}

#[component]
fn RecentBranchesIsolationProbe() -> impl IntoElement {
    use open_deveco_core::plugin::vcs::{GitRef, RefKind, Workflow};

    crate::projects::test_scope();
    reset();
    let repo_a = std::env::temp_dir().join("open-deveco-recent-repo-a");
    let repo_b = std::env::temp_dir().join("open-deveco-recent-repo-b");
    crate::projects::local::<Roots>().set(Roots {
        repos: vec![repo_a.clone(), repo_b.clone()],
        plain: Vec::new(),
        selected: repo_a.clone(),
        error: None,
        ready: true,
    });

    // Non-checkout branch creation must not record a visit.
    apply_branch_operation(
        &repo_a,
        &Operation::CreateBranch {
            name: "unswitched".to_owned(),
        },
        Some("main"),
    );
    apply_branch_operation(
        &repo_a,
        &Operation::Workflow(Workflow::CreateBranchFrom {
            id: "main".to_owned(),
            name: "unswitched-from".to_owned(),
            checkout: false,
        }),
        Some("main"),
    );
    assert!(recent_branches_for(&repo_a).is_empty());

    // Switch and track/create-and-switch record cleanly per repo root.
    apply_branch_operation(
        &repo_a,
        &Operation::SwitchBranch {
            name: "shared".to_owned(),
        },
        Some("main"),
    );
    apply_branch_operation(
        &repo_a,
        &Operation::Workflow(Workflow::CreateBranchFrom {
            id: "shared".to_owned(),
            name: "only-a".to_owned(),
            checkout: true,
        }),
        Some("shared"),
    );
    apply_branch_operation(
        &repo_b,
        &Operation::Track {
            name: "origin/only-b".to_owned(),
        },
        Some("main"),
    );
    publish_status(BTreeMap::from([
        (repo_a.clone(), ("only-a".to_owned(), 0)),
        (repo_b.clone(), ("only-b".to_owned(), 0)),
    ]));

    assert_eq!(recent_branches_for(&repo_a), vec!["shared", "main"]);
    assert_eq!(recent_branches_for(&repo_b), vec!["main"]);

    // Rename & delete only affect the target repository.
    apply_branch_operation(
        &repo_a,
        &Operation::Workflow(Workflow::RenameBranch {
            name: "shared".to_owned(),
            new_name: "shared-renamed".to_owned(),
        }),
        Some("only-a"),
    );
    assert_eq!(recent_branches_for(&repo_a), vec!["shared-renamed", "main"]);
    assert_eq!(recent_branches_for(&repo_b), vec!["main"]);

    apply_branch_operation(
        &repo_a,
        &Operation::DeleteBranch {
            name: "shared-renamed".to_owned(),
        },
        Some("only-a"),
    );
    assert_eq!(recent_branches_for(&repo_a), vec!["main"]);

    // Live ref pruning removes branches deleted outside the IDE cleanly.
    apply_branch_operation(
        &repo_a,
        &Operation::SwitchBranch {
            name: "temp-gone".to_owned(),
        },
        Some("only-a"),
    );
    apply_branch_operation(
        &repo_a,
        &Operation::SwitchBranch {
            name: "only-a".to_owned(),
        },
        Some("temp-gone"),
    );
    assert_eq!(recent_branches_for(&repo_a), vec!["temp-gone", "main"]);
    prune_recent_branches(
        &repo_a,
        &[
            GitRef {
                kind: RefKind::Local,
                name: "main".to_owned(),
            },
            GitRef {
                kind: RefKind::Local,
                name: "only-a".to_owned(),
            },
            GitRef {
                kind: RefKind::Remote,
                name: "origin/temp-gone".to_owned(),
            },
        ],
    );
    assert_eq!(recent_branches_for(&repo_a), vec!["main"]);
    assert_eq!(recent_branches_for(&repo_b), vec!["main"]);

    // Detached tag checkout must never record a tag ref or alter Recent.
    apply_branch_operation(
        &repo_a,
        &Operation::Workflow(Workflow::Checkout {
            id: "refs/tags/v1.0".to_owned(),
        }),
        Some("only-a"),
    );
    assert_eq!(recent_branches_for(&repo_a), vec!["main"]);

    reset();
    assert!(recent_branches_for(&repo_a).is_empty());
    assert!(recent_branches_for(&repo_b).is_empty());
    text("recent-isolation-ok")
}

#[test]
fn recent_branches_isolate_per_repo_and_prune_deleted_or_renamed() -> Result<(), String> {
    let config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentBranchesIsolationProbe>());
    let mut app = Headless::start(config).expect("recent isolation probe");
    app.wait_for("recent-isolation-ok")
}
