mod continuity;
mod refresh;
use super::*;
use crate::{
    i18n::{LanguageOption, init_i18n},
    services::set_app_services,
};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices,
    plugin::{ToolService, vcs::Preview},
};
use std::{
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

#[derive(Default)]
struct Tools(AtomicUsize);

impl ToolService for Tools {
    fn vcs(&self, _: &Path, request: Request) -> Result<Response, String> {
        match &request.operation {
            Operation::Status => Ok(Response::Status {
                branch: "main".into(),
                changes: vec![VcsChange {
                    path: "note.txt".into(),
                    status: ChangeKind::Modified,
                    staged: self.0.load(Ordering::Relaxed) > 0,
                    previous: None,
                    message: String::new(),
                }],
            }),
            Operation::Stage { path } if path == "note.txt" => {
                let preview = Preview {
                    provider: request.provider,
                    generation: request.generation,
                    operation: request.operation,
                    detail: "Review note.txt".into(),
                    patch: None,
                    revision: "private git index".into(),
                    target_revision: None,
                };
                if let Some(approved) = request.confirmation {
                    assert_eq!(preview, approved);
                    self.0.fetch_add(1, Ordering::Relaxed);
                    Ok(Response::Applied {
                        summary: String::new(),
                    })
                } else {
                    Ok(Response::Preview(preview))
                }
            }
            _ => Err("Unexpected test operation".into()),
        }
    }
}

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

#[component]
fn Harness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .on_press(|| {
                    let mut provider = Provider::git();
                    provider.id = "test-provider".into();
                    begin(provider, Operation::Status);
                })
                .child(text("Review changes")),
        )
        .child(sidebar())
}

#[test]
fn the_git_sidebar_cannot_stage_before_explicit_confirmation() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let tools = Arc::new(Tools::default());
    set_app_services(AppServices {
        plugin_tools: tools.clone(),
        ..original
    });
    let mut app = Headless::start(nsh_engine::EngineConfig {
        viewport: nsh_engine::Size::new(px(1080.), px(720.)),
        ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>())
    })
    .expect("Commit sidebar");
    app.wait_for("Review changes")?;
    app.press("Review changes")?;
    app.wait_for("note.txt")?;
    app.press("Stage")?;
    app.wait_for("Review note.txt")?;
    app.press("Back to changes")?;
    app.wait_for("note.txt")?;
    assert_eq!(tools.0.load(Ordering::Relaxed), 0);
    app.press("Stage")?;
    app.wait_for("Confirm operation")?;
    app.press("Confirm operation")?;
    app.wait_for("Unstage")?;
    assert_eq!(tools.0.load(Ordering::Relaxed), 1);
    Ok(())
}

#[component]
fn GitLogHarness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    global::<store::git::Roots>().set(store::git::Roots {
        selected: "/work/plain".into(),
        repos: vec!["/work/alpha".into(), "/work/library".into()],
        plain: vec!["/work/plain".into()],
        ready: true,
        error: None,
    });
    view()
        .size_full()
        .flex_col()
        .child(when(commit_available, || text("Commit available")))
        .child(graph::panel())
}

#[test]
fn plain_folder_confirmation_and_log_filters_follow_repository_selection() -> Result<(), String> {
    let mut app = Headless::start(nsh_engine::EngineConfig {
        viewport: nsh_engine::Size::new(px(1130.), px(610.)),
        ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<GitLogHarness>())
    })
    .expect("Repository picker");
    app.wait_for("Version control is not enabled")?;
    app.press("Create Git Repository")?;
    app.wait_for("Initialize main here and keep existing files.")?;
    app.press("Cancel")?;
    app.wait_for("Create Git Repository")?;
    app.press("plain")?;
    app.press("/work/alpha")?;
    app.wait_for("Commit available")?;
    app.wait_for("Active Repository")?;
    for menu in ["Branch", "User", "Date", "Paths", "Graph"] {
        app.wait_for(menu)?;
    }
    app.press("Date")?;
    app.press("Last 7 days")?;
    app.wait_for("Last 7 days")?;
    app.press("Paths")?;
    app.press("/work/alpha")?;
    app.wait_for("Paths 1/2")?;
    app.press("alpha")?;
    app.press("/work/library")?;
    app.wait_for("library")?;
    app.wait_for("Date")?;
    app.wait_for("Paths")?;
    Ok(())
}

