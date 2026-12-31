use super::*;
use crate::{
    i18n::{LanguageOption, init_i18n},
    projects::test_scope,
    services::{app_services, set_app_services},
};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, BuildArtifact, BuildReport, BuildRequest, BuildService, BuildTarget, CoreError,
    CoreResult, DeviceInfo, DeviceService, HvigorTask, LaunchConfig, ModuleInfo, ModuleKind,
    ModuleTargetInfo, ProductInfo, ProjectInfo, RunConfiguration, RunConfigurationKind,
    RunConfigurations,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

static CASE_LOCK: Mutex<()> = Mutex::new(());
static CASE: Mutex<Option<Box<dyn FnOnce() + Send>>> = Mutex::new(None);
static SETUP: Mutex<Option<HarnessState>> = Mutex::new(None);

struct HarnessState {
    project: ProjectInfo,
    profiles: RunConfigurations,
    device: Option<String>,
}

#[derive(Default)]
struct FakeBuild {
    events: Mutex<Vec<String>>,
    fail: AtomicBool,
    cancel_on_build: Mutex<Option<Arc<AtomicBool>>>,
}

impl FakeBuild {
    fn record(&self, event: impl Into<String>) {
        self.events.lock().unwrap().push(event.into());
    }
    fn snapshot(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }
    fn fail(&self, fail: bool) {
        self.fail.store(fail, Ordering::Release);
    }
    fn cancel_on_build(&self, flag: Arc<AtomicBool>) {
        *self.cancel_on_build.lock().unwrap() = Some(flag);
    }
}

impl BuildService for FakeBuild {
    fn name(&self) -> &'static str {
        "nested-before-launch-build"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn build(&self, root: &Path, target: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        self.record(format!("build:{}", target.as_str()));
        Ok(BuildArtifact {
            target,
            output_path: root.join("entry-signed.hap"),
            signed: true,
        })
    }
    fn run_sync_for(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        self.record(format!("sync:{}", req.module_name));
        Ok(BuildReport {
            success: true,
            logs: vec!["sync log".into()],
            ..Default::default()
        })
    }
    fn run_build(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        self.record(format!("build:{}", req.module_name));
        if let Some(flag) = self.cancel_on_build.lock().unwrap().clone() {
            flag.store(true, Ordering::Release);
        }
        let success = !self.fail.load(Ordering::Acquire);
        Ok(BuildReport {
            success,
            logs: vec![if success {
                "build log".into()
            } else {
                "build exploded".into()
            }],
            artifact: success.then(|| BuildArtifact {
                target: req.target.unwrap_or_default(),
                output_path: PathBuf::from("entry-signed.hap"),
                signed: true,
            }),
            ..Default::default()
        })
    }
    fn run_hvigor_task(&self, req: &BuildRequest, task: &HvigorTask) -> CoreResult<BuildReport> {
        self.record(format!("hvigor:{}:{}", task.name, req.module_name));
        let success = !self.fail.load(Ordering::Acquire);
        Ok(BuildReport {
            success,
            logs: vec![if success {
                format!("hvigor log {}", task.name)
            } else {
                "hvigor exploded".into()
            }],
            ..Default::default()
        })
    }
    fn hvigor_daemon(
        &self,
        _: &BuildRequest,
        command: open_deveco_core::HvigorDaemon,
    ) -> CoreResult<BuildReport> {
        self.record(format!("daemon:{command:?}"));
        Ok(BuildReport {
            success: true,
            ..Default::default()
        })
    }
}

#[derive(Default)]
struct FakeDevice {
    events: Mutex<Vec<String>>,
    fail: AtomicBool,
}

impl FakeDevice {
    fn record(&self, event: impl Into<String>) {
        self.events.lock().unwrap().push(event.into());
    }
    fn snapshot(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }
}

