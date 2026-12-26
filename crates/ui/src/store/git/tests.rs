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

struct RestoreStoreServices(open_deveco_core::AppServices);
impl Drop for RestoreStoreServices {
    fn drop(&mut self) {
        crate::services::set_app_services(self.0.clone());
    }
}

struct FailingFavoriteProject;
impl open_deveco_core::ProjectService for FailingFavoriteProject {
    fn name(&self) -> &'static str {
        "failing-favorite-project"
    }
    fn detect_project(
        &self,
        root: &std::path::Path,
    ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
        Ok(open_deveco_core::ProjectInfo {
            arkui_x: None,
            name: "failing".into(),
            root: root.to_path_buf(),
            bundle_name: None,
            modules: Vec::new(),
            products: Vec::new(),
            build_modes: Vec::new(),
        })
    }
    fn list_recent_projects(
        &self,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
        Ok(Vec::new())
    }
    fn save_recent_project(
        &self,
        _: &open_deveco_core::ProjectInfo,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn list_project_files(
        &self,
        _: &std::path::Path,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
        Ok(Vec::new())
    }
    fn read_project_file(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<String> {
        Ok(String::new())
    }
    fn write_project_file(&self, _: &std::path::Path, _: &str) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn rename_project_file(
        &self,
        _: &std::path::Path,
        _: &std::path::Path,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn create_project_entry(
        &self,
        _: &std::path::Path,
        _: &std::path::Path,
        _: bool,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn delete_project_entry(
        &self,
        _: &std::path::Path,
        _: &std::path::Path,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn index_resources(
        &self,
        _: &std::path::Path,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
        Ok(Vec::new())
    }
    fn extract_outline(
        &self,
        _: &std::path::Path,
        _: &str,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
        Ok(Vec::new())
    }
    fn load_toolchain_settings(
        &self,
    ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
        Ok(Default::default())
    }
    fn save_toolchain_settings(
        &self,
        _: &open_deveco_core::ToolchainSettings,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_log_level(
        &self,
        _: open_deveco_core::LogRecordLevel,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn detect_toolchain_settings(
        &self,
    ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
        Ok(Default::default())
    }
    fn watch_workspace(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn take_workspace_changed(&self) -> bool {
        false
    }
    fn resolve_resource(
        &self,
        _: &std::path::Path,
        _: &str,
    ) -> open_deveco_core::CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_git_favorite_branches(
        &self,
        _: &std::path::Path,
        _: &[String],
    ) -> open_deveco_core::CoreResult<()> {
        Err(open_deveco_core::CoreError::Internal(
            "sqlite read-only".into(),
        ))
    }
}

#[derive(Default)]
struct InMemoryFavoriteProject {
    saved: std::sync::Arc<std::sync::Mutex<BTreeMap<PathBuf, Vec<String>>>>,
}

impl open_deveco_core::ProjectService for InMemoryFavoriteProject {
    fn name(&self) -> &'static str {
        "in-memory-favorites"
    }
    fn detect_project(
        &self,
        root: &std::path::Path,
    ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
        FailingFavoriteProject.detect_project(root)
    }
    fn list_recent_projects(
        &self,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
        Ok(Vec::new())
    }
    fn save_recent_project(
        &self,
        _: &open_deveco_core::ProjectInfo,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn list_project_files(
        &self,
        _: &std::path::Path,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
        Ok(Vec::new())
    }
    fn read_project_file(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<String> {
        Ok(String::new())
    }
    fn write_project_file(&self, _: &std::path::Path, _: &str) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn rename_project_file(
        &self,
        _: &std::path::Path,
        _: &std::path::Path,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn create_project_entry(
        &self,
        _: &std::path::Path,
        _: &std::path::Path,
        _: bool,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn delete_project_entry(
        &self,
        _: &std::path::Path,
        _: &std::path::Path,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn index_resources(
        &self,
        _: &std::path::Path,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
        Ok(Vec::new())
    }
    fn extract_outline(
        &self,
        _: &std::path::Path,
        _: &str,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
        Ok(Vec::new())
    }
    fn load_toolchain_settings(
        &self,
    ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
        Ok(Default::default())
    }
    fn save_toolchain_settings(
        &self,
        _: &open_deveco_core::ToolchainSettings,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_log_level(
        &self,
        _: open_deveco_core::LogRecordLevel,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn detect_toolchain_settings(
        &self,
    ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
        Ok(Default::default())
    }
    fn watch_workspace(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn take_workspace_changed(&self) -> bool {
        false
    }
    fn resolve_resource(
        &self,
        _: &std::path::Path,
        _: &str,
    ) -> open_deveco_core::CoreResult<Option<String>> {
        Ok(None)
    }
    fn load_git_favorite_branches(
        &self,
        repo_root: &std::path::Path,
    ) -> open_deveco_core::CoreResult<Vec<String>> {
        let key = favorite_repo_key(repo_root);
        Ok(self
            .saved
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .unwrap_or_default())
    }
    fn save_git_favorite_branches(
        &self,
        repo_root: &std::path::Path,
        refs: &[String],
    ) -> open_deveco_core::CoreResult<()> {
        let key = favorite_repo_key(repo_root);
        let mut map = self.saved.lock().unwrap();
        if refs.is_empty() {
            map.remove(&key);
        } else {
            map.insert(key, refs.to_vec());
        }
        Ok(())
    }
}

#[component]
fn FavoriteBranchesPersistenceProbe() -> impl IntoElement {
    use open_deveco_core::plugin::vcs::{GitRef, RefKind, Workflow};

    crate::projects::test_scope();
    reset();

    let repo_a = std::env::temp_dir().join("open-deveco-fav-repo-a");
    let repo_b = std::env::temp_dir().join("open-deveco-fav-repo-b");
    let local_origin_main = GitRef {
        kind: RefKind::Local,
        name: "origin/main".into(),
    };
    let remote_origin_main = GitRef {
        kind: RefKind::Remote,
        name: "origin/main".into(),
    };
    let feature_a = GitRef {
        kind: RefKind::Local,
        name: "feature/a".into(),
    };
    let tag_v1 = GitRef {
        kind: RefKind::Tag,
        name: "v1.0".into(),
    };

    // Tags cannot be starred; same-named local and remote refs toggle independently per repo.
    assert!(!toggle_favorite_branch(&repo_a, &tag_v1));
    assert!(toggle_favorite_branch(&repo_a, &local_origin_main));
    assert!(is_favorite_branch(&repo_a, &local_origin_main));
    assert!(!is_favorite_branch(&repo_a, &remote_origin_main));
    assert!(!is_favorite_branch(&repo_b, &local_origin_main));

    assert!(toggle_favorite_branch(&repo_a, &feature_a));
    assert!(toggle_favorite_branch(&repo_b, &remote_origin_main));
    assert_eq!(
        app_services()
            .project
            .load_git_favorite_branches(&repo_a)
            .unwrap(),
        vec![
            "refs/heads/feature/a".to_owned(),
            "refs/heads/origin/main".to_owned(),
        ]
    );
    assert_eq!(
        app_services()
            .project
            .load_git_favorite_branches(&repo_b)
            .unwrap(),
        vec!["refs/remotes/origin/main".to_owned()]
    );

    // Rename migrates only the matching local ref; deleting local leaves remote untouched.
    apply_branch_operation(
        &repo_a,
        &Operation::Workflow(Workflow::RenameBranch {
            name: "feature/a".into(),
            new_name: "feature/renamed".into(),
        }),
        Some("main"),
    );
    assert!(!is_favorite_branch(&repo_a, &feature_a));
    assert!(is_favorite_branch(
        &repo_a,
        &GitRef {
            kind: RefKind::Local,
            name: "feature/renamed".into(),
        }
    ));

    apply_branch_operation(
        &repo_a,
        &Operation::DeleteBranch {
            name: "origin/main".into(),
        },
        Some("main"),
    );
    assert!(!is_favorite_branch(&repo_a, &local_origin_main));

    // DeleteRemoteBranch and live ref pruning remove stale entries while isolating repo_b.
    apply_branch_operation(
        &repo_b,
        &Operation::Workflow(Workflow::DeleteRemoteBranch {
            remote: "origin".into(),
            branch: "main".into(),
        }),
        Some("main"),
    );
    assert!(!is_favorite_branch(&repo_b, &remote_origin_main));
    prune_favorite_branches(&repo_a, &[]);
    assert!(favorite_branches_for(&repo_a).is_empty());

    reset();
    text("favorite-store-ok")
}

#[component]
fn FavoriteWriteFailureProbe() -> impl IntoElement {
    use open_deveco_core::plugin::vcs::{GitRef, RefKind};

    crate::projects::test_scope();
    reset();
    let repo = std::env::temp_dir().join("open-deveco-fav-failing");
    let feature = GitRef {
        kind: RefKind::Local,
        name: "feature/a".into(),
    };
    assert!(!toggle_favorite_branch(&repo, &feature));
    assert!(!is_favorite_branch(&repo, &feature));
    assert!(
        crate::store::notices::history()
            .iter()
            .any(|notice| notice.message.contains("sqlite read-only"))
    );
    reset();
    text("favorite-fail-ok")
}

#[test]
fn favorite_branches_persist_per_repo_distinguish_local_remote_and_clean_on_delete_or_rename()
-> Result<(), String> {
    let original = crate::services::app_services();
    let _restore = RestoreStoreServices(original.clone());
    let saved = std::sync::Arc::new(std::sync::Mutex::new(BTreeMap::new()));
    crate::services::set_app_services(open_deveco_core::AppServices {
        project: std::sync::Arc::new(InMemoryFavoriteProject {
            saved: saved.clone(),
        }),
        ..original.clone()
    });
    let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        FavoriteBranchesPersistenceProbe,
    >());
    let mut app = Headless::start(config).expect("favorite store probe");
    app.wait_for("favorite-store-ok")?;
    assert!(saved.lock().unwrap().is_empty());
    drop(app);

    crate::services::set_app_services(open_deveco_core::AppServices {
        project: std::sync::Arc::new(FailingFavoriteProject),
        ..original
    });
    let fail_cfg =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FavoriteWriteFailureProbe>());
    let mut fail_app = Headless::start(fail_cfg).expect("favorite fail probe");
    fail_app.wait_for("favorite-fail-ok")
}