#[component]
fn MergeHarness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    let root = PathBuf::from("/work/merge");
    global::<store::git::Roots>().set(store::git::Roots {
        selected: root.clone(),
        repos: vec![root.clone()],
        ready: true,
        ..Default::default()
    });
    nsh_core::element::desktop::window()
        .id("main")
        .content(move || {
            let root = root.clone();
            view()
                .size_full()
                .child(
                    nsh_base::button()
                        .on_press(move || {
                            let doc = Arc::new(vcs::MergeDocument {
                                binary: None,
                                current: "main".into(),
                                incoming: "feature/docs".into(),
                                ours: Some("ours\n".into()),
                                theirs: Some("theirs\n".into()),
                                base: Some("base\n".into()),
                                working: Some("conflict\n".into()),
                                regions: vec![vcs::ConflictRegion {
                                    edits: Default::default(),
                                    range: 0..9,
                                    ours: "ours\n".into(),
                                    theirs: "theirs\n".into(),
                                    base: Some("base\n".into()),
                                }],
                            });
                            merge::load(&doc);
                            global::<Window>().set(Window {
                                root: Some(root.clone()),
                                provider: Some(Provider::git()),
                                generation: catalog().generation,
                                operation: Some(Operation::MergeEditor {
                                    path: "readme.txt".into(),
                                }),
                                result: Some(Arc::new(Response::MergeEditor(doc))),
                                ..Default::default()
                            });
                        })
                        .child(text("Open merge")),
                )
                .child(merge::window())
        })
}

#[test]
fn merge_dialog_keeps_edits_until_discard_and_closes_only_the_child() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_engine::Root::of::<MergeHarness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    let mut app = Headless::start(config).expect("Merge dialog");
    app.wait_for("Open merge")?;
    app.press("Open merge")?;
    app.wait_for("Merge Revisions")?;
    assert_eq!(app.window_ids()?, ["main", "git-merge"]);
    app.wait_for("0 / 1 resolved")?;
    app.press("Accept both")?;
    app.wait_for("1 / 1 resolved")?;
    app.press("id:git.merge.reset")?;
    app.wait_for("id:git.merge.confirm")?;
    app.press_key("escape")?;
    assert!(!app.screen().matches("id:git.merge.confirm")?);
    app.wait_for("1 / 1 resolved")?;
    app.press("id:git.merge.reset")?;
    app.press("id:git.merge.confirm")?;
    app.wait_for("0 / 1 resolved")?;
    app.press("Accept both")?;
    app.press_key("escape")?;
    app.wait_for("Discard Result")?;
    app.press_key("escape")?;
    assert!(!app.screen().matches("Discard Result")?);
    app.wait_for("1 / 1 resolved")?;
    app.press("Cancel")?;
    app.wait_for("Continue Merge")?;
    app.press("Continue Merge")?;
    app.wait_for("1 / 1 resolved")?;
    app.press_window_close("git-merge")?;
    app.wait_for("Discard Result")?;
    app.press("Continue Merge")?;
    app.press_key("escape")?;
    app.wait_for("Discard Result")?;
    app.press("Discard Result")?;
    assert_eq!(app.window_ids()?, ["main"]);
    Ok(())
}

#[component]
fn DirectoryChangesHarness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    let root = PathBuf::from("/work/project");
    crate::projects::local::<store::git::Roots>().set(store::git::Roots {
        selected: root.clone(),
        repos: vec![root.clone(), root.join("src/nested")],
        ready: true,
        ..Default::default()
    });
    crate::projects::local::<Window>().set(Window {
        root: Some(root),
        provider: Some(Provider::git()),
        generation: catalog().generation,
        operation: Some(Operation::Status),
        directory: Some("src".into()),
        ..Default::default()
    });
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .on_press(|| {
                    live_status(Ok(Response::Status {
                        branch: "main".into(),
                        changes: [
                            "src/main/index.ets",
                            "src-other/outside.ets",
                            "src/nested/subrepo.ets",
                        ]
                        .into_iter()
                        .map(|path| VcsChange {
                            path: path.into(),
                            status: ChangeKind::Modified,
                            previous: None,
                            staged: true,
                            message: String::new(),
                        })
                        .collect(),
                    }));
                })
                .child(text("Refresh status")),
        )
        .child(sidebar())
}

