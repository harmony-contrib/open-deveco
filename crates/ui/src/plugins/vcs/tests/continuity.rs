use super::*;
use crate::i18n::{LanguageOption, init_i18n};
use crate::services::set_app_services;
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, CoreError, CoreResult, LogRecordLevel, OutlineSymbol, ProjectInfo, ProjectService,
    ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
    plugin::vcs::{
        self, AnnotateOptions, AnnotatedRevision, BlameLine, Preview, Query, SavedChange, Snapshot,
        Workflow,
    },
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

#[derive(Default)]
struct Scenario {
    changes: Vec<VcsChange>,
    saved: Vec<VcsChange>,
    recorded: Vec<Operation>,
    revisions: Vec<String>,
}

static SCENARIO: LazyLock<Mutex<Scenario>> = LazyLock::new(|| Mutex::new(Scenario::default()));

fn reset_scenario(changes: Vec<VcsChange>, saved: Vec<VcsChange>) {
    *SCENARIO.lock().unwrap() = Scenario {
        changes,
        saved,
        ..Default::default()
    };
}

fn recorded() -> Vec<Operation> {
    SCENARIO.lock().unwrap().recorded.clone()
}

fn preview(request: &Request, detail: String) -> Response {
    Response::Preview(Preview {
        provider: request.provider.clone(),
        generation: request.generation,
        operation: request.operation.clone(),
        detail,
        patch: None,
        revision: "review-revision".into(),
        target_revision: None,
    })
}

struct ContinuityProject;

