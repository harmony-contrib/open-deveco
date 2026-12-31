use super::*;
use crate::{
    i18n::{LanguageOption, init_i18n},
    services::{app_services, set_app_services},
    store::poll_runtime_streams,
};
use nsh_testing::Headless;
use open_deveco_core::plugin::{TestRequest, ToolAction, ToolRequest, ToolResult, ToolService};
use open_deveco_core::{
    AppServices, BeforeLaunchStep, BuildArtifact, BuildReport, BuildRequest, BuildService,
    BuildTarget, BuildTask, CoreResult, DapService, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DeviceInfo, DeviceService, HvigorTask, LaunchConfig, ModuleInfo,
    ModuleKind, ModuleTargetInfo, ProductInfo, ProjectInfo, RunConfiguration, RunConfigurationKind,
    RunConfigurations,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering},
    time::Duration,
};

#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<String>>>);

impl Events {
    fn push(&self, line: impl Into<String>) {
        self.0.lock().unwrap().push(line.into());
    }
    fn snapshot(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
    fn contains(&self, line: &str) -> bool {
        self.0.lock().unwrap().iter().any(|entry| entry == line)
    }
}

struct BuildDouble {
    events: Events,
    fail_hvigor: bool,
}

impl BuildService for BuildDouble {
    fn name(&self) -> &'static str {
        "before-launch-build-double"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn build(&self, _: &Path, target: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        Ok(BuildArtifact {
            target,
            output_path: PathBuf::from("demo/entry-signed.hap"),
            signed: true,
        })
    }
    fn run_sync_for(&self, _: &BuildRequest) -> CoreResult<BuildReport> {
        self.events.push("sync");
        Ok(BuildReport {
            success: true,
            ..Default::default()
        })
    }
    fn run_build(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        match req.task {
            BuildTask::Clean => {
                self.events.push("clean");
                Ok(BuildReport {
                    success: true,
                    ..Default::default()
                })
            }
            _ => {
                self.events.push("build");
                Ok(BuildReport {
                    success: true,
                    artifact: Some(BuildArtifact {
                        target: req.target.unwrap_or(BuildTarget::Hap),
                        output_path: PathBuf::from("demo/entry-signed.hap"),
                        signed: true,
                    }),
                    ..Default::default()
                })
            }
        }
    }
    fn run_hvigor_task(&self, req: &BuildRequest, task: &HvigorTask) -> CoreResult<BuildReport> {
        self.events
            .push(format!("hvigor:{}:{}", req.module_name, task.name));
        Ok(BuildReport {
            success: !self.fail_hvigor,
            logs: if self.fail_hvigor {
                vec!["custom task failed".into()]
            } else {
                Vec::new()
            },
            ..Default::default()
        })
    }
}

#[derive(Default)]
struct DeviceDouble {
    events: Events,
}

impl DeviceService for DeviceDouble {
    fn name(&self) -> &'static str {
        "before-launch-device-double"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(Vec::new())
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        self.events.push("install");
        Ok(())
    }
    fn install_packages(&self, _: &str, _: &[PathBuf], _: bool, _: &[String]) -> CoreResult<()> {
        self.events.push("install");
        Ok(())
    }
    fn launch_ability(&self, _: &LaunchConfig) -> CoreResult<String> {
        self.events.push("launch");
        Ok("ability started".into())
    }
    fn resolve_pid(&self, _: &str, _: &str) -> CoreResult<Option<u32>> {
        Ok(Some(42))
    }
    fn start_hilog(&self, _: &str, _: Option<&str>) -> CoreResult<()> {
        Ok(())
    }
}

struct DapDouble {
    events: Events,
}

impl DapService for DapDouble {
    fn name(&self) -> &'static str {
        "before-launch-dap-double"
    }
    fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        self.events.push("dap");
        Ok(DebugSessionHandle {
            session_id: "session-1".into(),
        })
    }
    fn snapshot(&self, id: &str) -> Option<DebugSessionSnapshot> {
        Some(DebugSessionSnapshot {
            session_id: id.into(),
            ..Default::default()
        })
    }
    fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
        Ok(())
    }
}

