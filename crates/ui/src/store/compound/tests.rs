use super::*;
use crate::{
    i18n::{LanguageOption, init_i18n},
    services::{app_services, set_app_services},
    store::poll_runtime_streams,
};
use nsh_core::prelude::*;
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, BuildArtifact, BuildReport, BuildRequest, BuildService, BuildTarget, CoreError,
    CoreResult, DeviceInfo, DeviceService, HvigorTask, LaunchConfig, ModuleInfo, ModuleKind,
    ModuleTargetInfo, ProductInfo, ProjectInfo, RunConfiguration, RunConfigurationKind,
    RunConfigurations, TestRunReport, TestRunRequest, TestService, TestSuite,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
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
    fn matches(&self, expected: &[&str]) -> bool {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(String::as_str)
            .eq(expected.iter().copied())
    }
}

#[derive(Default)]
struct BuildDouble {
    events: Events,
    fail: bool,
}

impl BuildService for BuildDouble {
    fn name(&self) -> &'static str {
        "compound-build-double"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn build(&self, _: &Path, target: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        self.events.push("app:build");
        Ok(BuildArtifact {
            target,
            output_path: PathBuf::from("demo/entry-signed.hap"),
            signed: true,
        })
    }
    fn run_hvigor_task(&self, req: &BuildRequest, task: &HvigorTask) -> CoreResult<BuildReport> {
        self.events
            .push(format!("hvigor:{}:{}", req.product_name, task.name));
        if self.fail {
            Ok(BuildReport {
                success: false,
                logs: vec!["hvigor exploded".into()],
                ..Default::default()
            })
        } else {
            Ok(BuildReport {
                success: true,
                ..Default::default()
            })
        }
    }
}

#[derive(Default)]
struct TestDouble {
    events: Events,
    fail: bool,
    block_for_cancel: bool,
}

impl TestService for TestDouble {
    fn name(&self) -> &'static str {
        "compound-test-double"
    }
    fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
        Ok(vec![test_suite()])
    }
    fn run(
        &self,
        req: &TestRunRequest,
        cancel: &AtomicBool,
        _: &mut dyn FnMut(open_deveco_core::TestEvent),
    ) -> CoreResult<TestRunReport> {
        self.events.push(format!("test:{}", req.product));
        if self.block_for_cancel {
            while !cancel.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(2));
            }
            return Ok(TestRunReport {
                cancelled: true,
                ..Default::default()
            });
        }
        if self.fail {
            return Err(CoreError::ProcessFailed("test exploded".into()));
        }
        Ok(TestRunReport::default())
    }
}

#[derive(Default)]
struct DeviceDouble {
    events: Events,
}

impl DeviceService for DeviceDouble {
    fn name(&self) -> &'static str {
        "compound-device-double"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(Vec::new())
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        self.events.push("device:install-single");
        Ok(())
    }
    fn install_packages(
        &self,
        device_id: &str,
        _: &[PathBuf],
        _: bool,
        _: &[String],
    ) -> CoreResult<()> {
        self.events.push(format!("device:install:{device_id}"));
        Ok(())
    }
    fn launch_ability(&self, config: &LaunchConfig) -> CoreResult<String> {
        self.events.push(format!(
            "device:launch:{}:{}/{}",
            config.device_id, config.bundle_name, config.ability_name
        ));
        Ok(String::new())
    }
    fn resolve_pid(&self, _: &str, _: &str) -> CoreResult<Option<u32>> {
        Ok(None)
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
        root: PathBuf::from("demo"),
        bundle_name: Some("com.example.demo".into()),
        modules: vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: PathBuf::from("demo/entry"),
            targets: vec![ModuleTargetInfo {
                name: "default".into(),
                apply_to_products: Vec::new(),
            }],
            abilities: vec!["EntryAbility".into()],
            device_types: vec!["phone".into()],
        }],
        products: vec![ProductInfo {
            name: "default".into(),
            bundle_name: Some("com.example.demo".into()),
            ..Default::default()
        }],
        build_modes: vec!["debug".into(), "release".into()],
    }
}