impl ProjectService for ContinuityProject {
    fn name(&self) -> &'static str {
        "continuity-test"
    }
    fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
        Ok(ProjectInfo {
            arkui_x: None,
            name: "open-deveco".into(),
            root: root.to_path_buf(),
            bundle_name: Some("com.opendeveco.sample".into()),
            modules: Vec::new(),
            products: Vec::new(),
            build_modes: Vec::new(),
        })
    }
    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
        Ok(Vec::new())
    }
    fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
        Ok(())
    }
    fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
        Ok(Vec::new())
    }
    fn read_project_file(&self, _: &Path) -> CoreResult<String> {
        Ok(String::new())
    }
    fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
        Ok(())
    }
    fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
        Ok(())
    }
    fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
        Ok(Vec::new())
    }
    fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
        Ok(Vec::new())
    }
    fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(ToolchainSettings::default())
    }
    fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
        Ok(())
    }
    fn load_ui_locale(&self) -> CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
        Ok(())
    }
    fn load_log_level(&self) -> CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
        Ok(())
    }
    fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(ToolchainSettings::default())
    }
    fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn take_workspace_changed(&self) -> bool {
        false
    }
    fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
        Ok(None)
    }
    fn git_roots(&self, folders: &[PathBuf]) -> CoreResult<Vec<PathBuf>> {
        Ok(folders.to_vec())
    }
    fn git_change_lists(
        &self,
        _: &Path,
        _: &open_deveco_core::change_lists::Request,
    ) -> CoreResult<open_deveco_core::change_lists::Snapshot> {
        Ok(Default::default())
    }

    fn git_vcs(&self, _: &Path, request: &Request) -> CoreResult<Response> {
        let mut state = SCENARIO.lock().unwrap();
        match &request.operation {
            Operation::Status => Ok(Response::Status {
                branch: "main".into(),
                changes: state.changes.clone(),
            }),
            Operation::References => Ok(Response::References { items: vec![] }),
            Operation::History { .. } => Ok(Response::History { commits: vec![] }),
            Operation::Blame { .. } => Ok(Response::Blame { lines: vec![] }),
            Operation::Query(Query::Progress) => Ok(Response::Snapshot(Snapshot::Progress(Some(
                vcs::Progress::Merging,
            )))),
            Operation::Query(Query::Stashes | Query::Shelves) => {
                Ok(Response::Snapshot(Snapshot::Changes(Vec::new())))
            }
            Operation::Query(Query::Details { .. }) => Ok(Response::Snapshot(Snapshot::Details {
                message: "first change\nfull commit message body".into(),
                parents: vec![],
                references: vec![],
            })),
            Operation::Query(Query::SavedFiles { .. }) => Ok(Response::CommitFiles {
                files: state.saved.clone(),
            }),
            Operation::Query(Query::SavedFileDiff { path, .. }) => Ok(Response::Diff {
                patch: format!("diff --git a/{path} b/{path}\n@@ -1 +1 @@\n-old\n+changed\n"),
            }),
            Operation::MergeEditor { .. } => {
                Ok(Response::MergeEditor(Arc::new(vcs::MergeDocument {
                    current: "main".into(),
                    incoming: "topic".into(),
                    ours: Some("ours\n".into()),
                    theirs: Some("theirs\n".into()),
                    base: Some("base\n".into()),
                    working: Some("conflict\n".into()),
                    regions: vec![],
                    binary: None,
                })))
            }
            Operation::SaveResolution { path, .. } => {
                state.recorded.push(request.operation.clone());
                if request.confirmation.is_some() {
                    state.changes.retain(|change| change.path != *path);
                    Ok(Response::Applied {
                        summary: String::new(),
                    })
                } else {
                    Ok(preview(request, format!("Resolve {path}")))
                }
            }
            Operation::CommitDiff { .. } | Operation::Inspect { .. } | Operation::Diff { .. } => {
                Ok(Response::Diff {
                    patch: "diff --git a/active.ets b/active.ets\n@@ -1 +1 @@\n-one\n+changed\n"
                        .into(),
                })
            }
            Operation::Workflow(flow) => {
                state.recorded.push(request.operation.clone());
                let detail = match flow {
                    Workflow::Resume { .. } => "Review Continue merge operation",
                    Workflow::ResolveNonConflicting => "Review Apply non-conflicting changes",
                    Workflow::RestoreSelected { .. } => "Review Restore selected files",
                    Workflow::UnstashBranch { .. } => "Review Unstash into branch",
                    Workflow::ClearStashes => "Review Clear stashes",
                    Workflow::Ignore { .. } => "Review Ignore files",
                    Workflow::DeleteUntracked { .. } => "Review delete untracked files",
                    Workflow::Discard { .. } => "Review Rollback files",
                    Workflow::StashFiles { .. } => "Review Stash selected files",
                    _ => "Review Git workflow",
                };
                if request.confirmation.is_some() {
                    if matches!(
                        flow,
                        Workflow::ResolveNonConflicting | Workflow::Resume { .. }
                    ) {
                        state.changes.clear();
                    }
                    Ok(Response::Applied {
                        summary: String::new(),
                    })
                } else {
                    Ok(preview(request, detail.to_owned()))
                }
            }
            _ => Err(CoreError::NotImplemented("unexpected continuity request")),
        }
    }

    fn git_annotate_revision(
        &self,
        _: &Path,
        path: &str,
        revision: &str,
        _: &AnnotateOptions,
    ) -> CoreResult<AnnotatedRevision> {
        SCENARIO.lock().unwrap().revisions.push(revision.to_owned());
        let line =
            |line_number: u32, commit: String, author: &str, summary: &str, text: &str| BlameLine {
                line: line_number,
                commit,
                author: author.into(),
                summary: summary.into(),
                text: text.into(),
                timestamp: 1_700_000_000,
                commit_timestamp: 1_700_000_000,
                previous: None,
                previous_path: Some(path.to_owned()),
                filename: path.to_owned(),
            };
        if revision == "b".repeat(40).as_str() {
            let mut first = line(1, "c".repeat(40), "bob", "older change", "old");
            first.previous = Some("d".repeat(40));
            Ok(AnnotatedRevision {
                path: path.into(),
                revision: revision.into(),
                content: "old\n".into(),
                lines: vec![first],
            })
        } else if revision == "d".repeat(40).as_str() {
            Ok(AnnotatedRevision {
                path: path.into(),
                revision: revision.into(),
                content: "root\n".into(),
                lines: vec![line(1, "e".repeat(40), "carol", "root change", "root")],
            })
        } else {
            Err(CoreError::InvalidInput("Unknown test revision".into()))
        }
    }
}