struct ToolDouble {
    events: Events,
    fail: bool,
    block: bool,
}

impl ToolService for ToolDouble {
    fn actions(&self, _: &Path) -> Vec<ToolAction> {
        ["First", "Second"]
            .into_iter()
            .map(|title| ToolAction {
                id: format!(
                    "{}{title}",
                    open_deveco_core::model::developer_tools::ExternalTool::PREFIX
                ),
                title: title.into(),
                point: "run.task".into(),
                generation: 1,
                debugger: false,
                test_cases: false,
                test_coverage: false,
                coverage_only: false,
                test_debug: None,
                discovery_events: Vec::new(),
            })
            .collect()
    }
    fn run(&self, request: ToolRequest) -> Result<ToolResult, String> {
        let title = request
            .id
            .strip_prefix(open_deveco_core::model::developer_tools::ExternalTool::PREFIX)
            .unwrap_or(&request.id)
            .to_owned();
        if self.block {
            self.events.push(format!("tool-start:{title}"));
            while !request.cancelled.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(2));
            }
            return Ok(ToolResult::External {
                stdout: String::new(),
                stderr: String::new(),
                success: true,
                status: "exit status: 0".into(),
            });
        }
        assert_eq!(request.operation, TestRequest::Run);
        self.events.push(format!("tool:{title}"));
        Ok(ToolResult::External {
            stdout: String::new(),
            stderr: String::new(),
            success: !self.fail,
            status: if self.fail {
                "exit status: 1".into()
            } else {
                "exit status: 0".into()
            },
        })
    }
}

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

fn demo_project() -> ProjectInfo {
    ProjectInfo {
        arkui_x: None,
        name: "Demo".into(),
        root: "demo".into(),
        bundle_name: Some("com.example.demo".into()),
        modules: vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "demo/entry".into(),
            targets: vec![ModuleTargetInfo {
                name: "default".into(),
                apply_to_products: vec!["default".into()],
            }],
            abilities: vec!["EntryAbility".into()],
            device_types: vec![],
        }],
        products: vec![ProductInfo {
            name: "default".into(),
            ..Default::default()
        }],
        build_modes: vec!["debug".into(), "release".into()],
    }
}

fn app_config(name: &str, before_launch: Vec<BeforeLaunchStep>) -> RunConfiguration {
    RunConfiguration {
        name: name.into(),
        kind: RunConfigurationKind::App,
        module_name: "entry".into(),
        product_name: "default".into(),
        target_name: "default".into(),
        ability_name: "EntryAbility".into(),
        target: BuildTarget::Hap,
        before_launch,
        ..Default::default()
    }
}

fn external_tool(name: &str) -> BeforeLaunchStep {
    BeforeLaunchStep::ExternalTool {
        command: format!(
            "{}{name}",
            open_deveco_core::model::developer_tools::ExternalTool::PREFIX
        ),
    }
}

fn hvigor_step(name: &str) -> BeforeLaunchStep {
    BeforeLaunchStep::HvigorTask {
        name: name.into(),
        module: None,
    }
}

fn screen_has(screen: &nsh_testing::Screen, needle: &str) -> bool {
    screen.texts().iter().any(|text| text.contains(needle))
}