fn test_suite() -> TestSuite {
    TestSuite {
        module: "entry".into(),
        kind: open_deveco_core::TestKind::LocalTest,
        file: PathBuf::from("entry/src/test/Math.test.ets"),
        name: "Math".into(),
        line: 1,
        parents: Vec::new(),
        skipped: false,
        cases: Vec::new(),
    }
}

fn compound(name: &str, targets: &[&str]) -> RunConfiguration {
    RunConfiguration {
        name: name.into(),
        kind: RunConfigurationKind::Compound,
        compound_targets: targets.iter().map(|target| (*target).into()).collect(),
        ..Default::default()
    }
}

fn hvigor_config(name: &str, task: &str) -> RunConfiguration {
    RunConfiguration {
        name: name.into(),
        kind: RunConfigurationKind::HvigorTask,
        hvigor_task: task.into(),
        ..Default::default()
    }
}

fn local_test_config(name: &str) -> RunConfiguration {
    RunConfiguration {
        name: name.into(),
        kind: RunConfigurationKind::LocalTest,
        ..Default::default()
    }
}

fn attach_config(name: &str) -> RunConfiguration {
    RunConfiguration {
        name: name.into(),
        kind: RunConfigurationKind::Attach,
        ..Default::default()
    }
}

fn app_config(name: &str) -> RunConfiguration {
    RunConfiguration {
        name: name.into(),
        kind: RunConfigurationKind::App,
        ..Default::default()
    }
}

fn screen_has(screen: &nsh_testing::Screen, needle: &str) -> bool {
    screen.texts().iter().any(|text| text.contains(needle))
}