struct Services(AppServices);
impl Drop for Services {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

fn install_project() -> Services {
    let original = app_services();
    set_app_services(AppServices {
        project: Arc::new(ContinuityProject),
        ..original.clone()
    });
    Services(original)
}

#[component]
fn AnnotateHarness() -> impl IntoElement {
    untracked(|| {
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        store::seed_sample_workspace_tree();
        store::seed_dirty_project_file("active.ets");
        store::update_active_content("one\ntwo\n".into());
        let root = store::current_project_root();
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root],
            ready: true,
            ..Default::default()
        });
        crate::projects::local::<crate::plugins::vcs::annotate::Prefs>().set(Default::default());
        let line = |line, summary: &str, text: &str, previous: Option<String>| BlameLine {
            line,
            commit: "a".repeat(40),
            author: "alice".into(),
            summary: summary.into(),
            text: text.into(),
            timestamp: 1_700_000_100,
            commit_timestamp: 1_700_000_100,
            previous,
            previous_path: Some("active.ets".into()),
            filename: "active.ets".into(),
        };
        store::git::seed_editor_info(
            false,
            open_deveco_core::plugin::vcs::GitEditorInfo {
                changes: vec![],
                annotations: vec![
                    line(1, "first change", "one", Some("b".repeat(40))),
                    line(2, "first change", "two", None),
                ],
            },
        );
        store::git::seed_annotated(true);
    });
    view()
        .size_full()
        .flex_col()
        .child(
            text(move || {
                format!(
                    "Ignore whitespace {}",
                    crate::projects::local::<crate::plugins::vcs::annotate::Prefs>()
                        .with(|prefs| prefs.ignore_whitespace)
                )
            })
            .test_id("annotate-prefs"),
        )
        .child(crate::editor::editor_pane())
}