macro_rules! before_launch_harness {
    ($name:ident, $profiles:expr) => {
        #[component]
        fn $name() -> impl IntoElement {
            crate::projects::test_scope();
            init_i18n(LanguageOption::En);
            crate::theme::apply_ide_theme();
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();
            state().update(|s| {
                s.screen = crate::store::AppScreen::Workspace;
                s.project = demo_project();
                s.selected_device_id = Some("device".into());
                s.devices = vec![DeviceInfo {
                    id: "device".into(),
                    name: "device".into(),
                    is_emulator: false,
                    state: open_deveco_core::DeviceState::Online,
                }];
                s.profiles = $profiles;
            });
            let _pump = set_interval(Duration::from_millis(15), poll_runtime_streams);
            view()
                .size_full()
                .flex_col()
                .child(
                    nsh_base::button()
                        .test_id("run")
                        .on_press(|| crate::store::trigger_run())
                        .child(text("Run")),
                )
                .child(
                    nsh_base::button()
                        .test_id("debug")
                        .on_press(|| crate::store::trigger_debug())
                        .child(text("Debug")),
                )
                .child(
                    nsh_base::button()
                        .test_id("cancel")
                        .on_press(|| crate::store::cancel_active_build())
                        .child(text("Cancel")),
                )
                .child(text(|| {
                    format!(
                        "busy={} status={}",
                        crate::store::build_busy(),
                        crate::store::status_message()
                    )
                }))
        }
    };
}

fn install_services(
    events: &Events,
    fail_hvigor: bool,
    tool_fail: bool,
    tool_block: bool,
) -> (Restore, Arc<BuildDouble>) {
    install_services_with_plugins(
        events,
        fail_hvigor,
        tool_fail,
        tool_block,
        crate::services::test_services().plugins,
    )
}

fn install_services_with_plugins(
    events: &Events,
    fail_hvigor: bool,
    tool_fail: bool,
    tool_block: bool,
    plugins: Arc<dyn open_deveco_core::plugin::PluginService>,
) -> (Restore, Arc<BuildDouble>) {
    let original = app_services();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        fail_hvigor,
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    let dap = Arc::new(DapDouble {
        events: events.clone(),
    });
    let tools = Arc::new(ToolDouble {
        events: events.clone(),
        fail: tool_fail,
        block: tool_block,
    });
    set_app_services(AppServices {
        build: build.clone(),
        device,
        dap,
        plugin_tools: tools,
        plugins,
        ..crate::services::test_services()
    });
    (Restore(original), build)
}

fn declarative_plugin_service() -> Arc<dyn open_deveco_core::plugin::PluginService> {
    use open_deveco_core::plugin::{
        Catalog, Extension, POINT_RUN_CONFIGURATION_TYPE, PluginInfo, PluginService,
    };
    struct DeclarativePlugins(Catalog);
    impl PluginService for DeclarativePlugins {
        fn catalog(&self) -> Arc<Catalog> {
            Arc::new(self.0.clone())
        }
    }
    Arc::new(DeclarativePlugins(Catalog {
        generation: 1,
        plugins: vec![PluginInfo {
            id: "demo.plugins".into(),
            enabled: true,
            permissions: vec!["extension.run.configurationType".into()],
            ..Default::default()
        }],
        extensions: vec![Extension {
            id: "demo.plugins.run".into(),
            plugin_id: "demo.plugins".into(),
            point: POINT_RUN_CONFIGURATION_TYPE.into(),
            version: 1,
            executable: false,
            config: serde_json::json!({
                "title": "Declarative Runner",
                "type_id": "demo.run",
                "supports_debug": true,
                "command": "echo demo-run"
            }),
        }],
        ..Default::default()
    }))
}

fn plugin_config(name: &str, before_launch: Vec<BeforeLaunchStep>) -> RunConfiguration {
    RunConfiguration {
        name: name.into(),
        kind: RunConfigurationKind::Plugin,
        plugin_type: "demo.run".into(),
        before_launch,
        ..Default::default()
    }
}

fn wait_until(ui: &mut Headless, what: &str, events: &Events, marker: &str) -> Result<(), String> {
    ui.wait_until(what, Duration::from_secs(5), |screen| {
        screen_has(screen, "busy=false") && events.contains(marker)
    })
}

