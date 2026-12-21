use super::*;
use open_deveco_core::{
    CoreError, CoreResult, LogRecordLevel, OutlineSymbol, ProjectInfo, ProjectService,
    ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
};
use std::time::Duration;

#[derive(Default)]
struct GitProject(AtomicUsize, AtomicUsize);

impl ProjectService for GitProject {
    fn name(&self) -> &'static str {
        "git-test"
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
        root: &Path,
        request: &open_deveco_core::change_lists::Request,
    ) -> CoreResult<open_deveco_core::change_lists::Snapshot> {
        use open_deveco_core::change_lists::{List, Request, Snapshot};
        let mut lists = vec![List::default()];
        if root == Path::new("/work/first-move") {
            lists[0].name = "From metadata".into();
            return Ok(Snapshot {
                lists,
                files: [("Notes.txt".into(), Default::default())].into(),
                ..Default::default()
            });
        }
        if let Request::Create { name, comment, .. } = request {
            lists.push(List {
                id: 1,
                name: name.clone(),
                comment: comment.clone(),
            });
        }
        Ok(Snapshot {
            lists,
            ..Default::default()
        })
    }

    fn git_vcs(&self, _: &Path, request: &Request) -> CoreResult<Response> {
        match &request.operation {
            Operation::Status => {
                let call = self.0.fetch_add(1, Ordering::Relaxed);
                if call == 1 {
                    return Err(CoreError::ProcessFailed("temporary status error".into()));
                }
                Ok(Response::Status {
                    branch: "main".into(),
                    changes: vec![VcsChange {
                        path: format!("change{call}.ets"),
                        status: ChangeKind::Modified,
                        previous: None,
                        staged: call > 0,
                        message: String::new(),
                    }],
                })
            }
            Operation::References => Ok(Response::References { items: vec![] }),
            Operation::MergeEditor { path } if path == "icon.png" => {
                let side = |id: &str| {
                    Some(vcs::BinaryVersion {
                        oid: id.into(),
                        mode: "100644".into(),
                        bytes: 174,
                        timestamp: None,
                        image: None,
                    })
                };
                Ok(Response::MergeEditor(Arc::new(vcs::MergeDocument {
                    current: "main".into(),
                    incoming: "topic".into(),
                    base: None,
                    ours: None,
                    theirs: None,
                    working: None,
                    regions: Vec::new(),
                    binary: Some(vcs::BinaryConflict {
                        base: None,
                        ours: side("aaaaaaaa"),
                        theirs: side("bbbbbbbb"),
                        working_id: Some("aaaaaaaa".into()),
                    }),
                })))
            }
            Operation::SaveResolution {
                path,
                result: vcs::MergeResult::Theirs,
                original,
            } if path == "icon.png" && original.binary.is_some() => {
                let plan = Preview {
                    provider: request.provider.clone(),
                    generation: request.generation,
                    operation: request.operation.clone(),
                    detail: "Review icon.png".into(),
                    patch: None,
                    revision: "aaaaaaaa".into(),
                    target_revision: None,
                };
                if let Some(confirmation) = &request.confirmation {
                    assert_eq!(&plan, confirmation);
                    self.1.fetch_add(1, Ordering::Relaxed);
                    Ok(Response::Applied {
                        summary: String::new(),
                    })
                } else {
                    Ok(Response::Preview(plan))
                }
            }
            Operation::Workflow(vcs::Workflow::Apply(vcs::PatchSource::Clipboard(patch))) => {
                assert_eq!(patch, "diff --git a/note b/note");
                assert!(request.provider.is_empty() && request.confirmation.is_none());
                Ok(Response::Preview(Preview {
                    provider: request.provider.clone(),
                    generation: request.generation,
                    operation: request.operation.clone(),
                    detail: "Review clipboard patch".into(),
                    patch: None,
                    revision: "pending".into(),
                    target_revision: None,
                }))
            }
            Operation::Query(vcs::Query::Progress) => {
                Ok(Response::Snapshot(vcs::Snapshot::Progress(None)))
            }
            _ => Err(CoreError::NotImplemented("unexpected Git request")),
        }
    }
}

