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

#[derive(Default)]
struct Fixture {
    events: Mutex<Vec<String>>,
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
        Ok(vec![HvigorTask {
            name: "greetAtlas".into(),
            group: "customize".into(),
            ..Default::default()
        }])
    }
    fn run_hvigor_task(&self, _: &BuildRequest, task: &HvigorTask) -> CoreResult<BuildReport> {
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