#[test]
fn annotate_gutter_menu_and_previous_revision_view_trace_history() -> Result<(), String> {
    let _services = install_project();
    reset_scenario(Vec::new(), Vec::new());
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AnnotateHarness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = nsh_engine::Size::new(px(1040.), px(680.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:git-annotate-1")?;
    app.wait_for("id:git-annotate-2")?;
    app.hover("id:git-annotate-1")?;
    app.wait_for("first change\nfull commit message body")?;
    app.right_click("id:git-annotate-1")?;
    for label in [
        "Show Affected Files",
        "Show Diff",
        "Copy Revision Number",
        "Annotate Previous Revision",
        "Open in Git Log",
        "View Options",
    ] {
        app.wait_for(label)?;
    }
    app.press("View Options")?;
    for label in [
        "Ignore Whitespaces",
        "Detect Movements Within File",
        "Detect Movements Across Files",
        "Show Commit Timestamp",
        "Show Relative Dates",
    ] {
        app.wait_for(label)?;
    }
    app.press("Ignore Whitespaces")?;
    app.wait_for("Ignore whitespace true")?;
    app.right_click("id:git-annotate-1")?;
    app.press("Annotate Previous Revision")?;
    app.wait_for("id:annotate-revision-view")?;
    app.wait_for("id:annotate-revision-line-1")?;
    app.wait_for("old")?;
    app.right_click("id:annotate-revision-line-1")?;
    app.press("Annotate Previous Revision")?;
    app.wait_for("root")?;
    let revisions = SCENARIO.lock().unwrap().revisions.clone();
    assert_eq!(revisions, ["b".repeat(40), "d".repeat(40)]);
    app.press("id:annotate-revision-close")?;
    app.wait_for_gone("id:annotate-revision-view", Duration::from_secs(1))?;
    app.wait_for("id:git-annotate-1")
}

#[component]
fn TreeMenuHarness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    let root = PathBuf::from("/work/tree");
    crate::projects::local::<store::git::Roots>().set(store::git::Roots {
        selected: root.clone(),
        repos: vec![root.clone()],
        ready: true,
        ..Default::default()
    });
    let changes = vec![
        VcsChange {
            path: "src/a.ets".into(),
            status: ChangeKind::Modified,
            previous: None,
            staged: false,
            message: String::new(),
        },
        VcsChange {
            path: "src/deep/b.ets".into(),
            status: ChangeKind::Modified,
            previous: None,
            staged: false,
            message: String::new(),
        },
        VcsChange {
            path: "new.log".into(),
            status: ChangeKind::Untracked,
            previous: None,
            staged: false,
            message: String::new(),
        },
    ];
    crate::projects::local::<Window>().set(Window {
        root: Some(root),
        provider: Some(Provider::git()),
        generation: catalog().generation,
        operation: Some(Operation::Status),
        changes: Arc::new(changes.clone()),
        sidebar: Some(Arc::new(Response::Status {
            branch: "main".into(),
            changes,
        })),
        ..Default::default()
    });
    view()
        .size_full()
        .flex_col()
        .child(sidebar())
        .child(when(workflows::visible, || {
            crate::modals::dismiss_on_escape(workflows::close);
            dynamic(workflows::dialog)
        }))
}

#[test]
fn commit_tree_offers_group_file_and_row_actions() -> Result<(), String> {
    let _services = install_project();
    let changes = vec![
        VcsChange {
            path: "src/a.ets".into(),
            status: ChangeKind::Modified,
            previous: None,
            staged: false,
            message: String::new(),
        },
        VcsChange {
            path: "src/deep/b.ets".into(),
            status: ChangeKind::Modified,
            previous: None,
            staged: false,
            message: String::new(),
        },
        VcsChange {
            path: "new.log".into(),
            status: ChangeKind::Untracked,
            previous: None,
            staged: false,
            message: String::new(),
        },
    ];
    reset_scenario(changes, Vec::new());
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TreeMenuHarness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = nsh_engine::Size::new(px(980.), px(900.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:commit-row:vcs.status/src/a.ets")?;
    app.right_click("id:commit-row:vcs.status/src/a.ets")?;
    for label in [
        "Show Diff",
        "Jump to Source",
        "Rollback…",
        "Add to .gitignore",
        "Shelve Changes…",
        "Stash Selected Files…",
        "Create Patch…",
        "Copy Path",
        "Move to Another Changelist",
    ] {
        app.wait_for(label)?;
    }
    app.press("Shelve Changes…")?;
    app.wait_for("id:git.form.submit")?;
    app.press("Cancel")?;
    app.wait_for_gone("id:git.form.submit", Duration::from_secs(1))?;
    app.right_click("id:commit-row:plugin_tools.untracked/new.log")?;
    app.wait_for("Delete Untracked")?;
    app.press("Delete Untracked")?;
    app.wait_for("Review delete untracked files")?;
    assert!(recorded().iter().any(|operation| matches!(
        operation,
        Operation::Workflow(Workflow::DeleteUntracked { paths })
            if paths.len() == 1 && paths[0].as_str() == "new.log"
    )));
    app.press("Back to changes")?;
    app.wait_for("id:commit-row:vcs.status/src/deep")?;
    app.right_click("id:commit-row:vcs.status/src/deep")?;
    for label in [
        "Rollback…",
        "Add to .gitignore",
        "Shelve Changes…",
        "Stash Selected Files…",
        "Create Patch…",
        "Copy Path",
    ] {
        app.wait_for(label)?;
    }
    Ok(())
}

#[component]
fn SavedHarness() -> impl IntoElement {
    untracked(|| {
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = PathBuf::from("/work/saved");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root.clone()],
            ready: true,
            ..Default::default()
        });
        let items = vec![SavedChange {
            id: "abc".into(),
            title: "On main: saved work".into(),
        }];
        crate::projects::local::<Window>().set(Window {
            root: Some(root),
            provider: Some(Provider::git()),
            generation: catalog().generation,
            operation: Some(Operation::Query(Query::Stashes)),
            saved_shelf: false,
            sidebar: Some(Arc::new(Response::Snapshot(Snapshot::Changes(items)))),
            ..Default::default()
        });
    });
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .on_press(|| {
                    let items = vec![SavedChange {
                        id: "abc".into(),
                        title: "On main: saved work".into(),
                    }];
                    crate::projects::local::<Window>().update(|window| {
                        window.result = Some(Arc::new(Response::Snapshot(Snapshot::Changes(
                            items.clone(),
                        ))));
                        window.sidebar = window.result.clone();
                        window.operation = Some(Operation::Query(Query::Stashes));
                        window.saved_shelf = false;
                        window.error = None;
                        window.busy = false;
                    });
                })
                .child(text("Saved tab")),
        )
        .child(text(move || {
            let loaded = crate::projects::local::<Window>().with(|window| {
                matches!(
                    window.result.as_deref(),
                    Some(Response::Diff { patch }) if patch.contains("+changed")
                )
            });
            if loaded {
                "Diff loaded"
            } else {
                "Diff pending"
            }
        }))
        .child(sidebar())
        .child(when(workflows::visible, || {
            crate::modals::dismiss_on_escape(workflows::close);
            dynamic(workflows::dialog)
        }))
}