#[test]
fn refreshing_directory_changes_keeps_the_scope_and_hides_repository_writes() -> Result<(), String>
{
    let mut app = Headless::start(nsh_engine::EngineConfig {
        viewport: nsh_engine::Size::new(px(900.), px(640.)),
        ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DirectoryChangesHarness>())
    })
    .expect("Scoped changes sidebar");
    app.wait_for("Refresh status")?;
    app.press("Refresh status")?;
    app.wait_for("index.ets")?;
    app.wait_for("Unstage")?;
    for label in ["subrepo.ets", "outside.ets", "Commit and Push…"] {
        app.wait_for_gone(label, std::time::Duration::from_secs(1))?;
    }
    Ok(())
}

#[test]
fn index_writes_accept_only_the_exact_native_plan() {
    let operation = Operation::StageGroup {
        changes: vec![VcsChange {
            path: "note.txt".into(),
            status: ChangeKind::Modified,
            staged: false,
            previous: None,
            message: String::new(),
        }],
    };
    let plan = Preview {
        provider: String::new(),
        generation: 3,
        operation: operation.clone(),
        detail: "index".into(),
        patch: None,
        revision: "snapshot".into(),
        target_revision: None,
    };
    let calls = AtomicUsize::new(0);
    apply_index_snapshot(operation.clone(), 3, |request| {
        assert!(request.provider.is_empty());
        assert_eq!(request.operation, operation);
        if calls.fetch_add(1, Ordering::Relaxed) == 0 {
            assert!(request.confirmation.is_none());
            Ok(Response::Preview(plan.clone()))
        } else {
            assert_eq!(request.confirmation.as_ref(), Some(&plan));
            Ok(Response::Applied {
                summary: String::new(),
            })
        }
    })
    .unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 2);

    for invalid in [
        Preview {
            provider: "extension".into(),
            ..plan.clone()
        },
        Preview {
            generation: 4,
            ..plan.clone()
        },
        Preview {
            operation: Operation::Push,
            ..plan.clone()
        },
    ] {
        assert!(
            apply_index_snapshot(operation.clone(), 3, |request| {
                assert!(request.confirmation.is_none());
                Ok(Response::Preview(invalid.clone()))
            })
            .is_err()
        );
    }
    for forbidden in [
        Operation::Push,
        Operation::Discard {
            path: "note.txt".into(),
        },
        Operation::Hunk {
            action: HunkAction::Discard,
            path: "note.txt".into(),
            index: 0,
            snapshot: "".into(),
        },
    ] {
        assert!(apply_index_snapshot(forbidden, 3, |_| panic!("unexpected write")).is_err());
    }
}

#[test]
fn commit_tree_uses_one_tab_stop_and_space_keeps_extension_review() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let tools = Arc::new(Tools::default());
    set_app_services(AppServices {
        plugin_tools: tools.clone(),
        ..original
    });
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.viewport = nsh_engine::Size::new(px(462.), px(720.));
    let mut app = Headless::start(config).expect("Keyboard changes sidebar");
    app.wait_for("Review changes")?;
    app.press("Review changes")?;
    app.wait_for("note.txt")?;
    app.type_text("id:commit-message", " ")?;
    app.press_key("shift+tab")?;
    app.press_key("shift+tab")?;
    app.press_key("left")?;
    app.wait_for_gone("note.txt", std::time::Duration::from_secs(1))?;
    app.press_key("right")?;
    app.wait_for("note.txt")?;
    app.press_key("down")?;
    app.press_key("space")?;
    app.wait_for("Review note.txt")?;
    assert_eq!(tools.0.load(Ordering::Relaxed), 0);
    Ok(())
}