macro_rules! compound_harness {
    ($name:ident, $profiles:expr) => {
        #[component]
        fn $name() -> impl IntoElement {
            crate::projects::test_scope();
            init_i18n(LanguageOption::En);
            crate::theme::apply_ide_theme();
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();
            crate::store::testing::tree().update(|tree| {
                tree.scanning = false;
                tree.suites = vec![test_suite()];
            });
            state().update(|s| {
                s.screen = crate::store::AppScreen::Workspace;
                s.project = demo_project();
                s.selected_device_id = Some("device".into());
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
                        .test_id("cancel")
                        .on_press(|| crate::store::cancel_active_build())
                        .child(text("Cancel")),
                )
                .child(
                    nsh_base::button()
                        .test_id("debug")
                        .on_press(|| crate::store::trigger_debug())
                        .child(text("Debug")),
                )
                .child(text(|| {
                    format!(
                        "view active={} busy={} compound={} status={}",
                        crate::store::configurations::active_name(),
                        crate::store::build_busy(),
                        super::is_active(),
                        crate::store::status_message()
                    )
                }))
        }
    };
}

#[test]
fn compound_runs_hvigor_and_local_test_in_order_without_deploying_app() -> Result<(), String> {
    compound_harness!(
        HvigorAndTestHarness,
        RunConfigurations {
            items: vec![
                compound("All", &["Hvigor A", "Local Test B"]),
                hvigor_config("Hvigor A", "assembleCustom"),
                local_test_config("Local Test B"),
            ],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        ..Default::default()
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        HvigorAndTestHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until(
        "compound sequence completes",
        Duration::from_secs(5),
        |screen| {
            events.snapshot().len() == 2
                && screen_has(screen, "compound=false")
                && screen_has(screen, "active=All")
                && screen_has(screen, "status=Tests finished")
        },
    )?;
    assert!(events.matches(&["hvigor:default:assembleCustom", "test:default"]));
    assert!(screen_has(ui.screen(), "active=All"));
    Ok(())
}

#[test]
fn compound_stops_after_a_failing_child_and_skips_remaining_targets() -> Result<(), String> {
    compound_harness!(
        FailingChildHarness,
        RunConfigurations {
            items: vec![
                compound("All", &["Hvigor A", "Local Test B", "Hvigor C"]),
                hvigor_config("Hvigor A", "assembleFirst"),
                local_test_config("Local Test B"),
                hvigor_config("Hvigor C", "assembleThird"),
            ],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        ..Default::default()
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        fail: true,
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        FailingChildHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until("failing compound stops", Duration::from_secs(5), |screen| {
        screen_has(screen, "compound=false")
            && screen_has(screen, "Local Test B")
            && screen_has(screen, "test exploded")
    })?;
    assert!(events.matches(&["hvigor:default:assembleFirst", "test:default"]));
    assert!(screen_has(ui.screen(), "active=All"));
    Ok(())
}

#[test]
fn compound_reports_a_failing_hvigor_task_without_starting_later_children() -> Result<(), String> {
    compound_harness!(
        FailingHvigorHarness,
        RunConfigurations {
            items: vec![
                compound("All", &["Hvigor A", "Local Test B"]),
                hvigor_config("Hvigor A", "assembleBroken"),
                local_test_config("Local Test B"),
            ],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        fail: true,
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        FailingHvigorHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until("failing hvigor stops", Duration::from_secs(5), |screen| {
        screen_has(screen, "compound=false")
            && screen_has(screen, "Hvigor A")
            && screen_has(screen, "hvigor exploded")
    })?;
    assert!(events.matches(&["hvigor:default:assembleBroken"]));
    assert!(screen_has(ui.screen(), "active=All"));
    Ok(())
}

#[test]
fn compound_cancellation_stops_the_sequence_and_skips_remaining_children() -> Result<(), String> {
    compound_harness!(
        CancelHarness,
        RunConfigurations {
            items: vec![
                compound("All", &["Local Test B", "Hvigor A"]),
                local_test_config("Local Test B"),
                hvigor_config("Hvigor A", "assembleAfterCancel"),
            ],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        ..Default::default()
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        block_for_cancel: true,
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        CancelHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until("test child starts", Duration::from_secs(5), |screen| {
        events.matches(&["test:default"]) && screen_has(screen, "busy=true")
    })?;
    ui.press("id:cancel")?;
    ui.wait_until("compound cancels", Duration::from_secs(5), |screen| {
        screen_has(screen, "compound=false")
            && screen_has(screen, "busy=false")
            && screen_has(screen, "stopped")
    })?;
    assert!(events.matches(&["test:default"]));
    assert!(screen_has(ui.screen(), "active=All"));
    Ok(())
}

#[test]
fn compound_rejects_an_empty_target_list_before_running_anything() -> Result<(), String> {
    compound_harness!(
        EmptyCompoundHarness,
        RunConfigurations {
            items: vec![
                compound("All", &[]),
                hvigor_config("Hvigor A", "assembleNever")
            ],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        ..Default::default()
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        EmptyCompoundHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until("empty compound reports", Duration::from_secs(5), |screen| {
        screen_has(screen, "has no configurations to launch") && screen_has(screen, "active=All")
    })?;
    assert!(events.snapshot().is_empty());
    assert!(screen_has(ui.screen(), "compound=false"));
    Ok(())
}

#[test]
fn compound_rejects_unknown_targets_before_running_earlier_children() -> Result<(), String> {
    compound_harness!(
        MissingTargetHarness,
        RunConfigurations {
            items: vec![
                compound("All", &["Hvigor A", "Missing Target"]),
                hvigor_config("Hvigor A", "assembleNever"),
            ],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        ..Default::default()
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        MissingTargetHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until("missing target reports", Duration::from_secs(5), |screen| {
        screen_has(screen, "missing configuration") && screen_has(screen, "Missing Target")
    })?;
    assert!(events.snapshot().is_empty());
    assert!(screen_has(ui.screen(), "active=All"));
    assert!(screen_has(ui.screen(), "compound=false"));
    Ok(())
}

#[test]
fn compound_rejects_cycles_before_running_anything() -> Result<(), String> {
    compound_harness!(
        CycleHarness,
        RunConfigurations {
            items: vec![
                compound("All", &["Loop"]),
                compound("Loop", &["All"]),
                hvigor_config("Hvigor A", "assembleNever"),
            ],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        ..Default::default()
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        CycleHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until("cycle reports", Duration::from_secs(5), |screen| {
        screen_has(screen, "cycle") && screen_has(screen, "All -> Loop -> All")
    })?;
    assert!(events.snapshot().is_empty());
    assert!(screen_has(ui.screen(), "active=All"));
    assert!(screen_has(ui.screen(), "compound=false"));
    Ok(())
}

#[test]
fn compound_rejects_attach_children_before_running_anything() -> Result<(), String> {
    compound_harness!(
        UnsupportedHarness,
        RunConfigurations {
            items: vec![
                compound("All", &["Hvigor A", "Attach"]),
                hvigor_config("Hvigor A", "assembleNever"),
                attach_config("Attach"),
            ],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        ..Default::default()
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        UnsupportedHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until(
        "unsupported child reports",
        Duration::from_secs(5),
        |screen| {
            screen_has(screen, "Attach") && screen_has(screen, "cannot run as part of a compound")
        },
    )?;
    assert!(events.snapshot().is_empty());
    assert!(screen_has(ui.screen(), "active=All"));
    assert!(screen_has(ui.screen(), "compound=false"));
    Ok(())
}

#[test]
fn compound_rejects_debug_instead_of_deploying_the_active_configuration() -> Result<(), String> {
    compound_harness!(
        DebugCompoundHarness,
        RunConfigurations {
            items: vec![compound("All", &["App B"]), app_config("App B")],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        ..Default::default()
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        DebugCompoundHarness,
    >()))
    .unwrap();
    ui.wait_for("id:debug")?;
    ui.press("id:debug")?;
    ui.wait_until("debug rejected", Duration::from_secs(5), |screen| {
        screen_has(screen, "cannot be debugged") && screen_has(screen, "active=All")
    })?;
    assert!(events.snapshot().is_empty());
    assert!(screen_has(ui.screen(), "compound=false"));
    Ok(())
}

#[test]
fn compound_app_child_uses_its_own_configuration_without_changing_active() -> Result<(), String> {
    compound_harness!(
        AppChildHarness,
        RunConfigurations {
            items: vec![
                RunConfiguration {
                    product_name: "missing-product".into(),
                    module_name: "missing-module".into(),
                    ..compound("All", &["App B"])
                },
                app_config("App B"),
            ],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        ..Default::default()
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        AppChildHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until("app child deploys", Duration::from_secs(5), |screen| {
        events.snapshot().len() == 3 && screen_has(screen, "compound=false")
    })?;
    assert!(events.matches(&[
        "app:build",
        "device:install:device",
        "device:launch:device:com.example.demo/EntryAbility",
    ]));
    assert!(screen_has(ui.screen(), "active=All"));
    Ok(())
}

#[test]
fn nested_compound_flattens_children_in_order() -> Result<(), String> {
    compound_harness!(
        NestedHarness,
        RunConfigurations {
            items: vec![
                compound("All", &["Nested", "Hvigor C"]),
                compound("Nested", &["Hvigor A", "Local Test B"]),
                hvigor_config("Hvigor A", "assembleFirst"),
                local_test_config("Local Test B"),
                hvigor_config("Hvigor C", "assembleThird"),
            ],
            active: 0,
        }
    );
    let original = app_services();
    let _restore = Restore(original);
    let events = Events::default();
    let build = Arc::new(BuildDouble {
        events: events.clone(),
        ..Default::default()
    });
    let tests = Arc::new(TestDouble {
        events: events.clone(),
        ..Default::default()
    });
    let device = Arc::new(DeviceDouble {
        events: events.clone(),
    });
    set_app_services(AppServices {
        build,
        tests,
        device,
        ..crate::services::test_services()
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        NestedHarness,
    >()))
    .unwrap();
    ui.wait_for("id:run")?;
    ui.press("id:run")?;
    ui.wait_until(
        "nested compound completes",
        Duration::from_secs(5),
        |screen| events.snapshot().len() == 3 && screen_has(screen, "compound=false"),
    )?;
    assert!(events.matches(&[
        "hvigor:default:assembleFirst",
        "test:default",
        "hvigor:default:assembleThird",
    ]));
    assert!(screen_has(ui.screen(), "active=All"));
    Ok(())
}