#[test]
fn app_run_executes_custom_before_launch_steps_in_order() -> Result<(), String> {
    before_launch_harness!(
        OrderedRunHarness,
        RunConfigurations {
            items: vec![app_config(
                "entry",
                vec![external_tool("First"), hvigor_step("CustomTask")]
            )],
            active: 0,
        }
    );
    let events = Events::default();
    let (_restore, _build) = install_services(&events, false, false, false);
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        OrderedRunHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    wait_until(&mut ui, "run completes", &events, "launch")?;
    assert_eq!(
        events.snapshot(),
        vec![
            "tool:First",
            "hvigor:entry:CustomTask",
            "build",
            "install",
            "launch"
        ]
    );
    Ok(())
}

#[test]
fn app_debug_executes_custom_before_launch_steps_in_order() -> Result<(), String> {
    before_launch_harness!(
        OrderedDebugHarness,
        RunConfigurations {
            items: vec![app_config(
                "entry",
                vec![external_tool("First"), hvigor_step("CustomTask")]
            )],
            active: 0,
        }
    );
    let events = Events::default();
    let (_restore, _build) = install_services(&events, false, false, false);
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        OrderedDebugHarness,
    >()))
    .unwrap();
    ui.wait_for("id:debug")?;
    ui.press("id:debug")?;
    wait_until(&mut ui, "debug completes", &events, "dap")?;
    assert_eq!(
        events.snapshot(),
        vec![
            "tool:First",
            "hvigor:entry:CustomTask",
            "build",
            "install",
            "launch",
            "dap"
        ]
    );
    Ok(())
}

#[test]
fn failing_before_launch_step_prevents_install_and_launch() -> Result<(), String> {
    before_launch_harness!(
        FailingStepHarness,
        RunConfigurations {
            items: vec![app_config(
                "entry",
                vec![external_tool("First"), hvigor_step("CustomTask")]
            )],
            active: 0,
        }
    );
    let events = Events::default();
    let (_restore, _build) = install_services(&events, true, false, false);
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        FailingStepHarness,
    >()))
    .unwrap();
    ui.wait_for("id:debug")?;
    ui.press("id:debug")?;
    wait_until(&mut ui, "failed debug stops", &events, "tool:First")?;
    ui.wait_until("failure finishes", Duration::from_secs(5), |screen| {
        screen_has(screen, "busy=false")
    })?;
    assert!(
        screen_has(ui.screen(), "Before-Launch Hvigor task 'CustomTask' failed"),
        "failed Before-Launch step must surface a readable notice"
    );
    assert_eq!(
        events.snapshot(),
        vec!["tool:First", "hvigor:entry:CustomTask"]
    );
    assert!(!events.contains("build"));
    assert!(!events.contains("install"));
    assert!(!events.contains("launch"));
    assert!(!events.contains("dap"));
    Ok(())
}

#[test]
fn cancelled_before_launch_step_prevents_install_and_launch() -> Result<(), String> {
    before_launch_harness!(
        CancelledStepHarness,
        RunConfigurations {
            items: vec![app_config(
                "entry",
                vec![external_tool("First"), hvigor_step("CustomTask")]
            )],
            active: 0,
        }
    );
    let events = Events::default();
    let (_restore, _build) = install_services(&events, false, false, true);
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        CancelledStepHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until("tool starts", Duration::from_secs(5), |screen| {
        screen_has(screen, "busy=true") && events.contains("tool-start:First")
    })?;
    ui.press("id:cancel")?;
    ui.wait_until("cancel finishes", Duration::from_secs(5), |screen| {
        screen_has(screen, "busy=false")
    })?;
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(events.snapshot(), vec!["tool-start:First"]);
    assert!(!events.contains("hvigor:entry:CustomTask"));
    assert!(!events.contains("build"));
    assert!(!events.contains("install"));
    assert!(!events.contains("launch"));
    Ok(())
}