#[component]
fn ClipboardHarness() -> impl IntoElement {
    untracked(|| {
        crate::projects::test_scope();
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = PathBuf::from("/work/clipboard");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root.clone()],
            ready: true,
            ..Default::default()
        });
        let mut window = Window {
            provider: Some(Provider::git()),
            root: Some(root),
            generation: catalog().generation.wrapping_sub(1),
            operation: Some(Operation::Status),
            ..Default::default()
        };
        assert!(current(&window));
        window.provider.as_mut().unwrap().id = "stale-provider".into();
        window.root = Some(store::current_project_root());
        assert!(!current(&window));
    });
    view()
        .size_full()
        .child(
            view()
                .size_full()
                .flex_col()
                .child(
                    secondary_button(tr("vcs.apply_patch"), || {
                        drop(set_clipboard_text("diff --git a/note b/note".to_owned()));
                        workflows::show(workflows::Dialog::Apply);
                    })
                    .test_id("open-patch-dialog"),
                )
                .child(sidebar()),
        )
        .child(when(workflows::visible, || dynamic(workflows::dialog)))
}

#[test]
fn clipboard_patch_reaches_review_after_its_dialog_closes() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    set_app_services(AppServices {
        project: Arc::new(GitProject::default()),
        ..original
    });
    let mut app = Headless::start(nsh_engine::EngineConfig {
        viewport: nsh_engine::Size::new(px(980.), px(720.)),
        ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ClipboardHarness>())
    })
    .unwrap();
    app.wait_for("id:open-patch-dialog")?;
    app.press("id:open-patch-dialog")?;
    app.wait_for("Apply Patch from Clipboard…")?;
    app.press("Apply Patch from Clipboard…")?;
    app.wait_for_gone("Apply Patch from Clipboard…", Duration::from_secs(1))?;
    app.wait_for("Review clipboard patch")
}

#[component]
fn ConflictHarness() -> impl IntoElement {
    untracked(|| {
        crate::projects::test_scope();
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = PathBuf::from("/work/conflict");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root.clone()],
            ready: true,
            ..Default::default()
        });
        crate::projects::local::<Window>().set(Window {
            root: Some(root),
            provider: Some(Provider::git()),
            // Simulate an unrelated extension reload after the conflict was opened.
            generation: catalog().generation.wrapping_sub(1),
            operation: Some(Operation::Status),
            changes: Arc::new(vec![VcsChange {
                path: "icon.png".into(),
                status: ChangeKind::Conflicted,
                previous: None,
                staged: false,
                message: "UU".into(),
            }]),
            ..Default::default()
        });
    });
    view()
        .size_full()
        .child(view().size_full().flex_col().child(sidebar()))
        .child(when(merge::listing, merge::conflicts))
}

#[test]
fn accepting_a_binary_side_survives_the_dialog_and_requires_confirmation() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let project = Arc::new(GitProject::default());
    set_app_services(AppServices {
        project: project.clone(),
        ..original
    });
    let mut app = Headless::start(nsh_engine::EngineConfig {
        viewport: nsh_engine::Size::new(px(1080.), px(720.)),
        ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ConflictHarness>())
    })
    .expect("Git conflict list");
    app.wait_for("Resolve Conflicts…")?;
    app.press("Resolve Conflicts…")?;
    app.wait_for("id:merge-file-0")?;
    app.press("Accept Theirs")?;
    app.wait_for("Review icon.png")?;
    assert_eq!(project.1.load(Ordering::Relaxed), 0);
    app.press("Confirm operation")?;
    app.wait_for("change0.ets")?;
    app.wait_for_gone("Working…", Duration::from_secs(1))?;
    assert_eq!(project.1.load(Ordering::Relaxed), 1);
    Ok(())
}

#[component]
fn RefreshHarness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    store::seed_sample_workspace_tree();
    store::git::watch();
    effect(|| {
        if let Some(root) = store::git::selected() {
            crate::projects::local::<Window>().set(Window {
                root: Some(root),
                provider: Some(Provider::git()),
                generation: catalog().generation,
                operation: Some(Operation::Status),
                ..Default::default()
            });
        }
    });
    view()
        .size_full()
        .child(
            view()
                .size_full()
                .flex_col()
                .child(toolbar())
                .child(sidebar()),
        )
        .child(when(workflows::visible, || dynamic(workflows::dialog)))
}

