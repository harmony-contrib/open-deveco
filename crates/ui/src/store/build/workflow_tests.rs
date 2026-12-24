use super::*;
use crate::{
    i18n::{LanguageOption, init_i18n},
    services::set_app_services,
};
use nsh_testing::Headless;
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct HvigorRequest {
    product: String,
    module: String,
    module_root: String,
    target_name: String,
    target: Option<BuildTarget>,
    build_mode: String,
    task: String,
}

#[derive(Default)]
struct Fixture {
    events: Mutex<Vec<String>>,
    hvigor_requests: Mutex<Vec<HvigorRequest>>,
    discovered: Mutex<Option<Vec<HvigorTask>>>,
    remote: bool,
}
impl Fixture {
    fn record(&self, event: &str) {
        self.events.lock().unwrap().push(event.into())
    }
}
impl CompanionService for Fixture {
    fn connect(&self, _: &Path, _: &str, _: &str) -> CoreResult<()> {
        unreachable!()
    }
    fn disconnect(&self) {}
    fn connected_root(&self) -> Option<PathBuf> {
        Some("other-workspace".into())
    }
    fn has_local_terminal(&self) -> bool {
        false
    }
}
impl BuildService for Fixture {
    fn companion(&self) -> Option<&dyn CompanionService> {
        self.remote.then_some(self)
    }
    fn name(&self) -> &'static str {
        "fixture"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        unreachable!()
    }
    fn build_patch(&self, req: &BuildRequest, installed: &Path) -> CoreResult<HotReloadPatch> {
        assert_eq!(req.module_name, "entry");
        assert_eq!(installed, Path::new("entry-signed.hap"));
        self.record("package");
        Ok(HotReloadPatch {
            package: "entry-signed.hqf".into(),
            source_map: Some(b"map".to_vec()),
        })
    }
    fn build_update(
        &self,
        req: &BuildRequest,
        installed: &Path,
    ) -> CoreResult<Option<HotReloadPatch>> {
        if req.target == Some(BuildTarget::Hsp) {
            assert_eq!(req.module_name, "shared");
            assert_eq!(installed, Path::new("shared-signed.hsp"));
            self.record("package shared");
            Ok(Some(HotReloadPatch {
                package: "shared-signed.hqf".into(),
                source_map: None,
            }))
        } else {
            self.build_patch(req, installed).map(Some)
        }
    }
    fn patch_applied(&self, req: &BuildRequest, _: &HotReloadPatch) -> CoreResult<()> {
        self.record(&format!("confirmed {}", req.module_name));
        Ok(())
    }
    fn hvigor_tasks(
        &self,
        _: &BuildRequest,
        _: &[(String, String)],
    ) -> CoreResult<Vec<HvigorTask>> {
        self.record("tasks");
        if let Some(tasks) = self.discovered.lock().unwrap().clone() {
            return Ok(tasks);
        }
        Ok(vec![HvigorTask {
            name: "greetAtlas".into(),
            group: "customize".into(),
            ..Default::default()
        }])
    }
    fn run_hvigor_task(&self, req: &BuildRequest, task: &HvigorTask) -> CoreResult<BuildReport> {
        self.hvigor_requests.lock().unwrap().push(HvigorRequest {
            product: req.product_name.clone(),
            module: req.module_name.clone(),
            module_root: req
                .module_root
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            target_name: req.target_name.clone(),
            target: req.target,
            build_mode: req.build_mode.as_str().to_owned(),
            task: task.name.clone(),
        });
        self.record(&task.name);
        Ok(BuildReport {
            success: true,
            ..Default::default()
        })
    }
}
impl DeviceService for Fixture {
    fn name(&self) -> &'static str {
        "fixture"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(vec![])
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn resolve_pid(&self, device: &str, bundle: &str) -> CoreResult<Option<u32>> {
        assert_eq!((device, bundle), ("emulator", "org.example"));
        Ok(Some(42))
    }
    fn apply_patch(&self, device: &str, path: &Path) -> CoreResult<()> {
        assert_eq!(device, "emulator");
        if path == Path::new("shared-signed.hqf") {
            self.record("apply shared");
            return Err(CoreError::ProcessFailed("device rejected shared".into()));
        }
        assert_eq!(path, Path::new("entry-signed.hqf"));
        self.record("apply");
        Ok(())
    }
}
impl DapService for Fixture {
    fn name(&self) -> &'static str {
        "fixture"
    }
    fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        unreachable!()
    }
    fn stop_session(&self, handle: &DebugSessionHandle) -> CoreResult<()> {
        assert_eq!(handle.session_id, "session");
        Ok(())
    }
    fn update_source_map(&self, id: &str, map: &[u8]) -> CoreResult<()> {
        assert_eq!(id, "session");
        assert_eq!(map, b"map");
        self.record("map");
        Ok(())
    }
    fn snapshot(&self, _: &str) -> Option<DebugSessionSnapshot> {
        Some(snapshot())
    }
}
fn snapshot() -> DebugSessionSnapshot {
    DebugSessionSnapshot {
        session_id: "session".into(),
        status: DebugSessionStatus::Running,
        ..Default::default()
    }
}
struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone())
    }
}