#[test]
fn legacy_sync_and_clean_flags_run_once_before_build() -> Result<(), String> {
    before_launch_harness!(
        LegacyFlagsHarness,
        RunConfigurations {
            items: vec![RunConfiguration {
                sync_before_build: true,
                clean_before_build: true,
                ..app_config("entry", Vec::new())
            }],
            active: 0,
        }
    );
    let events = Events::default();
    let (_restore, _build) = install_services(&events, false, false, false);
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        LegacyFlagsHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    wait_until(&mut ui, "legacy flags run", &events, "launch")?;
    assert_eq!(
        events.snapshot(),
        vec!["sync", "clean", "build", "install", "launch"]
    );
    Ok(())
}

#[test]
fn listed_sync_and_clean_steps_do_not_duplicate_flags_and_keep_order() -> Result<(), String> {
    before_launch_harness!(
        OrderedFlagsHarness,
        RunConfigurations {
            items: vec![RunConfiguration {
                sync_before_build: true,
                clean_before_build: true,
                ..app_config(
                    "entry",
                    vec![
                        external_tool("First"),
                        BeforeLaunchStep::SyncProject,
                        hvigor_step("CustomTask"),
                        BeforeLaunchStep::CleanBuild,
                    ]
                )
            }],
            active: 0,
        }
    );
    let events = Events::default();
    let (_restore, _build) = install_services(&events, false, false, false);
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        OrderedFlagsHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    wait_until(&mut ui, "ordered flags run", &events, "launch")?;
    assert_eq!(
        events.snapshot(),
        vec![
            "tool:First",
            "sync",
            "hvigor:entry:CustomTask",
            "clean",
            "build",
            "install",
            "launch"
        ]
    );
    Ok(())
}

#[test]
fn plugin_run_with_empty_before_launch_completes_on_worker() -> Result<(), String> {
    before_launch_harness!(
        PluginEmptyRunHarness,
        RunConfigurations {
            items: vec![plugin_config("plugin", Vec::new())],
            active: 0,
        }
    );
    let events = Events::default();
    let (_restore, _build) =
        install_services_with_plugins(&events, false, false, false, declarative_plugin_service());
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        PluginEmptyRunHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until("plugin run finishes", Duration::from_secs(5), |screen| {
        screen_has(screen, "busy=false") && screen_has(screen, "echo demo-run")
    })?;
    assert!(events.snapshot().is_empty());
    Ok(())
}

#[test]
fn plugin_debug_with_empty_before_launch_completes_on_worker() -> Result<(), String> {
    before_launch_harness!(
        PluginEmptyDebugHarness,
        RunConfigurations {
            items: vec![plugin_config("plugin", Vec::new())],
            active: 0,
        }
    );
    let events = Events::default();
    let (_restore, _build) =
        install_services_with_plugins(&events, false, false, false, declarative_plugin_service());
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        PluginEmptyDebugHarness,
    >()))
    .unwrap();
    ui.wait_for("id:debug")?;
    ui.press("id:debug")?;
    ui.wait_until("plugin debug finishes", Duration::from_secs(5), |screen| {
        screen_has(screen, "busy=false") && screen_has(screen, "echo demo-run")
    })?;
    assert!(events.snapshot().is_empty());
    Ok(())
}

#[test]
fn plugin_before_launch_failure_ends_job_with_readable_notice() -> Result<(), String> {
    before_launch_harness!(
        PluginFailingStepHarness,
        RunConfigurations {
            items: vec![RunConfiguration {
                module_name: "entry".into(),
                ..plugin_config("plugin", vec![hvigor_step("CustomTask")])
            }],
            active: 0,
        }
    );
    let events = Events::default();
    let (_restore, _build) =
        install_services_with_plugins(&events, true, false, false, declarative_plugin_service());
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        PluginFailingStepHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until(
        "plugin failure finishes",
        Duration::from_secs(5),
        |screen| {
            screen_has(screen, "busy=false")
                && screen_has(screen, "Before-Launch Hvigor task 'CustomTask' failed")
        },
    )?;
    assert_eq!(events.snapshot(), vec!["hvigor:entry:CustomTask"]);
    Ok(())
}