#[component]
fn NativeTabsHarness() -> impl IntoElement {
    untracked(|| {
        crate::projects::test_scope();
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = PathBuf::from("/work/tabs");
        store::seed_project_root(root.clone());
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root.clone()],
            ready: true,
            ..Default::default()
        });
        let snapshot = Arc::new(Response::Snapshot(Snapshot::Changes(vec![SavedChange {
            id: "abc".into(),
            title: "Stash item".into(),
        }])));
        crate::projects::local::<Window>().set(Window {
            root: Some(root),
            provider: Some(Provider::git()),
            generation: catalog().generation,
            operation: Some(Operation::Query(Query::Stashes)),
            saved_shelf: false,
            sidebar: Some(snapshot.clone()),
            result: Some(snapshot),
            ..Default::default()
        });
    });
    view()
        .size_full()
        .flex_col()
        .child(crate::controls::secondary_button("Before", || {}))
        .child(view().flex_1().min_h(px(0.)).child(sidebar()))
        .child(crate::controls::secondary_button("After", || {}))
}

#[test]
fn native_git_tabs_are_one_keyboard_stop_across_content_rebuilds() -> Result<(), String> {
    use nsh_core::platform::{Idiom, Os};
    use nsh_core::prelude::AccessibilityRole;

    let _services = install_project();
    reset_scenario(Vec::new(), Vec::new());
    let mut config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<NativeTabsHarness>());
    config.environment.os = Os::MacOs;
    config.environment.idiom = Idiom::Desktop;
    config.viewport = nsh_engine::Size::new(px(980.), px(700.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Stash item")?;
    {
        let list = app
            .screen()
            .accessibility(Some("id:git-tabs"))?
            .expect("Git tab list");
        assert_eq!(list.role, Some(AccessibilityRole::Tablist));
        let tabs = list
            .children
            .iter()
            .filter(|child| child.role == Some(AccessibilityRole::Tab))
            .collect::<Vec<_>>();
        assert_eq!(
            tabs.iter().map(|tab| tab.name.as_str()).collect::<Vec<_>>(),
            ["Changes", "Shelf", "Stash"]
        );
        assert!(!tabs[0].selected && !tabs[1].selected && tabs[2].selected);
    }
    assert_eq!(
        app.screen().accessibility_orientation("id:git-tabs")?,
        Some(nsh_core::geometry::Axis::Horizontal)
    );
    let selected = |app: &mut Headless, name: &str| -> Result<(), String> {
        let selector = format!("role:tab[{name}]");
        app.wait_until(
            &format!("`{name}` selected"),
            Duration::from_secs(2),
            |screen| screen.selected(&selector) == Ok(true),
        )
    };
    // Tab reaches the list at the selected Stash tab.
    app.press_key("tab")?;
    app.press_key("tab")?;
    // Right wraps to Changes; the content rebuild keeps the focus for Home/End.
    app.press_key("right")?;
    selected(&mut app, "Changes")?;
    app.wait_for_gone("Stash item", Duration::from_secs(1))?;
    app.press_key("right")?;
    selected(&mut app, "Shelf")?;
    app.press_key("right")?;
    selected(&mut app, "Stash")?;
    app.press_key("home")?;
    selected(&mut app, "Changes")?;
    app.press_key("end")?;
    selected(&mut app, "Stash")?;
    app.press_key("left")?;
    selected(&mut app, "Shelf")?;
    // One Tab leaves the tab list for the adjacent toolbar, so arrows stop
    // changing the tabs; Shift+Tab returns to the selected tab.
    app.press_key("tab")?;
    app.press_key("right")?;
    app.idle(Duration::from_millis(80))?;
    assert!(app.screen().selected("role:tab[Shelf]")?);
    app.press_key("shift+tab")?;
    app.press_key("left")?;
    selected(&mut app, "Changes")?;
    Ok(())
}

#[test]
fn saved_tab_expands_files_and_runs_file_level_actions() -> Result<(), String> {
    let _services = install_project();
    let saved = vec![
        VcsChange {
            path: "src/a.ets".into(),
            status: ChangeKind::Modified,
            previous: None,
            staged: false,
            message: String::new(),
        },
        VcsChange {
            path: "src/dir/b.ets".into(),
            status: ChangeKind::Added,
            previous: None,
            staged: false,
            message: String::new(),
        },
    ];
    reset_scenario(Vec::new(), saved);
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SavedHarness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = nsh_engine::Size::new(px(980.), px(700.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("On main: saved work")?;
    app.press("id:saved-toggle-abc")?;
    app.wait_for("id:saved-file-abc-src/a.ets")?;
    app.wait_for("id:saved-dir-abc-src")?;
    app.press("id:saved-diff-abc-src/a.ets")?;
    app.wait_for("Diff loaded")?;
    app.press("id:saved-select-abc-src/a.ets")?;
    app.wait_for("id:saved-apply-selected-abc")?;
    app.press("Saved tab")?;
    app.wait_for("id:saved-unstash-branch-abc")?;
    app.press("id:saved-unstash-branch-abc")?;
    app.wait_for("id:git.form.vcs.branch_name")?;
    app.type_text("id:git.form.vcs.branch_name", "feature")?;
    app.press("id:git.form.submit")?;
    app.wait_for("Review Unstash into branch")?;
    assert!(recorded().iter().any(|operation| matches!(
        operation,
        Operation::Workflow(Workflow::UnstashBranch { shelf: false, branch, .. }) if branch.as_str() == "feature"
    )));
    app.press("Back to changes")?;
    app.press("Saved tab")?;
    app.wait_for("id:saved-clear-stashes")?;
    app.press("id:saved-clear-stashes")?;
    app.wait_for("Review Clear stashes")?;
    assert!(
        recorded()
            .iter()
            .any(|operation| matches!(operation, Operation::Workflow(Workflow::ClearStashes)))
    );
    Ok(())
}

#[component]
fn MergeContinuityHarness() -> impl IntoElement {
    untracked(|| {
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = PathBuf::from("/work/merge");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root.clone()],
            ready: true,
            ..Default::default()
        });
        let conflicts = SCENARIO.lock().unwrap().changes.clone();
        crate::projects::local::<Window>().set(Window {
            root: Some(root),
            provider: Some(Provider::git()),
            generation: catalog().generation,
            operation: Some(Operation::Status),
            changes: Arc::new(conflicts.clone()),
            sidebar: Some(Arc::new(Response::Status {
                branch: "main".into(),
                changes: conflicts,
            })),
            ..Default::default()
        });
    });
    view()
        .size_full()
        .flex_col()
        .child(view().flex_1().min_h(px(0.)).child(sidebar()))
        .child(when(merge::listing, || dynamic(merge::conflicts)))
        .child(when(merge::prompting, || dynamic(merge::continue_dialog)))
}