#[component]
fn RemoteTasks() -> impl IntoElement {
    crate::projects::test_scope();
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    crate::store::seed_plugin_editor();
    state().update(|s| s.project.root = "demo".into());
    view()
        .size_full()
        .child(crate::panels::hvigor::panel())
        .child(crate::companion::layer())
}

#[test]
fn hvigor_refresh_and_run_require_pairing_the_current_workspace() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let fixture = Arc::new(Fixture {
        remote: true,
        ..Default::default()
    });
    set_app_services(AppServices {
        build: fixture.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RemoteTasks>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = nsh_engine::Size::new(px(960.), px(760.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:hvigor.refresh")?;
    ui.press("id:hvigor.refresh")?;
    ui.wait_for("other-workspace")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("other-workspace", Duration::from_secs(1))?;
    ui.press("id:hvigor.command")?;
    ui.type_text("id:hvigor.input", "assembleApp")?;
    ui.submit("id:hvigor.input")?;
    ui.wait_for("other-workspace")?;
    assert!(fixture.events.lock().unwrap().is_empty());
    Ok(())
}

#[component]
fn Harness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    crate::store::seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.name = "Atlas".into();
        s.project.bundle_name = Some("org.example".into());
        s.project.build_modes = vec!["debug".into(), "release".into()];
        s.selected_device_id = Some("emulator".into());
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration {
                auto_apply: true,
                ..Default::default()
            }],
            active: 0,
        };
        s.reload = Some(ReloadTarget {
            request: configurations::request(s, BuildTask::Build),
            device_id: "emulator".into(),
            profile: "entry".into(),
            bundle: "org.example".into(),
            installed: "entry-signed.hap".into(),
            additional: Vec::new(),
            session: Some("session".into()),
            launch_pid: Some(42),
            pending: None,
        });
        s.debug_snapshot = Some(snapshot());
    });
    let _pump = set_interval(Duration::from_millis(25), poll_runtime_streams);
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .test_id("save")
                .on_press(|| {
                    state().update(|s| {
                        saved(s, Path::new("demo/entry/src/main/ets/pages/Index.ets"));
                        saved(s, Path::new("demo/entry/src/main/ets/pages/Other.ets"));
                    })
                })
                .child(text("Save")),
        )
        .child(
            nsh_base::button()
                .test_id("save-shared")
                .on_press(|| {
                    state().update(|s| {
                        let module = |name: &str, kind| ModuleInfo {
                            name: name.into(),
                            kind,
                            root: Path::new("demo").join(name),
                            targets: vec![ModuleTargetInfo {
                                name: "default".into(),
                                apply_to_products: Vec::new(),
                            }],
                            abilities: vec![],
                            device_types: vec![],
                        };
                        s.project.modules = vec![
                            module("entry", ModuleKind::Entry),
                            module("shared", ModuleKind::Hsp),
                        ];
                        let profile = &mut s.profiles.items[0];
                        profile.multi_deploy = true;
                        profile.deploy_modules = vec!["shared".into()];
                        let modules = configurations::deployment_requests(s).unwrap();
                        let reload = s.reload.as_mut().unwrap();
                        reload.additional = vec![(modules[1].clone(), "shared-signed.hsp".into())];
                        saved(
                            s,
                            Path::new("demo/shared/src/default/resources/rawfile/page.txt"),
                        );
                    })
                })
                .child(text("Save shared")),
        )
        .child(
            nsh_base::button()
                .test_id("stop")
                .on_press(crate::store::debug_stop)
                .child(text("Stop")),
        )
        .child(text(status_message))
        .child(crate::panels::hvigor::panel())
}