impl DeviceService for FakeDevice {
    fn name(&self) -> &'static str {
        "nested-before-launch-device"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(Vec::new())
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn install_packages(
        &self,
        device: &str,
        _: &[PathBuf],
        _: bool,
        _: &[String],
    ) -> CoreResult<()> {
        self.record(format!("install:{device}"));
        if self.fail.load(Ordering::Acquire) {
            return Err(CoreError::ProcessFailed("install exploded".into()));
        }
        Ok(())
    }
    fn launch_ability(&self, config: &LaunchConfig) -> CoreResult<String> {
        self.record(format!(
            "launch:{}:{}/{}",
            config.device_id, config.bundle_name, config.ability_name
        ));
        if self.fail.load(Ordering::Acquire) {
            return Err(CoreError::ProcessFailed("launch exploded".into()));
        }
        Ok(String::new())
    }
    fn resolve_pid(&self, _: &str, _: &str) -> CoreResult<Option<u32>> {
        Ok(None)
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

fn hvigor_config(name: &str, task: &str) -> RunConfiguration {
    RunConfiguration {
        name: name.into(),
        kind: RunConfigurationKind::HvigorTask,
        hvigor_task: task.into(),
        ..Default::default()
    }
}

fn plugin_entry(name: &str, before_launch: Vec<BeforeLaunchStep>) -> RunConfiguration {
    RunConfiguration {
        name: name.into(),
        kind: RunConfigurationKind::Plugin,
        before_launch,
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

fn reference(name: &str) -> BeforeLaunchStep {
    BeforeLaunchStep::RunConfiguration { name: name.into() }
}

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

#[component]
fn BeforeLaunchHarness() -> impl IntoElement {
    test_scope();
    crate::theme::apply_ide_theme();
    init_i18n(LanguageOption::En);
    crate::plugins::initialize();
    crate::store::seed_plugin_editor();
    if let Some(setup) = SETUP.lock().unwrap().take() {
        untracked(|| {
            state().update(|s| {
                s.screen = AppScreen::Workspace;
                s.project = setup.project;
                s.profiles = setup.profiles;
                s.selected_device_id = setup.device;
            });
        });
    }
    view().size_full().flex_col().child(
        nsh_base::button()
            .test_id("run-case")
            .on_press(|| {
                if let Some(case) = CASE.lock().unwrap().take() {
                    case();
                }
            })
            .child(text("Run")),
    )
}

fn run_case<F>(
    build: Arc<FakeBuild>,
    device: Arc<FakeDevice>,
    profiles: RunConfigurations,
    case: F,
) -> Result<(), String>
where
    F: FnOnce() + Send + 'static,
{
    let _guard = CASE_LOCK.lock().unwrap();
    let original = app_services();
    let _restore = Restore(original);
    let services = AppServices {
        build: build.clone(),
        device: device.clone(),
        ..crate::services::test_services()
    };
    set_app_services(services.clone());
    *SETUP.lock().unwrap() = Some(HarnessState {
        project: demo_project(),
        profiles,
        device: Some("device".into()),
    });
    *CASE.lock().unwrap() = Some(Box::new(case));
    let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        BeforeLaunchHarness,
    >()))
    .unwrap();
    app.wait_for("id:run-case")?;
    app.press("id:run-case")?;
    Ok(())
}

fn cancel_token() -> execution::Cancellation {
    execution::Job::new(Activity::Build(BuildTask::Build)).token()
}

fn run_worker<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::spawn(f)
        .join()
        .expect("before-launch worker thread must not panic")
}

fn execute_worker(
    services: AppServices,
    root: PathBuf,
    cfg: RunConfiguration,
    snapshot: BeforeLaunchSnapshot,
    cancel: execution::Cancellation,
) -> Result<Vec<String>, String> {
    run_worker(move || execute_before_launch_steps(&services, &root, &cfg, &snapshot, &cancel, 0))
}

#[test]
fn empty_before_launch_steps_run_safely_on_worker_thread() -> Result<(), String> {
    let build = Arc::new(FakeBuild::default());
    let device = Arc::new(FakeDevice::default());
    let plugin = plugin_entry("PluginEmpty", Vec::new());
    let app = app_config("AppEmpty");
    let root = PathBuf::from("demo");
    let services = AppServices {
        build: build.clone(),
        device: device.clone(),
        ..crate::services::test_services()
    };
    let build_seen = build.clone();
    run_case(
        build.clone(),
        device,
        RunConfigurations {
            items: vec![plugin.clone(), app.clone()],
            active: 0,
        },
        move || {
            let snapshot = state().with_untracked(BeforeLaunchSnapshot::capture);

            let cancel = cancel_token();
            let plugin_services = services.clone();
            let plugin_root = root.clone();
            let plugin_cfg = plugin.clone();
            let plugin_snapshot = snapshot.clone();
            let logs = run_worker(move || {
                execute_before_launch_steps(
                    &plugin_services,
                    &plugin_root,
                    &plugin_cfg,
                    &plugin_snapshot,
                    &cancel,
                    0,
                )
            })
            .expect("empty plugin before-launch is safe on a worker thread");
            assert!(logs.is_empty());

            let req = before_launch_base_request(&snapshot.workspace, &root, &app);
            let cancel = cancel_token();
            let app_services = services.clone();
            let app_cfg = app.clone();
            let app_snapshot = snapshot;
            let logs = run_worker(move || {
                execute_app_before_launch_steps(
                    &app_services,
                    &req,
                    &app_cfg,
                    &app_snapshot,
                    &cancel,
                )
            })
            .expect("empty app before-launch is safe on a worker thread");
            assert!(logs.is_empty());
            assert!(build_seen.snapshot().is_empty());
        },
    )
}

#[test]
fn nested_hvigor_configuration_runs_once_after_its_before_launch() -> Result<(), String> {
    let build = Arc::new(FakeBuild::default());
    let device = Arc::new(FakeDevice::default());
    let entry = plugin_entry("A", vec![reference("B")]);
    let target = hvigor_config("B", "assembleB");
    let root = PathBuf::from("demo");
    let services = AppServices {
        build: build.clone(),
        device: device.clone(),
        ..crate::services::test_services()
    };
    let configs = vec![entry.clone(), target];
    run_case(
        build.clone(),
        device,
        RunConfigurations {
            items: configs.clone(),
            active: 0,
        },
        move || {
            let snapshot = state().with_untracked(BeforeLaunchSnapshot::capture);
            let logs = execute_worker(
                services.clone(),
                root.clone(),
                entry.clone(),
                snapshot,
                cancel_token(),
            )
            .expect("nested Hvigor configuration runs");
            assert_eq!(build.snapshot(), vec!["hvigor:assembleB:entry"]);
            assert!(
                logs.iter()
                    .any(|line| line.contains("hvigor log assembleB"))
            );
        },
    )
}

#[test]
fn nested_app_configuration_builds_and_deploys_once() -> Result<(), String> {
    let build = Arc::new(FakeBuild::default());
    let device = Arc::new(FakeDevice::default());
    let entry = plugin_entry("A", vec![reference("B")]);
    let target = app_config("B");
    let root = PathBuf::from("demo");
    let services = AppServices {
        build: build.clone(),
        device: device.clone(),
        ..crate::services::test_services()
    };
    let configs = vec![entry.clone(), target];
    run_case(
        build.clone(),
        device.clone(),
        RunConfigurations {
            items: configs.clone(),
            active: 0,
        },
        move || {
            let snapshot = state().with_untracked(BeforeLaunchSnapshot::capture);
            let logs = execute_worker(
                services.clone(),
                root.clone(),
                entry.clone(),
                snapshot,
                cancel_token(),
            )
            .expect("nested App configuration runs");
            assert_eq!(
                build.snapshot(),
                vec!["build:entry"],
                "App target builds exactly once"
            );
            assert_eq!(
                device.snapshot(),
                vec![
                    "install:device",
                    "launch:device:com.example.demo/EntryAbility"
                ],
                "App target deploys exactly once"
            );
            assert!(logs.iter().any(|line| line.contains("build log")));
        },
    )
}

#[test]
fn nested_app_configuration_legacy_switch_runs_once_before_build() -> Result<(), String> {
    let build = Arc::new(FakeBuild::default());
    let device = Arc::new(FakeDevice::default());
    let entry = plugin_entry("A", vec![reference("B")]);
    let target = RunConfiguration {
        sync_before_build: true,
        ..app_config("B")
    };
    let root = PathBuf::from("demo");
    let services = AppServices {
        build: build.clone(),
        device: device.clone(),
        ..crate::services::test_services()
    };
    let configs = vec![entry.clone(), target];
    run_case(
        build.clone(),
        device,
        RunConfigurations {
            items: configs.clone(),
            active: 0,
        },
        move || {
            let cancel = cancel_token();
            let snapshot = state().with_untracked(BeforeLaunchSnapshot::capture);
            execute_before_launch_steps(&services, &root, &entry, &snapshot, &cancel, 0)
                .expect("nested App legacy switch runs once");
            assert_eq!(build.snapshot(), vec!["sync:entry", "build:entry"]);
        },
    )
}

#[test]
fn nested_before_launch_steps_run_recursively_before_each_target() -> Result<(), String> {
    let build = Arc::new(FakeBuild::default());
    let device = Arc::new(FakeDevice::default());
    let entry = plugin_entry("A", vec![reference("B")]);
    let mut middle = hvigor_config("B", "assembleB");
    middle.before_launch = vec![BeforeLaunchStep::SyncProject, reference("C")];
    let mut leaf = hvigor_config("C", "assembleC");
    leaf.before_launch = vec![BeforeLaunchStep::Build];
    let root = PathBuf::from("demo");
    let services = AppServices {
        build: build.clone(),
        device: device.clone(),
        ..crate::services::test_services()
    };
    let configs = vec![entry.clone(), middle, leaf];
    run_case(
        build.clone(),
        device,
        RunConfigurations {
            items: configs.clone(),
            active: 0,
        },
        move || {
            let snapshot = state().with_untracked(BeforeLaunchSnapshot::capture);
            execute_worker(
                services.clone(),
                root.clone(),
                entry.clone(),
                snapshot,
                cancel_token(),
            )
            .expect("recursive before-launch steps run");
            assert_eq!(
                build.snapshot(),
                vec![
                    "sync:entry",
                    "build:entry",
                    "hvigor:assembleC:entry",
                    "hvigor:assembleB:entry",
                ]
            );
        },
    )
}

#[test]
fn nested_configuration_failure_and_cancellation_propagate() -> Result<(), String> {
    let build = Arc::new(FakeBuild::default());
    let device = Arc::new(FakeDevice::default());
    let entry = plugin_entry("A", vec![reference("B")]);
    let mut target = hvigor_config("B", "assembleB");
    target.before_launch = vec![BeforeLaunchStep::Build];
    let root = PathBuf::from("demo");
    let services = AppServices {
        build: build.clone(),
        device: device.clone(),
        ..crate::services::test_services()
    };
    let configs = vec![entry.clone(), target];
    let build_fail = build.clone();
    run_case(
        build.clone(),
        device,
        RunConfigurations {
            items: configs.clone(),
            active: 0,
        },
        move || {
            let snapshot = state().with_untracked(BeforeLaunchSnapshot::capture);
            build_fail.fail(true);
            let error = execute_worker(
                services.clone(),
                root.clone(),
                entry.clone(),
                snapshot.clone(),
                cancel_token(),
            )
            .expect_err("nested step failure propagates");
            assert!(error.contains("Before-Launch build failed"));
            assert_eq!(build_fail.snapshot(), vec!["build:entry"]);

            // A nested cancellation stops before the referenced target runs.
            let cancel = cancel_token();
            build_fail.fail(false);
            build_fail.events.lock().unwrap().clear();
            build_fail.cancel_on_build(cancel.shared_flag());
            let error = execute_worker(
                services.clone(),
                root.clone(),
                entry.clone(),
                snapshot.clone(),
                cancel,
            )
            .expect_err("cancellation propagates");
            assert!(error.contains("cancelled"));
            assert_eq!(build_fail.snapshot(), vec!["build:entry"]);

            // A cancelled token blocks the step before it starts.
            let cancelled = cancel_token();
            cancelled.cancel();
            build_fail.events.lock().unwrap().clear();
            let error = execute_worker(
                services.clone(),
                root.clone(),
                entry.clone(),
                snapshot,
                cancelled,
            )
            .expect_err("pre-cancelled step rejected");
            assert!(error.contains("cancelled"));
            assert!(build_fail.snapshot().is_empty());
        },
    )
}

#[test]
fn nested_target_failure_propagates() -> Result<(), String> {
    let build = Arc::new(FakeBuild::default());
    let device = Arc::new(FakeDevice::default());
    let entry = plugin_entry("A", vec![reference("B")]);
    let target = hvigor_config("B", "assembleB");
    let root = PathBuf::from("demo");
    let services = AppServices {
        build: build.clone(),
        device: device.clone(),
        ..crate::services::test_services()
    };
    let configs = vec![entry.clone(), target];
    let build_fail = build.clone();
    run_case(
        build.clone(),
        device,
        RunConfigurations {
            items: configs.clone(),
            active: 0,
        },
        move || {
            build_fail.fail(true);
            let snapshot = state().with_untracked(BeforeLaunchSnapshot::capture);
            let error = execute_worker(
                services.clone(),
                root.clone(),
                entry.clone(),
                snapshot,
                cancel_token(),
            )
            .expect_err("target failure propagates");
            assert!(error.contains("Before-Launch configuration 'B' failed"));
            assert_eq!(build_fail.snapshot(), vec!["hvigor:assembleB:entry"]);
        },
    )
}

#[test]
fn nested_unsupported_configuration_is_rejected_before_running() -> Result<(), String> {
    let build = Arc::new(FakeBuild::default());
    let device = Arc::new(FakeDevice::default());
    let entry = plugin_entry("A", vec![reference("B")]);
    let target = RunConfiguration {
        name: "B".into(),
        kind: RunConfigurationKind::Attach,
        ..Default::default()
    };
    let root = PathBuf::from("demo");
    let services = AppServices {
        build: build.clone(),
        device: device.clone(),
        ..crate::services::test_services()
    };
    let configs = vec![entry.clone(), target];
    run_case(
        build.clone(),
        device,
        RunConfigurations {
            items: configs.clone(),
            active: 0,
        },
        move || {
            let snapshot = state().with_untracked(BeforeLaunchSnapshot::capture);
            let error = execute_worker(
                services.clone(),
                root.clone(),
                entry.clone(),
                snapshot,
                cancel_token(),
            )
            .expect_err("unsupported nested kind is rejected");
            assert!(error.contains("cannot run as a Before-Launch step"));
            assert!(build.snapshot().is_empty());
        },
    )
}