#[test]
fn merge_resolution_returns_to_list_and_prompts_continue() -> Result<(), String> {
    let _services = install_project();
    let conflicts = vec![
        VcsChange {
            path: "a.ets".into(),
            status: ChangeKind::Conflicted,
            previous: None,
            staged: false,
            message: "UU".into(),
        },
        VcsChange {
            path: "b.ets".into(),
            status: ChangeKind::Conflicted,
            previous: None,
            staged: false,
            message: "UU".into(),
        },
    ];
    reset_scenario(conflicts, Vec::new());
    let mut config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MergeContinuityHarness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = nsh_engine::Size::new(px(1120.), px(780.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:commit-row:plugin_tools.conflicted/a.ets")?;
    app.press("Resolve Conflicts…")?;
    app.wait_for("id:merge-file-0")?;
    app.wait_for("id:merge-apply-non-conflicting")?;
    app.press("Accept Yours")?;
    app.wait_for("Confirm operation")?;
    app.press("Confirm operation")?;
    app.wait_for("id:merge-file-0")?;
    app.wait_for("b.ets")?;
    assert_eq!(SCENARIO.lock().unwrap().changes.len(), 1);
    app.press("Accept Yours")?;
    app.wait_for("Confirm operation")?;
    app.press("Confirm operation")?;
    app.wait_for("All conflicts resolved — Continue Merge / Rebase / Cherry-Pick?")?;
    app.press("Continue Merge")?;
    app.wait_for("Review Continue merge operation")?;
    assert!(recorded().iter().any(|operation| matches!(
        operation,
        Operation::Workflow(Workflow::Resume {
            progress: vcs::Progress::Merging,
            action: vcs::Resume::Continue
        })
    )));
    Ok(())
}