#[test]
fn auto_apply_coalesces_saves_and_hvigor_discovers_custom_tasks() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let fixture = Arc::new(Fixture::default());
    set_app_services(AppServices {
        build: fixture.clone(),
        device: fixture.clone(),
        dap: fixture.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = nsh_engine::Size::new(px(380.), px(620.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:hvigor.folder:/tasks")?;
    assert!(!ui.screen().matches("assembleApp")?);
    ui.press("id:hvigor.folder:/tasks")?;
    ui.press_key("right")?;
    ui.wait_for("id:hvigor.folder:/group/build")?;
    ui.press_key("down")?;
    ui.press_key("right")?;
    ui.wait_for("assembleApp")?;
    assert!(ui.screen().selected("id:hvigor.folder:/group/build")?);
    ui.press_key("left")?;
    ui.wait_for_gone("assembleApp", Duration::from_secs(1))?;
    ui.press_key("left")?;
    ui.press_key("left")?;
    ui.wait_for_gone("id:hvigor.folder:/group/build", Duration::from_secs(1))?;
    ui.press("id:hvigor.expand")?;
    ui.wait_for("assembleApp")?;
    assert!(fixture.events.lock().unwrap().is_empty());
    ui.press("id:save")?;
    ui.wait_until(
        "Changes applied with elapsed time",
        Duration::from_secs(5),
        |screen| {
            screen.texts().into_iter().any(|text| {
                text.strip_prefix("Changes applied (")
                    .and_then(|value| value.strip_suffix(" ms)"))
                    .is_some_and(|ms| ms.parse::<u64>().is_ok())
            })
        },
    )?;
    // An active debugger owns the status bar except for patch notifications.
    ui.press("id:stop")?;
    ui.wait_for("Debug session stopped")?;
    ui.press("id:hvigor.collapse")?;
    ui.wait_for_gone("assembleApp", Duration::from_secs(1))?;
    ui.press("id:hvigor.expand")?;
    ui.wait_for("assembleApp")?;
    ui.press("id:hvigor.refresh")?;
    ui.wait_for("greetAtlas")?;
    ui.press("id:hvigor.command")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:hvigor.input", Duration::from_secs(1))?;
    ui.press("id:hvigor.command")?;
    ui.type_text("id:hvigor.input", "greetAtlas")?;
    ui.press("id:hvigor.submit")?;
    ui.wait_for("Build finished (0 ms)")?;
    assert_eq!(
        *fixture.events.lock().unwrap(),
        [
            "package",
            "apply",
            "confirmed entry",
            "map",
            "tasks",
            "greetAtlas"
        ]
    );
    Ok(())
}

#[component]
fn ExpansionHarness() -> impl IntoElement {
    crate::projects::test_scope();
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    crate::store::seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.name = "Atlas".into();
        s.project.bundle_name = Some("org.example".into());
        let module = |name: &str, kind| ModuleInfo {
            name: name.into(),
            kind,
            root: Path::new("demo").join(name),
            targets: vec![ModuleTargetInfo {
                name: "default".into(),
                apply_to_products: Vec::new(),
            }],
            abilities: vec![],
            device_types: vec![],
        };
        s.project.modules = vec![
            module("entry", ModuleKind::Entry),
            module("shared", ModuleKind::Hsp),
        ];
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration::default()],
            active: 0,
        };
    });
    let mounted = signal(true);
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .test_id("remount")
                .on_press(move || mounted.set(!mounted.get_untracked()))
                .child(text("Remount")),
        )
        .child(text(status_message))
        .child(when(
            move || mounted.get(),
            move || {
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::panels::hvigor::panel())
            },
        ))
}

fn start_expansion_harness() -> Headless {
    start_expansion_harness_on(nsh_core::platform::Os::MacOs)
}

fn start_expansion_harness_on(os: nsh_core::platform::Os) -> Headless {
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ExpansionHarness>());
    cfg.environment.os = os;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = nsh_engine::Size::new(px(720.), px(760.));
    Headless::start(cfg).unwrap()
}

fn expansion_services() -> (Restore, Arc<Fixture>) {
    let original = app_services();
    let fixture = Arc::new(Fixture::default());
    set_app_services(AppServices {
        build: fixture.clone(),
        device: fixture.clone(),
        dap: fixture.clone(),
        ..original.clone()
    });
    (Restore(original), fixture)
}