#[test]
fn saving_from_a_temporary_dialog_updates_the_original_commit_tree() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    set_app_services(AppServices {
        project: Arc::new(GitProject::default()),
        ..original
    });
    let mut app = Headless::start(nsh_engine::EngineConfig {
        viewport: nsh_engine::Size::new(px(720.), px(680.)),
        ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RefreshHarness>())
    })
    .expect("Git changelist dialog");
    app.wait_for("change0.ets")?;
    app.press("id:list-new")?;
    app.wait_for("id:list-name")?;
    app.type_text("id:list-name", "Feature")?;
    app.press("id:list-submit")?;
    app.wait_for("id:commit-title:list:1")?;
    app.wait_for_gone("id:list-name", Duration::from_secs(1))?;
    app.press("id:list-new")?;
    app.wait_for("id:list-name")
}

#[test]
fn manual_refresh_publishes_one_snapshot_and_recovers_after_failure() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let project = Arc::new(GitProject::default());
    set_app_services(AppServices {
        project: project.clone(),
        ..original
    });
    let mut app = Headless::start(nsh_engine::EngineConfig {
        viewport: nsh_engine::Size::new(px(720.), px(680.)),
        ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RefreshHarness>())
    })
    .expect("Git refresh sidebar");
    app.wait_for("change0.ets")?;
    app.type_text("id:commit-message", "draft")?;
    app.press("id:vcs-reload")?;
    app.wait_for("process failed: temporary status error")?;
    app.wait_for_gone("Working…", Duration::from_secs(1))?;
    app.press("id:vcs-reload")?;
    app.wait_for("change2.ets")?;
    app.wait_for("Unstage")?;
    app.wait_for_gone("change0.ets", Duration::from_secs(1))?;
    app.wait_for_gone("Working…", Duration::from_secs(1))?;
    assert_eq!(app.screen().input_text("id:commit-message")?, Some("draft"));
    assert_eq!(project.0.load(Ordering::Relaxed), 3);
    Ok(())
}

#[component]
fn FirstMoveHarness() -> impl IntoElement {
    untracked(|| {
        crate::projects::test_scope();
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = PathBuf::from("/work/first-move");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root.clone()],
            ready: true,
            ..Default::default()
        });
        let changes = vec![VcsChange {
            path: "Notes.txt".into(),
            status: ChangeKind::Modified,
            previous: None,
            staged: false,
            message: String::new(),
        }];
        crate::projects::local::<Window>().set(Window {
            root: Some(root),
            provider: Some(Provider::git()),
            generation: catalog().generation,
            operation: Some(Operation::Status),
            sidebar: Some(Arc::new(Response::Status {
                branch: "main".into(),
                changes: changes.clone(),
            })),
            changes: Arc::new(changes),
            ..Default::default()
        });
    });
    view()
        .size_full()
        .child(
            view()
                .size_full()
                .flex_col()
                .child(sidebar())
                .child(text(|| {
                    if lists::snapshot().files.contains_key("Notes.txt") {
                        SharedString::from("Metadata loaded")
                    } else {
                        SharedString::from("Loading metadata")
                    }
                })),
        )
        .child(when(workflows::visible, || {
            crate::modals::dismiss_on_escape(workflows::close);
            dynamic(workflows::dialog)
        }))
}

#[test]
fn move_works_on_the_first_regular_changes_tree_by_keyboard_and_menu() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    set_app_services(AppServices {
        project: Arc::new(GitProject::default()),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FirstMoveHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = nsh_engine::Size::new(px(920.), px(680.));
    let mut app = Headless::start(cfg).unwrap();
    app.wait_for("Metadata loaded")?;
    app.press("id:commit-title:vcs.status/Notes.txt")?;
    app.press_key("mod+shift+m")?;
    app.wait_for("id:list-name")?;
    assert_eq!(
        app.screen().input_text("id:list-name")?,
        Some("From metadata")
    );
    app.press_key("escape")?;
    app.wait_for_gone("id:list-name", Duration::from_secs(1))?;
    app.right_click("id:commit-row:vcs.status/Notes.txt")?;
    app.press("Move to Another Changelist")?;
    app.wait_for("id:list-name")?;
    assert_eq!(
        app.screen().input_text("id:list-name")?,
        Some("From metadata")
    );
    Ok(())
}