#[test]
fn hvigor_tree_opens_with_project_root_and_keyboard_controls_expansion() -> Result<(), String> {
    let (_restore, _fixture) = expansion_services();
    let mut ui = start_expansion_harness();
    ui.wait_for("id:hvigor.folder:/tasks")?;
    ui.wait_for("id:hvigor.folder:/configs")?;
    ui.wait_for("id:hvigor.folder:entry@default")?;
    ui.wait_for("id:hvigor.folder:shared@default")?;

    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(true)
    );
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/tasks")?
            .expanded,
        Some(false)
    );
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/configs")?
            .expanded,
        Some(false)
    );
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:entry@default")?
            .expanded,
        Some(false)
    );
    assert!(!ui.screen().matches("id:hvigor.folder:/group/build")?);
    assert!(
        !ui.screen()
            .matches("id:hvigor.folder:entry@default/tasks")?
    );
    assert!(!ui.screen().matches("assembleApp")?);
    assert!(!ui.screen().matches("assembleHap")?);

    // Left folds the focused root and keeps every child reachable again.
    ui.press("id:hvigor.folder:/")?;
    ui.press_key("left")?;
    ui.wait_for_gone("id:hvigor.folder:entry@default", Duration::from_secs(1))?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(false)
    );
    ui.press_key("right")?;
    ui.wait_for("id:hvigor.folder:entry@default")?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(true)
    );

    // Down reaches Tasks; Right, Enter and Space toggle it.
    ui.press_key("down")?;
    ui.wait_until("Tasks focused", Duration::from_secs(1), |screen| {
        screen.selected("id:hvigor.folder:/tasks").unwrap_or(false)
    })?;
    ui.press_key("right")?;
    ui.wait_for("id:hvigor.folder:/group/build")?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/tasks")?
            .expanded,
        Some(true)
    );
    ui.press_key("enter")?;
    ui.wait_for_gone("id:hvigor.folder:/group/build", Duration::from_secs(1))?;
    ui.press_key("space")?;
    ui.wait_for("id:hvigor.folder:/group/build")?;

    // Toolbar Collapse All folds descendants but keeps the project root open
    // so first-level entries stay visible; repeating it leaves the same tree.
    ui.press("id:hvigor.collapse")?;
    ui.wait_for_gone("id:hvigor.folder:/group/build", Duration::from_secs(1))?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(true)
    );
    for id in [
        "id:hvigor.folder:/tasks",
        "id:hvigor.folder:/configs",
        "id:hvigor.folder:entry@default",
        "id:hvigor.folder:shared@default",
    ] {
        assert!(
            ui.screen().matches(id)?,
            "{id} should stay visible after Collapse All"
        );
        assert_eq!(
            ui.screen().accessibility_state(id)?.expanded,
            Some(false),
            "{id} should fold beneath the project root"
        );
    }
    ui.press("id:hvigor.collapse")?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(true)
    );
    assert!(ui.screen().matches("id:hvigor.folder:entry@default")?);

    // Expand All opens every level.
    ui.press("id:hvigor.expand")?;
    ui.wait_for("id:hvigor.folder:entry@default/tasks")?;
    ui.wait_for("assembleHap")?;

    // Collapse All again keeps the root open; manually folding the root hides
    // its direct children and stays distinct from Collapse All.
    ui.press("id:hvigor.collapse")?;
    ui.wait_for_gone(
        "id:hvigor.folder:entry@default/tasks",
        Duration::from_secs(1),
    )?;
    assert!(ui.screen().matches("id:hvigor.folder:entry@default")?);
    ui.press("id:hvigor.folder:/")?;
    ui.press_key("left")?;
    ui.wait_for_gone("id:hvigor.folder:entry@default", Duration::from_secs(1))?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(false)
    );
    ui.press("id:hvigor.collapse")?;
    ui.wait_for("id:hvigor.folder:entry@default")?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(true)
    );
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/tasks")?
            .expanded,
        Some(false)
    );
    assert!(!ui.screen().matches("id:hvigor.folder:/group/build")?);
    Ok(())
}

#[test]
fn hvigor_tree_keeps_manual_expansion_across_menu_refresh_and_remount() -> Result<(), String> {
    let (_restore, _fixture) = expansion_services();
    let mut ui = start_expansion_harness();
    ui.wait_for("id:hvigor.folder:entry@default")?;

    // Expand module, its Tasks folder and the build group by keyboard.
    ui.press("id:hvigor.folder:entry@default")?;
    ui.press_key("right")?;
    ui.wait_for("id:hvigor.folder:entry@default/tasks")?;
    ui.press_key("down")?;
    ui.press_key("right")?;
    ui.wait_for("id:hvigor.folder:entry@default/group/build")?;
    ui.press_key("down")?;
    ui.press_key("right")?;
    ui.wait_for("assembleHap")?;

    // The node context menu collapses and reopens it without losing nested
    // disclosures.
    ui.right_click("id:hvigor.folder:entry@default")?;
    ui.wait_for("Collapse")?;
    ui.press("Collapse")?;
    ui.wait_for_gone(
        "id:hvigor.folder:entry@default/tasks",
        Duration::from_secs(1),
    )?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:entry@default")?
            .expanded,
        Some(false)
    );
    ui.right_click("id:hvigor.folder:entry@default")?;
    ui.wait_for("Expand")?;
    ui.press("Expand")?;
    ui.wait_for("id:hvigor.folder:entry@default/tasks")?;
    ui.wait_for("id:hvigor.folder:entry@default/group/build")?;
    ui.wait_for("assembleHap")?;

    // A manual Tasks expansion survives a refresh that discovers new groups.
    ui.press("id:hvigor.folder:/tasks")?;
    ui.press_key("right")?;
    ui.wait_for("id:hvigor.folder:/group/build")?;
    ui.press("id:hvigor.refresh")?;
    ui.wait_for("Hvigor tasks loaded")?;
    ui.wait_for("id:hvigor.folder:/group/customize")?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/tasks")?
            .expanded,
        Some(true)
    );
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:entry@default")?
            .expanded,
        Some(true)
    );
    for selector in [
        "id:hvigor.folder:entry@default/tasks",
        "id:hvigor.folder:entry@default/group/build",
    ] {
        assert_eq!(
            ui.screen().accessibility_state(selector)?.expanded,
            Some(true),
            "{selector} should stay open after refresh"
        );
    }
    ui.wait_for("assembleHap")?;

    // Switching the tool away and back keeps the project window's expansion.
    ui.press("id:remount")?;
    ui.wait_for_gone("id:hvigor.panel", Duration::from_secs(1))?;
    ui.press("id:remount")?;
    ui.wait_for("id:hvigor.panel")?;
    ui.wait_for("id:hvigor.folder:/group/customize")?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:entry@default")?
            .expanded,
        Some(true)
    );
    ui.wait_for("assembleHap")?;

    // Esc closes Execute Hvigor Task and returns focus to its toolbar button.
    ui.press("id:hvigor.command")?;
    ui.wait_for("id:hvigor.input")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:hvigor.input", Duration::from_secs(1))?;
    ui.press_key("enter")?;
    ui.wait_for("id:hvigor.input")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:hvigor.input", Duration::from_secs(1))?;
    Ok(())
}

#[test]
fn hvigor_context_collapse_all_keeps_root_until_manual_collapse() -> Result<(), String> {
    let (_restore, _fixture) = expansion_services();
    let mut ui = start_expansion_harness();
    ui.wait_for("id:hvigor.folder:entry@default")?;

    // Expand a module, its Tasks folder and the build group.
    ui.press("id:hvigor.folder:entry@default")?;
    ui.press_key("right")?;
    ui.wait_for("id:hvigor.folder:entry@default/tasks")?;
    ui.press_key("down")?;
    ui.press_key("right")?;
    ui.wait_for("id:hvigor.folder:entry@default/group/build")?;
    ui.press_key("down")?;
    ui.press_key("right")?;
    ui.wait_for("assembleHap")?;

    // Context Collapse All folds every node below the project root, keeps
    // first-level entries visible and is idempotent.
    for _ in 0..2 {
        ui.right_click("id:hvigor.folder:entry@default")?;
        ui.wait_for("role:menuitem[Collapse All]")?;
        ui.press("role:menuitem[Collapse All]")?;
        ui.wait_for_gone("role:menuitem[Collapse All]", Duration::from_secs(1))?;
        ui.wait_for_gone(
            "id:hvigor.folder:entry@default/tasks",
            Duration::from_secs(1),
        )?;
        assert_eq!(
            ui.screen()
                .accessibility_state("id:hvigor.folder:/")?
                .expanded,
            Some(true)
        );
        assert!(ui.screen().matches("id:hvigor.folder:/tasks")?);
        assert!(ui.screen().matches("id:hvigor.folder:entry@default")?);
        assert_eq!(
            ui.screen()
                .accessibility_state("id:hvigor.folder:entry@default")?
                .expanded,
            Some(false)
        );
        assert!(!ui.screen().matches("assembleHap")?);
    }

    // Manually collapsing the root remains distinct from Collapse All.
    ui.right_click("id:hvigor.folder:/")?;
    ui.wait_for("role:menuitem[Collapse]")?;
    ui.press("role:menuitem[Collapse]")?;
    ui.wait_for_gone("role:menuitem[Collapse]", Duration::from_secs(1))?;
    ui.wait_for_gone("id:hvigor.folder:entry@default", Duration::from_secs(1))?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(false)
    );

    // Collapse All from the manually folded root restores the root while
    // keeping its direct children folded.
    ui.right_click("id:hvigor.folder:/")?;
    ui.wait_for("role:menuitem[Collapse All]")?;
    ui.press("role:menuitem[Collapse All]")?;
    ui.wait_for_gone("role:menuitem[Collapse All]", Duration::from_secs(1))?;
    ui.wait_for("id:hvigor.folder:entry@default")?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(true)
    );
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:entry@default")?
            .expanded,
        Some(false)
    );
    assert!(
        !ui.screen()
            .matches("id:hvigor.folder:entry@default/tasks")?
    );
    assert!(!ui.screen().matches("id:hvigor.folder:/group/build")?);
    Ok(())
}

#[test]
fn hvigor_keyboard_context_menu_cancels_back_and_collapses_below_root() -> Result<(), String> {
    let (_restore, _fixture) = expansion_services();
    let mut ui = start_expansion_harness_on(nsh_core::platform::Os::Linux);
    ui.wait_for("id:hvigor.folder:entry@default")?;

    // Expand a module so Collapse All has descendants to fold.
    ui.press("id:hvigor.folder:entry@default")?;
    ui.press_key("right")?;
    ui.wait_for("id:hvigor.folder:entry@default/tasks")?;

    // Shift+F10 opens the focused root's context menu; Escape cancels it and
    // returns focus to the node, so Left folds the root as usual.
    ui.press("id:hvigor.folder:/")?;
    ui.press_key("shift+f10")?;
    ui.wait_for("role:menuitem[Collapse]")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("role:menuitem[Collapse]", Duration::from_secs(1))?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(true)
    );
    ui.press_key("left")?;
    ui.wait_for_gone("id:hvigor.folder:entry@default", Duration::from_secs(1))?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(false)
    );

    // Open the menu by keyboard again, pass Expand and Expand All, and choose
    // Collapse All: the root reopens while descendants stay folded.
    ui.press_key("shift+f10")?;
    ui.wait_for("role:menuitem[Expand]")?;
    ui.press_key("down")?;
    ui.press_key("down")?;
    ui.press_key("space")?;
    ui.wait_for_gone("role:menuitem[Collapse All]", Duration::from_secs(1))?;
    ui.wait_for("id:hvigor.folder:entry@default")?;
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:/")?
            .expanded,
        Some(true)
    );
    assert_eq!(
        ui.screen()
            .accessibility_state("id:hvigor.folder:entry@default")?
            .expanded,
        Some(false)
    );
    assert!(
        !ui.screen()
            .matches("id:hvigor.folder:entry@default/tasks")?
    );
    assert!(!ui.screen().matches("id:hvigor.folder:/group/build")?);
    Ok(())
}

#[test]
fn multi_module_reload_only_confirms_patches_accepted_by_the_device() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let fixture = Arc::new(Fixture::default());
    set_app_services(AppServices {
        build: fixture.clone(),
        device: fixture.clone(),
        dap: fixture.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    cfg.viewport = nsh_engine::Size::new(px(460.), px(700.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:save-shared")?;
    ui.press("id:save-shared")?;
    ui.wait_until("Shared module rejected", Duration::from_secs(5), |screen| {
        screen
            .texts()
            .into_iter()
            .any(|text| text.contains("device rejected shared"))
    })?;
    assert_eq!(
        *fixture.events.lock().unwrap(),
        [
            "package",
            "package shared",
            "apply",
            "confirmed entry",
            "map",
            "apply shared"
        ]
    );
    Ok(())
}

struct PersistProject;

impl ProjectService for PersistProject {
    fn name(&self) -> &'static str {
        "persist-project"
    }
    fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
        Ok(ProjectInfo {
            arkui_x: None,
            name: "open-deveco".into(),
            root: root.to_path_buf(),
            bundle_name: None,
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
    fn save_log_level(&self, _: open_deveco_core::LogRecordLevel) -> CoreResult<()> {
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
    fn save_run_configurations(&self, _: &Path, _: &RunConfigurations) -> CoreResult<()> {
        Ok(())
    }
}

#[component]
fn ProductHarness() -> impl IntoElement {
    crate::projects::test_scope();
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    crate::store::seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.name = "Atlas".into();
        s.project.products = ["free", "paid"]
            .into_iter()
            .map(|name| ProductInfo {
                name: name.into(),
                ..Default::default()
            })
            .collect();
        s.project.build_modes = vec!["debug".into(), "release".into()];
        s.project.modules = vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "demo/entry".into(),
            targets: vec![
                ModuleTargetInfo {
                    name: "lite".into(),
                    apply_to_products: vec!["free".into()],
                },
                ModuleTargetInfo {
                    name: "pro".into(),
                    apply_to_products: vec!["paid".into()],
                },
            ],
            abilities: vec![],
            device_types: vec![],
        }];
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration {
                name: "entry".into(),
                module_name: "entry".into(),
                product_name: "free".into(),
                target_name: "lite".into(),
                build_mode: BuildMode::Debug,
                target: BuildTarget::Hap,
                ..Default::default()
            }],
            active: 0,
        };
    });
    let _pump = set_interval(Duration::from_millis(25), poll_runtime_streams);
    view()
        .size_full()
        .flex_col()
        .child(
            view()
                .flex_row()
                .flex_1()
                .min_h(px(0.))
                .child(
                    view()
                        .w(px(360.))
                        .h_full()
                        .flex_shrink_0()
                        .child(crate::panels::hvigor::panel()),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .child(crate::panels::logs_panel()),
                ),
        )
        .child(text(status_message).test_id("product-status"))
        .child(
            text(|| format!("active={}", configurations::active_product()))
                .test_id("active-product"),
        )
        .child(text(|| format!("mode={}", configurations::mode().as_str())).test_id("active-mode"))
}

#[test]
fn hvigor_rerun_uses_active_product_and_requires_reselect_after_product_switch()
-> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let fixture = Arc::new(Fixture::default());
    set_app_services(AppServices {
        build: fixture.clone(),
        project: Arc::new(PersistProject),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ProductHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = nsh_engine::Size::new(px(1180.), px(760.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:hvigor.panel")?;
    ui.wait_for("id:hvigor.product")?;
    ui.wait_for("active=free")?;
    ui.wait_for("mode=debug")?;
    ui.wait_for("id:build-rerun")?;

    // Discovered tasks belong to the product that listed them; switching away
    // clears the cached listing so returning does not revive stale tasks.
    ui.press("id:hvigor.refresh")?;
    ui.wait_for("Hvigor tasks loaded")?;
    ui.press("id:hvigor.expand")?;
    ui.wait_for("greetAtlas")?;
    ui.press("id:hvigor.product")?;
    ui.wait_for("paid")?;
    ui.press("paid")?;
    ui.wait_for("active=paid")?;
    ui.press("id:hvigor.product")?;
    ui.wait_for("free")?;
    ui.press("free")?;
    ui.wait_for("active=free")?;
    ui.wait_until(
        "stale task list cleared",
        Duration::from_secs(2),
        |screen| !screen.matches("greetAtlas").unwrap_or(true),
    )?;

    // Keyboard entry opens the task command; Escape cancels without launching
    // and returns focus so Enter opens it again.
    ui.press("id:hvigor.command")?;
    ui.wait_for("id:hvigor.input")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:hvigor.input", Duration::from_secs(1))?;
    assert!(fixture.hvigor_requests.lock().unwrap().is_empty());
    ui.press_key("enter")?;
    ui.wait_for("id:hvigor.input")?;
    ui.clear("id:hvigor.input")?;
    ui.type_text("id:hvigor.input", "entry@lite:assembleHap")?;
    ui.submit("id:hvigor.input")?;
    let done = fixture.clone();
    ui.wait_until(
        "initial hvigor task",
        Duration::from_secs(5),
        move |screen| {
            done.hvigor_requests.lock().unwrap().len() == 1
                && screen
                    .texts()
                    .iter()
                    .any(|text| text.contains("Build finished"))
        },
    )?;
    {
        let requests = fixture.hvigor_requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].product, "free");
        assert_eq!(requests[0].module, "entry");
        assert_eq!(requests[0].module_root, "demo/entry");
        assert_eq!(requests[0].target_name, "lite");
        assert_eq!(requests[0].target, Some(BuildTarget::Hap));
        assert_eq!(requests[0].build_mode, "debug");
        assert_eq!(requests[0].task, "assembleHap");
    }
    ui.wait_until("rerun available", Duration::from_secs(3), |screen| {
        screen.enabled("id:build-rerun").unwrap_or(false)
    })?;

    // Switching to the other product updates the active target and invalidates
    // the rerun instead of pairing paid with the old lite target.
    ui.press("id:hvigor.product")?;
    ui.wait_for("paid")?;
    ui.press("paid")?;
    ui.wait_for("active=paid")?;
    ui.wait_until("stale target prompt", Duration::from_secs(3), |screen| {
        screen
            .texts()
            .iter()
            .any(|text| text.contains("Select a task target and run again"))
    })?;
    assert!(!ui.screen().enabled("id:build-rerun")?);
    assert!(
        fixture
            .hvigor_requests
            .lock()
            .unwrap()
            .iter()
            .all(|request| !(request.product == "paid" && request.target_name == "lite"))
    );

    // Reselecting a valid target in the new product's build mode launches with
    // the active product, target, module root and release mode.
    ui.press("id:hvigor.mode")?;
    ui.wait_for("release")?;
    ui.press("release")?;
    ui.wait_for("mode=release")?;
    ui.press("id:hvigor.command")?;
    ui.wait_for("id:hvigor.input")?;
    ui.clear("id:hvigor.input")?;
    ui.type_text("id:hvigor.input", "entry@pro:assembleHap")?;
    ui.submit("id:hvigor.input")?;
    let done = fixture.clone();
    ui.wait_until(
        "reselect task completes",
        Duration::from_secs(5),
        move |screen| {
            done.hvigor_requests.lock().unwrap().len() == 2
                && screen.enabled("id:build-rerun").unwrap_or(false)
        },
    )?;
    {
        let requests = fixture.hvigor_requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].product, "paid");
        assert_eq!(requests[1].module, "entry");
        assert_eq!(requests[1].module_root, "demo/entry");
        assert_eq!(requests[1].target_name, "pro");
        assert_eq!(requests[1].target, Some(BuildTarget::Hap));
        assert_eq!(requests[1].build_mode, "release");
        assert_eq!(requests[1].task, "assembleHap");
    }

    ui.press("id:build-rerun")?;
    let done = fixture.clone();
    ui.wait_until("rerun task completes", Duration::from_secs(5), move |_| {
        done.hvigor_requests.lock().unwrap().len() == 3
    })?;
    let requests = fixture.hvigor_requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[2], requests[1]);
    assert!(
        requests
            .iter()
            .all(|request| !(request.product == "paid" && request.target_name == "lite"))
    );
    Ok(())
}

fn metadata_task(
    module: Option<(&str, &str)>,
    group: &str,
    name: &str,
    description: &str,
) -> HvigorTask {
    HvigorTask {
        module: module.map(|(module, target)| (module.into(), target.into())),
        group: group.into(),
        name: name.into(),
        description: description.into(),
    }
}

#[component]
fn TaskMetadataHarness() -> impl IntoElement {
    crate::projects::test_scope();
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    crate::store::seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.name = "Atlas".into();
        s.project.bundle_name = Some("org.example".into());
        s.project.build_modes = vec!["debug".into(), "release".into()];
        let module = |name: &str| ModuleInfo {
            name: name.into(),
            kind: ModuleKind::Entry,
            root: Path::new("demo").join(name),
            targets: vec![ModuleTargetInfo {
                name: "default".into(),
                apply_to_products: Vec::new(),
            }],
            abilities: vec![],
            device_types: vec![],
        };
        s.project.modules = vec![module("entry"), module("shared")];
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration::default()],
            active: 0,
        };
    });
    view()
        .size_full()
        .flex_col()
        .child(text(status_message))
        .child(crate::panels::hvigor::panel())
}

#[test]
fn hvigor_refresh_merges_discovered_descriptions_and_preserves_selection() -> Result<(), String> {
    let original = app_services();
    let discovered = vec![
        metadata_task(
            None,
            "build",
            "assembleApp",
            "Assemble the packaged app from the project.",
        ),
        metadata_task(None, "build", "clean", "Remove generated build caches."),
        metadata_task(None, "help", "tasks", "List project tasks."),
        metadata_task(
            None,
            "customize",
            "greetAtlas",
            "Greet Atlas from a custom plugin.",
        ),
        metadata_task(
            Some(("entry", "default")),
            "build",
            "assembleHap",
            "Package the entry HAP.",
        ),
        metadata_task(
            Some(("shared", "default")),
            "build",
            "assembleHap",
            "Package the shared HAP.",
        ),
        metadata_task(
            Some(("entry", "default")),
            "customize",
            "entryOnly",
            "Run an entry-only plugin task.",
        ),
        metadata_task(
            Some(("shared", "default")),
            "customize",
            "sharedOnly",
            "Run a shared-only plugin task.",
        ),
    ];
    let fixture = Arc::new(Fixture {
        discovered: Mutex::new(Some(discovered)),
        ..Default::default()
    });
    set_app_services(AppServices {
        build: fixture.clone(),
        ..original.clone()
    });
    let _restore = Restore(original);
    let mut cfg =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TaskMetadataHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = nsh_engine::Size::new(px(720.), px(760.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:hvigor.folder:/tasks")?;
    assert!(
        fixture.events.lock().unwrap().is_empty(),
        "opening the Hvigor tree must not run project plugins"
    );

    ui.press("id:hvigor.expand")?;
    ui.wait_for("id:hvigor.task:assembleApp")?;
    ui.wait_for("id:hvigor.task:entry@default:assembleHap")?;
    ui.wait_for("id:hvigor.task:shared@default:assembleHap")?;
    ui.hover("id:hvigor.task:assembleApp")?;
    ui.wait_for("Assemble the task for the packaged app.")?;

    ui.press("id:hvigor.task:assembleApp")?;
    ui.wait_until("assembleApp selected", Duration::from_secs(1), |screen| {
        screen
            .selected("id:hvigor.task:assembleApp")
            .unwrap_or(false)
    })?;
    ui.press("id:hvigor.refresh")?;
    ui.wait_for("Hvigor tasks loaded")?;
    ui.wait_for("id:hvigor.task:greetAtlas")?;
    assert!(
        ui.screen().selected("id:hvigor.task:assembleApp")?,
        "refresh must keep the selected task after its metadata changes"
    );
    for (selector, description) in [
        (
            "id:hvigor.task:assembleApp",
            "Assemble the packaged app from the project.",
        ),
        ("id:hvigor.task:clean", "Remove generated build caches."),
        ("id:hvigor.task:tasks", "List project tasks."),
        (
            "id:hvigor.task:greetAtlas",
            "Greet Atlas from a custom plugin.",
        ),
        (
            "id:hvigor.task:entry@default:assembleHap",
            "Package the entry HAP.",
        ),
        (
            "id:hvigor.task:shared@default:assembleHap",
            "Package the shared HAP.",
        ),
    ] {
        ui.hover(selector)?;
        ui.wait_for(description)?;
    }

    // A second refresh moves the selected custom task to another group and
    // replaces its description; selection follows the task identity.
    ui.press("id:hvigor.task:greetAtlas")?;
    ui.wait_until("greetAtlas selected", Duration::from_secs(1), |screen| {
        screen
            .selected("id:hvigor.task:greetAtlas")
            .unwrap_or(false)
    })?;
    {
        let mut discovered = fixture.discovered.lock().unwrap();
        let task = discovered
            .as_mut()
            .and_then(|tasks| tasks.iter_mut().find(|task| task.name == "greetAtlas"))
            .expect("fixture should include greetAtlas");
        task.group = "other".into();
        task.description = "Updated Atlas greeting description.".into();
    }
    ui.press("id:hvigor.refresh")?;
    ui.wait_for("id:hvigor.folder:/group/other")?;
    ui.wait_for("id:hvigor.task:greetAtlas")?;
    assert!(
        ui.screen().selected("id:hvigor.task:greetAtlas")?,
        "selection must survive group and description changes"
    );
    ui.hover("id:hvigor.task:greetAtlas")?;
    ui.wait_for("Updated Atlas greeting description.")?;

    // Keyboard entry and Esc cancel return focus to the execute button.
    ui.press("id:hvigor.command")?;
    ui.wait_for("id:hvigor.input")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:hvigor.input", Duration::from_secs(1))?;
    ui.press_key("enter")?;
    ui.wait_for("id:hvigor.input")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:hvigor.input", Duration::from_secs(1))?;
    assert_eq!(*fixture.events.lock().unwrap(), ["tasks", "tasks"]);
    Ok(())
}
